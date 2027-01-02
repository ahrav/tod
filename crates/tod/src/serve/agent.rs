use std::ffi::OsString;
use std::num::NonZeroU64;
use std::sync::Arc;

use tod_core::port_error::PortError;
use tod_core::ports::model_access::ModelAccess;
use tod_core::ports::runner::Runner;
use tod_core::records::{ContentHash, Cost, InstructionVersion, ModelVersion, TaskId};
use tod_core::verbs::{LEASE_TERM_MS, ProviderPolicy};
use tod_kernel::Look;

use super::run::Wake;
use crate::triage::judgment::Rule;
#[cfg(feature = "agent")]
pub use {tod_model_cli::Values, tod_runner_child::Launch, tod_sandbox_unit::UnitDirectory};

pub const DEADLINE_MS: u64 = 45_000;
pub const MAX_OUTPUT: u32 = 2_000;
pub const FRAMING: u64 = 1_024;
/// `WINDOW_MS` extends the service's one-minute window by `DEADLINE_MS` to cover the delay between recording a call
/// and sending its request.
pub const WINDOW_MS: u64 = 60_000 + DEADLINE_MS;
pub const WAIT_BUDGET: Cost = Cost::from_billionths(0);

/// `END_BOUND_MS` bounds a port call of the child-process runner that ends a run.
const END_BOUND_MS: u64 = LEASE_TERM_MS / 3;
const _: () = assert!(DEADLINE_MS + END_BOUND_MS < super::setup::STALE_AFTER_MS);
#[cfg(feature = "agent")]
const _: () = assert!(
    DEADLINE_MS
        + tod_model_cli::REAP_MS
        + END_BOUND_MS
        + tod_kernel::TAKE_IN_MS
        + super::setup::STALE_AFTER_MS / tod_kernel::FRESH_SHARE
        < super::setup::STALE_AFTER_MS
);
const TRIAGE_REQUESTS: u32 = 36;
const _: () = assert!(super::run::LIMITS.turns > TRIAGE_REQUESTS);

/// Callers supply `Names` in this order: `agent`, `env`, `wrap`, `model`, `cap`, `regions`, `units`, `input`,
/// `output`, `projects`, `triage`, `replay`.
pub type Names = [Option<OsString>; 12];
pub type OnLaunch = Arc<dyn Fn(Launch) -> Launch + Send + Sync>;
pub type Ruled = (Cost, Rule);

#[cfg(not(feature = "agent"))]
pub use std::convert::{Infallible as Launch, Infallible as UnitDirectory, Infallible as Values};

#[derive(Debug, PartialEq, Eq)]
pub struct Agent {
    pub program: Vec<String>,
    pub pairs: Vec<(String, String)>,
    pub wrap: Vec<String>,
    pub model: ModelVersion,
    pub cap: Cost,
    pub values: Values,
}

pub struct Made {
    pub runner: Arc<dyn Runner>,
    pub policy: ProviderPolicy,
    /// The look that `Worker::with_room` takes beside `policy`.
    pub room: Look,
    pub model_access: Arc<dyn ModelAccess>,
    pub on_ready: Box<dyn FnOnce(Wake) + Send>,
    pub jobs: Option<Arc<UnitDirectory>>,
}

/// `Ok(true)` gives the grant of a task to the agent's child, and `Ok(false)` to the rule's peer.
pub type Pick = Box<dyn Fn(TaskId) -> Result<bool, PortError> + Send + Sync>;

pub fn version(goal: &[u8], max_output: u32) -> InstructionVersion {
    let hash = ContentHash::of(goal).as_bytes().map(|b| format!("{b:02x}"));
    InstructionVersion::new(&format!("{}.{max_output}", hash.concat()))
        .expect("a hash and a limit stand inside the bound")
}

/// `judged` returns the agent of `names`, or `Ok(None)` where they ask for none. With no rule each set name asks for an agent.
/// Beside a rule each name of `NINE` but `cap` does, set to an empty value too. A caller that takes a rule reads it by `ruled`.
///
/// # Errors
///
/// The refusals of `ruled` come first, so a `replay` alone is refused here too.
pub fn judged(names: Names) -> Result<Option<Agent>, String> {
    let rule = ruled(&names)?;
    let own = |(name, value): (&&str, &Option<OsString>)| *name != CAP && value.is_some();
    let asked = NINE.iter().zip(&names).any(own);
    if !asked && (rule.is_some() || names.iter().all(Option::is_none)) {
        return Ok(None);
    }
    #[cfg(feature = "agent")]
    return configured::judged(&names).map(Some);
    #[cfg(not(feature = "agent"))]
    Err("agent: the feature agent: absent from this build".to_owned())
}

const CAP: &str = "TOD_SPEND_CAP";
const NINE: [&str; 9] = [
    "TOD_AGENT",
    "TOD_AGENT_ENV",
    "TOD_UNIT_WRAP",
    "TOD_MODEL",
    CAP,
    "TOD_MODEL_REGIONS",
    "TOD_REGION_UNITS",
    "TOD_PRICE_IN",
    "TOD_PRICE_OUT",
];

/// `ruled` returns `Ok(None)` where `triage` and `replay` are both `None`. With `triage` set it takes `cap` and `replay`.
pub fn ruled(names: &Names) -> Result<Option<Ruled>, String> {
    let [_, _, _, _, cap, _, _, _, _, _, triage, replay] = names;
    if triage.is_none() {
        let alone = || "agent: TOD_REPLAY: without TOD_TRIAGE".to_owned();
        return replay.as_ref().map_or(Ok(None), |_| Err(alone()));
    }
    needed("TOD_TRIAGE", triage, |text| (text == "rule").then_some(()))?;
    let cap = needed(CAP, cap, count)?;
    let rule = |own: &OsString| own.to_str().and_then(Rule::with_replay);
    let rule = |own| rule(own).ok_or_else(|| unformed("TOD_REPLAY"));
    let rule = replay.as_ref().map(rule).transpose()?.unwrap_or_default();
    Ok(Some((Cost::from_billionths(cap.get()), rule)))
}

const NO_UNIT: &str = "TOD_SESSION_TEST_NO_UNIT";

type Form<T> = fn(&str) -> Option<T>;

fn needed<T>(name: &str, value: &Option<OsString>, form: Form<T>) -> Result<T, String> {
    let absent = || format!("agent: {name}: absent");
    let value = value.as_ref().ok_or_else(absent)?;
    let admitted = |text: &&str| !text.contains('\0') && !text.contains(NO_UNIT);
    let formed = value.to_str().filter(admitted).and_then(form);
    formed.ok_or_else(|| unformed(name))
}

fn unformed(name: &str) -> String {
    format!("agent: {name}: outside its form")
}

fn count(text: &str) -> Option<NonZeroU64> {
    let digits = text.bytes().all(|byte| byte.is_ascii_digit());
    text.parse().ok().filter(|_| digits)
}

#[cfg(feature = "agent")]
mod configured {
    use std::path::{Path, PathBuf};

    use tod_core::ports::clock::Clock;
    use tod_core::ports::model_access::ModelFault;
    use tod_core::ports::runner::InMemoryRunner;
    use tod_model_cli::{Attempts, ChildClient, ModelCli, fits_model, fits_region};

    use super::super::launch::{hosted, shown};
    use super::super::{health, layout::Layout};
    use super::*;
    use crate::descriptors::{Refusal, check, child_runner};
    use crate::triage::session::GOAL;

    pub fn judged(names: &Names) -> Result<Agent, String> {
        let [agent, env, wrap, model, cap, regions, units, input, out, ..] = names;
        let words = needed("TOD_AGENT", agent, program)?;
        let pairs = match env {
            Some(_) => needed("TOD_AGENT_ENV", env, pairs)?,
            None => Vec::new(),
        };
        let wrap = needed("TOD_UNIT_WRAP", wrap, |text| {
            program(text).filter(|words| hosted(words, Path::new(&words[0])))
        })?;
        let model = needed("TOD_MODEL", model, |text| {
            ModelVersion::new(text).ok().filter(|_| fits_model(text))
        })?;
        let cap = needed(CAP, cap, count)?;
        let regions = needed("TOD_MODEL_REGIONS", regions, |text| {
            let regions = text.split(' ').map(str::to_owned).collect();
            text.split(' ').all(fits_region).then_some(regions)
        })?;
        let units = needed("TOD_REGION_UNITS", units, |text| {
            count(text).filter(|units| units.get() > FRAMING + u64::from(MAX_OUTPUT))
        })?;
        let values = Values {
            budget: units.get(),
            price_in: needed("TOD_PRICE_IN", input, count)?,
            price_out: needed("TOD_PRICE_OUT", out, count)?,
            framing: FRAMING,
            regions,
            window_ms: NonZeroU64::new(WINDOW_MS).expect("the window is above 0"),
        };
        let cap = Cost::from_billionths(cap.get());
        Ok(Agent {
            program: words,
            pairs,
            wrap,
            model,
            cap,
            values,
        })
    }

    fn program(text: &str) -> Option<Vec<String>> {
        let words: Vec<_> = text.split(' ').map(str::to_owned).collect();
        (text.starts_with('/') && words.iter().all(|word| !word.is_empty())).then_some(words)
    }

    fn pairs(text: &str) -> Option<Vec<(String, String)>> {
        let pair = |pair: &str| {
            let (name, value) = pair.split_once('=')?;
            (!name.is_empty()).then(|| (name.to_owned(), value.to_owned()))
        };
        text.split(' ').map(pair).collect()
    }

    impl Agent {
        /// `preflight` makes the checks of `shown` and `check`, which write nothing. `Launcher::new` and `made` make them again.
        pub fn preflight(&self, layout: &Layout) -> Result<(), health::Refusal> {
            let (stores, tod) = (health::Reason::Stores, layout.tod().display());
            shown(self).map_err(health::refused(stores, tod))?;
            check().map_err(health::refused(stores, "the process's descriptors"))
        }

        pub fn made(
            &self,
            launch: impl Fn(TaskId) -> Result<Launch, PortError> + Send + 'static,
            rule: Option<(InMemoryRunner, Pick)>,
            client: PathBuf,
            home: &Path,
            clock: Arc<dyn Clock>,
        ) -> Result<Made, Refusal> {
            let starts_no_program = Launch::new("");
            let mut runner = child_runner(starts_no_program)?;
            if let Some((rule, pick)) = rule {
                runner = runner.with_second(rule, pick);
            }
            let runner = Arc::new(runner);
            runner.on_submit(launch);
            let hooked = Arc::clone(&runner);
            let client = Box::new(ChildClient {
                path: client,
                home: home.to_path_buf(),
                deadline_ms: DEADLINE_MS,
                clock: clock.clone(),
                attempts: Attempts::default(),
            });
            let version = version(GOAL, MAX_OUTPUT);
            let (account, window) = (clock.clone(), self.values.window_ms.get());
            let model = Arc::new(ModelCli::new(self.values.clone(), client, clock));
            let own = Arc::clone(&model);
            let most = self.values.budget.saturating_sub(self.values.framing);
            let most = most.saturating_sub(MAX_OUTPUT.into());
            let room = move |len: u64, end: Option<&mut Option<u64>>| {
                let len = if end.is_some() { len } else { len.min(most) };
                let look = own.room(len, MAX_OUTPUT);
                let full = look.is_err_and(|error| error.fault() == ModelFault::Overloaded);
                let now = account.now().as_millis();
                full && end.is_none_or(|end| now < *end.get_or_insert(now.saturating_add(window)))
            };
            Ok(Made {
                runner,
                policy: ProviderPolicy::new(self.model.clone(), version, MAX_OUTPUT),
                room: Arc::new(room),
                model_access: model,
                on_ready: Box::new(move |wake| hooked.on_ready(move || wake())),
                jobs: None,
            })
        }
    }
}
