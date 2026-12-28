use std::ffi::OsString;
use std::sync::Arc;

use tod_core::ports::model_access::ModelAccess;
use tod_core::ports::runner::Runner;
use tod_core::records::{ContentHash, Cost, InstructionVersion, ModelVersion};
use tod_core::verbs::{LEASE_TERM_MS, ProviderPolicy};
#[cfg(feature = "agent")]
pub use {tod_model_cli::Values, tod_runner_child::Launch};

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
const TRIAGE_REQUESTS: u32 = 36;
const _: () = assert!(super::run::LIMITS.turns > TRIAGE_REQUESTS);

/// Callers supply `Names` in this order: `agent`, `env`, `wrap`, `model`, `cap`, `regions`, `units`, `input`,
/// `output`.
pub type Names = [Option<OsString>; 9];
pub type OnLaunch = Arc<dyn Fn(Launch) -> Launch + Send + Sync>;

#[cfg(not(feature = "agent"))]
pub use std::convert::{Infallible as Launch, Infallible as Values};

#[derive(Debug, PartialEq, Eq)]
pub struct Agent {
    pub model: ModelVersion,
    pub cap: Cost,
    pub values: Values,
}

pub struct Made {
    pub runner: Arc<dyn Runner>,
    pub policy: ProviderPolicy,
    pub model_access: Arc<dyn ModelAccess>,
}

pub fn version(goal: &[u8], max_output: u32) -> InstructionVersion {
    let hash = ContentHash::of(goal).as_bytes().map(|b| format!("{b:02x}"));
    InstructionVersion::new(&format!("{}.{max_output}", hash.concat()))
        .expect("a hash and a limit stand inside the bound")
}

pub fn judged(names: Names) -> Result<Option<Agent>, String> {
    if names.iter().all(Option::is_none) {
        return Ok(None);
    }
    #[cfg(feature = "agent")]
    return configured::judged(&names).map(Some);
    #[cfg(not(feature = "agent"))]
    Err("agent: the feature agent: absent from this build".to_owned())
}

#[cfg(feature = "agent")]
mod configured {
    use std::num::NonZeroU64;
    use std::path::{Path, PathBuf};

    use tod_core::ports::clock::Clock;
    use tod_model_cli::{Attempts, ChildClient, ModelCli, fits_model, fits_region};

    use super::*;
    use crate::descriptors::{Refusal, child_runner};

    pub fn judged(names: &Names) -> Result<Agent, String> {
        let [agent, env, wrap, model, cap, regions, units, input, output] = names;
        needed("TOD_AGENT", agent, program)?;
        if env.is_some() {
            needed("TOD_AGENT_ENV", env, pairs)?;
        }
        needed("TOD_UNIT_WRAP", wrap, program)?;
        let model = needed("TOD_MODEL", model, |text| {
            ModelVersion::new(text).ok().filter(|_| fits_model(text))
        })?;
        let cap = needed("TOD_SPEND_CAP", cap, count)?;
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
            price_out: needed("TOD_PRICE_OUT", output, count)?,
            framing: FRAMING,
            regions,
            window_ms: NonZeroU64::new(WINDOW_MS).expect("the window is above 0"),
        };
        let cap = Cost::from_billionths(cap.get());
        Ok(Agent { model, cap, values })
    }

    type Form<T> = fn(&str) -> Option<T>;

    fn needed<T>(name: &str, value: &Option<OsString>, form: Form<T>) -> Result<T, String> {
        let absent = || format!("agent: {name}: absent");
        let value = value.as_ref().ok_or_else(absent)?;
        let formed = value.to_str().and_then(form);
        formed.ok_or_else(|| format!("agent: {name}: outside its form"))
    }

    fn program(text: &str) -> Option<()> {
        (text.starts_with('/') && text.split(' ').all(|word| !word.is_empty())).then_some(())
    }

    fn pairs(text: &str) -> Option<()> {
        let named = |pair: &str| pair.find('=').is_some_and(|at| at > 0);
        text.split(' ').all(named).then_some(())
    }

    fn count(text: &str) -> Option<NonZeroU64> {
        let digits = text.bytes().all(|byte| byte.is_ascii_digit());
        text.parse().ok().filter(|_| digits)
    }

    impl Agent {
        pub fn made(
            &self,
            on_launch: &OnLaunch,
            client: PathBuf,
            home: &Path,
            clock: Arc<dyn Clock>,
        ) -> Result<Made, Refusal> {
            let starts_no_program = Launch::new("").env("", "");
            let client = Box::new(ChildClient {
                path: client,
                home: home.to_path_buf(),
                deadline_ms: DEADLINE_MS,
                clock: clock.clone(),
                attempts: Attempts::default(),
            });
            let version = version(b"", MAX_OUTPUT);
            Ok(Made {
                runner: Arc::new(child_runner(on_launch(starts_no_program))?),
                policy: ProviderPolicy::new(self.model.clone(), version, MAX_OUTPUT),
                model_access: Arc::new(ModelCli::new(self.values.clone(), client, clock)),
            })
        }
    }
}
