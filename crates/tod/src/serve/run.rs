use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock, mpsc};
use std::time::{Duration, Instant};

use tod_blob_fs::FsBlobStore;
use tod_core::port_error::PortError;
use tod_core::ports::record_store::{PageLimit, Record, RecordStore};
use tod_core::ports::runner::Runner;
use tod_core::ports::wiring::Ports;
use tod_core::records::{CompartmentId, Key, Position, Scope, SourceId, TaskId, Timestamp};
use tod_core::verbs::ProviderPolicy;
use tod_intake_spool::IntakeSpool;
use tod_kernel::{
    Kernel, KernelError, PassKind, RunLimits, SourceState, TakeIn, Worker, WorkerPass,
};
use tod_store_sqlite::SqliteStore;

use super::Stops;
use super::agent::UnitDirectory;
use super::health::{Figures, HealthFile, Reason, Refusal, Shown, Status};
use super::layout::{SANDBOX, SPOOL};
use super::projects;
use super::setup::{Opened, root_of, scope_of};
use super::stop::Stop;
use crate::operator;
use crate::stores::{BLOBS, RECORDS};
use crate::triage::route::Source;

pub const IDLE: Duration = Duration::from_millis(5_000);
pub const ALERTS_MS: u64 = 30_000;
/// How long a period of the alerts starts further looks at the undecoded tasks.
const LOOKS: Duration = Duration::from_millis(1_000);
pub const PAGE: PageLimit = PageLimit::new(64).expect("64 lies inside the page bound");
pub const LIMITS: RunLimits = RunLimits::new(200, 600_000, PAGE);
const UNREAD: usize = 8;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Stepped {
    Paused(TakeIn),
    Unread,
    Passed(WorkerPass),
}

impl Stepped {
    #[must_use]
    pub fn idle(&self) -> bool {
        match self {
            Self::Paused(took) => took.stored == 0,
            Self::Unread => true,
            Self::Passed(pass) => match pass.did {
                PassKind::Idle | PassKind::Quiet => true,
                PassKind::Claimed
                | PassKind::Started
                | PassKind::Relayed(_)
                | PassKind::Ended(_) => false,
            },
        }
    }
}

pub struct Stepper {
    worker: Worker,
    /// It shares the worker's set of undecoded tasks, and its worker id is another than the worker's.
    reader: Kernel,
    store: Arc<dyn RecordStore>,
    sources: Vec<Source>,
    /// The id of `sources[0]`, followed by the ids of `projects` in ascending order.
    worker_sources: Vec<SourceId>,
    pub(super) stored: projects::Roster,
    more: bool,
    /// `took` stays `false` when `sources` has one entry. When it has more, `took` records whether the last `step`
    /// consumed a delivery from `sources[1..]`, counting duplicates.
    took: bool,
    seeking: bool,
    passes: u64,
    pass_held: Vec<CompartmentId>,
    pub(super) jobs: Option<Arc<UnitDirectory>>,
}

#[derive(Clone, Copy)]
enum Parent<'a> {
    Absent,
    Triage(&'a Scope),
    Unread,
}

impl Stepper {
    /// Builds a seeking worker and its pause reader over the same record store.
    ///
    /// # Errors
    ///
    /// The error of `Worker::new`.
    pub fn new(ports: Ports, runner: Arc<dyn Runner>) -> Result<Self, KernelError> {
        Self::under(ports, runner, None)
    }

    pub fn under(
        ports: Ports,
        runner: Arc<dyn Runner>,
        policy: Option<ProviderPolicy>,
    ) -> Result<Self, KernelError> {
        Self::for_projects(ports, runner, policy, Vec::new())
    }

    /// The worker lists `Source::Held` when `policy` is `None` and `projects` is empty. Otherwise it lists
    /// `Source::Triage` and then `projects` in ascending order.
    pub fn for_projects(
        ports: Ports,
        runner: Arc<dyn Runner>,
        policy: Option<ProviderPolicy>,
        mut projects: Vec<SourceId>,
    ) -> Result<Self, KernelError> {
        projects.sort_unstable();
        let triage = policy.is_some() || !projects.is_empty();
        let triage = triage.then_some(Source::Triage);
        let sources: Vec<_> = triage.into_iter().chain([Source::Held]).collect();
        let worker_sources: Vec<_> = [sources[0].id()].into_iter().chain(projects).collect();
        let mut worker = Worker::new(ports.clone(), runner, worker_sources.clone(), LIMITS)?;
        if let Some(policy) = policy {
            worker = worker.with_provider(policy, super::agent::WAIT_BUDGET);
        }
        Ok(Self {
            reader: worker.reader(operator::reader()),
            worker,
            store: ports.record_store,
            sources,
            worker_sources,
            stored: Vec::new(),
            more: false,
            took: false,
            seeking: true,
            passes: 0,
            pass_held: Vec::new(),
            jobs: None,
        })
    }

    pub fn step(&mut self) -> Stepped {
        self.passes = self.passes.saturating_add(1);
        self.took = false;
        for held in &self.sources[1..] {
            let answer = self.reader.intake(&held.id(), PAGE.get());
            let consumed = answer.map_or(0, |taken| taken.stored.len() + taken.duplicates);
            self.more = consumed == PAGE.get();
            self.took |= consumed > 0;
        }
        if self.seeking {
            match self.reader.store_scope_row() {
                Err(_) => return Stepped::Unread,
                Ok(Some((scope, _))) if scope.paused_at.is_some() => {
                    return Stepped::Paused(self.worker.take_in());
                }
                Ok(_) => {}
            }
        }
        let pass = self.worker.pass();
        match pass.did {
            PassKind::Idle | PassKind::Ended(_) => self.seeking = true,
            PassKind::Claimed | PassKind::Started | PassKind::Relayed(_) => self.seeking = false,
            PassKind::Quiet => {}
        }
        Stepped::Passed(pass)
    }

    /// 1 after a pass that claimed, started or relayed a task, 0 after one that read idle or ended a run, and
    /// the last pass's figure after a quiet pass.
    #[must_use]
    pub fn leases_held(&self) -> u8 {
        u8::from(!self.seeking)
    }

    /// `at_ms` timestamps the start of collection; the pause, health, and spool reads follow. A field reads `None`
    /// when a required read fails. `state` is `unreadable` if any of `at`, `chain`, `health`, or `accepted` is
    /// `None`, and the `acked` read feeds `unread` alone. `state`
    /// combines `health.state` with the pause status of the store and the intake cursor's scope.
    /// `old_work` is `None` when `at`, `own` or `health` is `None`. Otherwise it is `Some(true)` when `age` exceeds
    /// the cursor's `pending_after_ms`, and `Some(false)` when `age` is at or under it or no event is pending.
    #[must_use]
    pub fn figures(&self, spool: &IntakeSpool, refused: GateCounts) -> Figures {
        self.figures_of(&Source::Held.id(), Parent::Absent, spool, refused)
    }

    /// `Board::new` and `Board::post` list the projects of `stored`. `for_projects` initializes `stored` to an empty
    /// list. A successful `list_projects` replaces `stored`. When `named` is true and `projects::gain_roster_locked`
    /// succeeds, `served` replaces `stored` with the returned roster.
    ///
    /// # Errors
    ///
    /// If `projects::roster` fails, `list_projects` returns its error and preserves `stored`.
    pub fn list_projects(&mut self) -> Result<(), &'static str> {
        self.stored = projects::roster(&*self.store)?;
        Ok(())
    }

    fn projects(&self, spool: &IntakeSpool) -> Vec<(&str, &SourceId, Figures)> {
        if self.stored.is_empty() {
            return Vec::new();
        }
        let root = root_of(&*self.store, &Source::Triage.id()).map(|(_, root)| root);
        let parent = root.as_ref().map_or(Parent::Unread, Parent::Triage);
        let read = |source| self.figures_of(source, parent, spool, GateCounts::default());
        let stored = self.stored.iter();
        stored
            .map(|(name, source)| (name.as_str(), source, read(source)))
            .collect()
    }

    fn listed(&self, spool: &IntakeSpool, refused: GateCounts) -> Vec<(Source, Figures)> {
        let read = |source: &Source| {
            let figures = self.figures_of(&source.id(), Parent::Absent, spool, refused);
            (*source, figures)
        };
        self.sources.iter().map(read).collect()
    }

    fn figures_of(
        &self,
        source: &SourceId,
        parent: Parent<'_>,
        spool: &IntakeSpool,
        refused: GateCounts,
    ) -> Figures {
        let at = self.store.now().ok().map(Timestamp::as_millis);
        let paused = self.reader.store_scope_row().ok();
        let paused = paused.map(|row| row.is_some_and(|(scope, _)| scope.paused_at.is_some()));
        let own = scope_of(&*self.store, source).and_then(|(cursor, scope)| {
            let above = match parent {
                Parent::Absent => scope.parent.is_none().then_some(false),
                Parent::Triage(root) if scope.parent == Some(root.id) => {
                    Some(root.paused_at.is_some())
                }
                Parent::Triage(_) | Parent::Unread => None,
            };
            Some((cursor.pending_after_ms, above? || scope.paused_at.is_some()))
        });
        let (pending_after_ms, scopes_paused) = own.unzip();
        let chain = paused.zip(scopes_paused);
        let chain = chain.map(|(store, scopes)| store || scopes);
        let health = self.reader.intake_health(source).ok();
        let (accepted, last) = accepted(spool, source).unzip();
        let acked = spool.acked(source).ok().map(Position::get);
        let position = health.as_ref().map(|health| health.position.get());
        let unread = crate::render::unread(last, acked, position);
        let state = match (&health, chain, at, accepted) {
            (Some(health), Some(paused), Some(_), Some(_)) => SourceState::of(health.state, paused),
            _ => None,
        };
        let state = state.unwrap_or(SourceState::Unreadable);
        let oldest = health.as_ref().and_then(|health| health.oldest_pending_at);
        let age = at
            .zip(oldest)
            .map(|(at, oldest)| at.saturating_sub(oldest.as_millis()));
        let old_work = match (at, &health, pending_after_ms) {
            (Some(_), Some(_), Some(bound)) => Some(age.is_some_and(|age| age > bound)),
            _ => None,
        };
        let pending = health.map(|health| u64::try_from(health.pending).unwrap_or(u64::MAX));
        Figures {
            at_ms: at,
            paused,
            leases_held: self.leases_held(),
            state: state.as_str(),
            accepted,
            pending,
            oldest_pending_age_ms: age,
            append_failure_kind: None,
            append_failure_age_ms: None,
            unread,
            pending_after_ms,
            old_work,
            refused_direct: refused.direct,
            refused_verified: refused.verified,
            passes: self.passes,
        }
    }
}

/// When `spool.left` returns `0`, `accepted` uses the second `spool.last` remainder, interpreting `0` as
/// `POSITIONS`.
/// `accepted` pairs the count with the latest `spool.last` value.
fn accepted(spool: &IntakeSpool, source: &SourceId) -> Option<(u64, u64)> {
    let last = spool.last(source).ok()?.get();
    let count = last % POSITIONS;
    if count != 0 {
        return Some((count, last));
    }
    if spool.left(source).ok()? != 0 {
        return Some((0, last));
    }
    let last = spool.last(source).ok()?.get();
    let full = last % POSITIONS;
    Some((if full == 0 { POSITIONS } else { full }, last))
}

/// The count of positions of one source in one spool.
pub(super) const POSITIONS: u64 = 1 << 20;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct GateCounts {
    pub direct: u64,
    pub verified: u64,
}

pub type Refused = Box<dyn Fn() -> GateCounts + Send>;

/// What `Board::tell` keeps from one call to the next.
#[derive(Default)]
pub struct Told {
    /// The compartments and the tasks whose last written line said that they began.
    held: Vec<CompartmentId>,
    tasks: BTreeSet<TaskId>,
    /// The lines that `say` answered with `false`, each with the moment of that try. The store's time has the key `LEAD`.
    unsaid: BTreeMap<String, Instant>,
    /// The line of the store's time has been due since the first pass, and `say` has not written it.
    owed: bool,
}

const LEAD: &str = "the store's time";

impl Told {
    /// Says the lines of the compartments, and behind them, from the `first` pass until it is written, the line of a
    /// store's time that stands `ahead`. A line that `say` answers with `false` is tried again in a call that ends a
    /// `period`, or `ALERTS_MS` behind that try by `now`: under a lead the store's time stands still, and no period ends.
    fn states(
        &mut self,
        held: &[CompartmentId],
        (ahead, first): (Option<u64>, bool),
        (now, period): (Instant, bool),
        say: &mut dyn FnMut(String) -> bool,
    ) {
        let waits = |at| now.saturating_duration_since(at) < Duration::from_millis(ALERTS_MS);
        self.unsaid.retain(|_, at| !period && waits(*at));
        let mut once = |key: String, line| {
            let written = !self.unsaid.contains_key(&key) && say(line);
            if !written {
                self.unsaid.entry(key).or_insert(now);
            }
            written
        };
        turned(&mut self.held, held, &mut |line| once(line.clone(), line));
        if let Some(ahead) = ahead.filter(|_| first || self.owed) {
            let line = format!(
                "{LEAD} stands {ahead} ms ahead of the host's clock: until the host's clock has passed it no source turns stale and no work grows old"
            );
            self.owed = !once(LEAD.to_owned(), line);
        }
    }
}

pub type Posted<'a> = (&'a [CompartmentId], Option<u64>);

/// `Board` holds what the loop builds the health document from after each pass, and the slot it shows it in.
pub struct Board {
    pub shown: Shown,
    spool: Arc<IntakeSpool>,
    refused: Refused,
}

impl Board {
    /// Readers can access the initial health document before the loop calls `post`.
    #[must_use]
    pub fn new(
        stepper: &Stepper,
        health: &HealthFile,
        spool: Arc<IntakeSpool>,
        refused: Refused,
    ) -> Self {
        let listed = stepper.listed(&spool, refused());
        let projects = stepper.projects(&spool);
        let mut shown = Shown::new(health.listing(&listed, &projects, &[]).0);
        shown.routed = listed.len() > 1;
        Self {
            shown,
            spool,
            refused,
        }
    }

    /// `listing` joins the file's last status with the figures that `post` samples and `stepper.pass_held`.
    /// `post` returns the held compartments that `listing` returns, and the second field of its `HealthDocument`.
    pub fn post<'a>(&self, stepper: &'a Stepper, health: &HealthFile) -> Posted<'a> {
        let still = self.shown.still();
        let mut listed = stepper.listed(&self.spool, (self.refused)());
        for (source, figures) in &mut listed {
            self.failing(&still, &source.id(), figures);
        }
        let mut projects = stepper.projects(&self.spool);
        for (_, source, figures) in &mut projects {
            self.failing(&still, source, figures);
        }
        let (document, covered) = health.listing(&listed, &projects, &stepper.pass_held);
        let ahead = document.1;
        self.shown.show(document);
        (covered, ahead)
    }

    /// In a pass that ends a period of the alerts, `tell` looks at the undecoded tasks again for `LOOKS`. It shows the document
    /// ahead of the first line, and hands `say` one deadline for every line of the call. `Told::states` gives the lines of
    /// the compartments and of the store's time. A task whose line `say` answers with `false` is told at the next call with
    /// `period` that finds it changed.
    pub fn tell(
        &self,
        stepper: &Stepper,
        health: &mut HealthFile,
        told: &mut Told,
        period: bool,
        say: &mut dyn FnMut(String, Instant) -> bool,
    ) {
        if period {
            let until = Instant::now() + LOOKS;
            health.undecoded = stepper.reader.undecoded(|| Instant::now() >= until);
        }
        let (held, ahead) = self.post(stepper, health);
        let until = Instant::now() + IDLE;
        let (lead, now) = ((ahead, stepper.passes == 1), (self.shown.clock)());
        told.states(held, lead, (now, period), &mut |line| say(line, until));
        let tasks = &mut told.tasks;
        let changed = period.then(|| &*tasks ^ &health.undecoded);
        for task in changed.iter().flatten() {
            let ended = ": the service no longer reports it as undecoded";
            let begun =
                " does not decode and is passed by: its event waits until the task is cancelled";
            let text = [ended, begun][usize::from(health.undecoded.contains(task))];
            if say(format!("{RECORDS}: task {task}{text}"), until) && !tasks.remove(task) {
                tasks.insert(*task);
            }
        }
    }

    /// `figures` takes the failure of `still`, and `self.shown.sample` sets or clears the `since_ms` that `Shown::failure`
    /// returns.
    fn failing(&self, still: &Shown, source: &SourceId, figures: &mut Figures) {
        self.shown.sample(source, figures.at_ms);
        let (failed, since) = still.sample(source, figures.at_ms);
        if let Some(kind) = failed {
            figures.state = SourceState::Unreadable.as_str();
            figures.append_failure_kind = Some(crate::render::kind(kind));
            let age = figures.at_ms.zip(since);
            figures.append_failure_age_ms = age.map(|(at, since)| at.saturating_sub(since));
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Woke {
    Again,
    Done,
}

pub type Wait = Box<dyn FnMut(Duration) -> Woke + Send>;

/// The intake and operator handlers call the host's `Wake`; the runner receives the callback through `Made::on_ready`.
pub type Wake = Arc<dyn Fn() + Send + Sync>;

/// Each call of the returned `Wait` answers `Woke::Again` at the first of three events: a wake that the channel holds
/// or receives, the end of the period, and the drop of the last `Wake`.
pub fn waking() -> (Wait, Wake) {
    let (wake, woken) = mpsc::sync_channel(1);
    let wake = Arc::new(move || {
        let _ = wake.try_send(());
    });
    (wait_on(woken), wake)
}

fn wait_on(woken: mpsc::Receiver<()>) -> Wait {
    Box::new(move |period| {
        let _ = woken.recv_timeout(period);
        Woke::Again
    })
}

/// `run` calls `stop_asked()` at the start of each pass and returns 0 if the call returns true.
pub type StopAsked = Arc<dyn Fn() -> bool + Send + Sync>;

pub struct Faults {
    records: Arc<SqliteStore>,
    blobs: Arc<FsBlobStore>,
    spool: Arc<IntakeSpool>,
    producer: Arc<IntakeSpool>,
    unread: AtomicUsize,
    unsent: OnceLock<PortError>,
}

impl Faults {
    #[must_use]
    pub fn of(opened: &Opened, producer: &Arc<IntakeSpool>) -> Self {
        Self {
            records: opened.records.clone(),
            blobs: opened.blobs.clone(),
            spool: opened.spool.clone(),
            producer: Arc::clone(producer),
            unread: AtomicUsize::new(0),
            unsent: OnceLock::new(),
        }
    }

    #[must_use]
    pub fn any(&self) -> bool {
        self.first().is_some()
    }

    #[must_use]
    pub fn named(&self, data: &Path) -> Option<Refusal> {
        let (part, found) = match self.first()? {
            Faulted::Records(fault) => (RECORDS, fault.to_string()),
            Faulted::Blobs(fault) => (BLOBS, fault.to_string()),
            Faulted::Spool => (SPOOL, "the spool's handle is dead".to_owned()),
            Faulted::Producer => (SPOOL, "the producer's handle is dead".to_owned()),
            Faulted::Unsent(error) => (SANDBOX, error.to_string()),
            Faulted::Unread => {
                let found = format!("the store's scope did not read at {UNREAD} steps in a row");
                (RECORDS, found)
            }
        };
        Some(Refusal::new(FAULTED, data.join(part).display(), found))
    }

    fn first(&self) -> Option<Faulted> {
        if let Some(fault) = self.records.fault() {
            return Some(Faulted::Records(fault));
        }
        if let Some(fault) = self.blobs.fault() {
            return Some(Faulted::Blobs(fault));
        }
        if self.spool.is_dead() {
            return Some(Faulted::Spool);
        }
        if self.producer.is_dead() {
            return Some(Faulted::Producer);
        }
        if let Some(error) = self.unsent.get() {
            return Some(Faulted::Unsent(error.clone()));
        }
        (self.unread.load(Ordering::Relaxed) >= UNREAD).then_some(Faulted::Unread)
    }

    fn counted(&self, stepped: &Stepped) {
        if *stepped == Stepped::Unread {
            self.unread.fetch_add(1, Ordering::Relaxed);
        } else {
            self.unread.store(0, Ordering::Relaxed);
        }
    }
}

enum Faulted {
    Records(tod_store_sqlite::Fault),
    Blobs(tod_blob_fs::Fault),
    Spool,
    Producer,
    Unsent(PortError),
    Unread,
}

/// The health status and the refusal returned by `named` share the same fault reason.
pub(super) const FAULTED: Reason = Reason::Stores;

#[must_use]
pub fn run(
    mut stepper: Stepper,
    faults: &Faults,
    mut wait: Wait,
    stop_asked: &StopAsked,
    stops: &Stops,
    health: &mut HealthFile,
    board: &Board,
) -> u8 {
    let store = stepper.store.clone();
    let base = board.spool.base_position();
    let mut called: Option<Timestamp> = None;
    #[cfg(feature = "agent")]
    let streak = &mut (health.layout.data().join(SANDBOX), false);
    let mut seen = vec![None; stepper.worker_sources.len()];
    let mut told = Told::default();
    loop {
        if stop_asked() {
            return 0;
        }
        #[cfg(feature = "agent")]
        if let Some(jobs) = &stepper.jobs
            && let Ok(now) = store.now()
            && let Err(error) = hand_over(jobs, now, &faults.producer, &board.shown, stops, streak)
        {
            let _ = faults.unsent.set(error);
            return ended(&stepper, health, board);
        }
        let before = positions(&stepper);
        if any_moved(&mut seen, &before, base) {
            faults.blobs.arrivals();
        }
        let stepped = stepper.step();
        let noted_held = stepper.took;
        if noted_held {
            faults.blobs.arrivals();
        }
        faults.counted(&stepped);
        let period = store.now().ok().filter(|now| due(called, *now));
        if let Some(now) = period {
            for source in &stepper.worker_sources {
                let _ = stepper.reader.raise_alerts(source);
            }
            if let Ok(standing) = stepper.reader.unheld_alerts() {
                health.unheld = !standing.is_empty();
            }
            called = Some(now);
        }
        stepper.pass_held = faults.blobs.pass_held();
        #[cfg(all(feature = "host-os", feature = "listener-https"))]
        let mut say = super::said_by;
        #[cfg(not(all(feature = "host-os", feature = "listener-https")))]
        let mut say = |_, _| true;
        board.tell(&stepper, health, &mut told, period.is_some(), &mut say);
        stops(Stop::Stepped(&stepped));
        if faults.any() {
            return ended(&stepper, health, board);
        }
        // `worker.midway()` reports the most recent pass, so only `Stepped::Passed(_)` gives a result for the current
        // step.
        let midway = matches!(stepped, Stepped::Passed(_)) && stepper.worker.midway();
        if stepped.idle() && !midway && !stepper.more {
            let after = positions(&stepper);
            // `any_moved` processes `after` for the next pass's comparison even when `noted_held` suppresses the
            // `arrivals` call.
            let advanced = any_moved(&mut seen, &after, base);
            if advanced && !noted_held {
                faults.blobs.arrivals();
            }
            if behind(&before, &after, &stepper, &board.spool) {
                continue;
            }
            let woke = wait(IDLE);
            if faults.any() {
                return ended(&stepper, health, board);
            }
            if woke == Woke::Done {
                return 0;
            }
        }
    }
}

/// `told` takes the begin or the end of a compartment only where `say` answers its line with `true`.
fn turned(
    told: &mut Vec<CompartmentId>,
    now: &[CompartmentId],
    say: &mut dyn FnMut(String) -> bool,
) {
    let begun = "a connection outside the service refused the pass at its log's cut length when it was last tried: no new payload is taken in while that connection stands";
    let ended = "the service no longer reports a held pass";
    let line = |at: &CompartmentId, text| format!("{BLOBS}: compartment {}: {text}", at.scope());
    for at in now {
        if !told.contains(at) && say(line(at, begun)) {
            told.push(*at);
        }
    }
    told.retain(|at| now.contains(at) || !say(line(at, ended)));
}

#[cfg(feature = "agent")]
pub fn hand_over(
    jobs: &UnitDirectory,
    now: Timestamp,
    producer: &IntakeSpool,
    shown: &Shown,
    stops: &Stops,
    streak: &mut (std::path::PathBuf, bool),
) -> Result<(), PortError> {
    let swept = jobs.sweep(now);
    #[cfg(all(feature = "host-os", feature = "listener-https"))]
    if let (Err(error), (sandbox, false)) = (&swept, &*streak) {
        super::said(Refusal::new(FAULTED, sandbox.display(), error));
    }
    streak.1 = swept.is_err();
    let triage = Source::Triage.id();
    for arrival in swept.unwrap_or_default() {
        let order = shown.appending();
        let appended = producer.append(&triage, &arrival);
        shown.fail(&triage, appended.as_ref().err().map(PortError::kind));
        drop(order);
        if let (Ok(_), Some(job)) = (appended, arrival.correlation_id()) {
            stops(Stop::Appended);
            jobs.sent(job)?;
        }
    }
    Ok(())
}

/// An empty first page can move the cursor to the spool's base. Deliveries have positions above the base.
fn moved(seen: &mut Option<Position>, read: Option<Position>, base: Position) -> bool {
    let Some(read) = read else { return false };
    seen.replace(read)
        .is_some_and(|last| last != read && read > base)
}

fn positions(stepper: &Stepper) -> Vec<Option<Position>> {
    let read = |source: &SourceId| {
        let row = stepper.store.get(&Key::SourceCursor(source.clone()));
        match row.ok()??.into_record() {
            Record::SourceCursor(cursor) => Some(cursor.position),
            _ => None,
        }
    };
    stepper.worker_sources.iter().map(read).collect()
}

fn any_moved(seen: &mut [Option<Position>], read: &[Option<Position>], base: Position) -> bool {
    let sources = seen.iter_mut().zip(read);
    // Evaluating `moved` first lets it update `seen` even when `any` is already `true`.
    sources.fold(false, |any, (seen, read)| moved(seen, *read, base) || any)
}

/// An idle step that advances the cursor of a source in `worker_sources` with spool entries remaining skips the `IDLE`
/// wait.
fn behind(
    before: &[Option<Position>],
    after: &[Option<Position>],
    stepper: &Stepper,
    spool: &IntakeSpool,
) -> bool {
    let mut read = before.iter().zip(after).zip(&stepper.worker_sources);
    read.any(|((before, after), source)| {
        let read = (*before, *after, spool.last(source).ok());
        matches!(read, (Some(before), Some(after), Some(last)) if before < after && after < last)
    })
}

fn ended(stepper: &Stepper, health: &mut HealthFile, board: &Board) -> u8 {
    let status = unhealthy(health);
    board.post(stepper, health);
    status
}

fn due(called: Option<Timestamp>, now: Timestamp) -> bool {
    called.is_none_or(|at| now.as_millis().saturating_sub(at.as_millis()) >= ALERTS_MS)
}

/// Writes `unhealthy` with the reason `stores` and answers 1, whatever the write answers.
#[must_use]
pub fn unhealthy(health: &mut HealthFile) -> u8 {
    let _ = health.write(Status::Unhealthy(FAULTED));
    1
}

#[cfg(test)]
mod tests {
    use super::{ALERTS_MS, POSITIONS, Told, Wait, Woke, due, moved, turned, wait_on, waking};
    use std::sync::mpsc;
    use std::time::{Duration, Instant};
    use tod_core::records::{CompartmentId, Position, ScopeId, Timestamp};

    fn at(millis: u64) -> Timestamp {
        Timestamp::from_millis(millis)
    }

    fn answered<const N: usize>(mut wait: Wait) -> mpsc::Receiver<[Woke; N]> {
        let (answer, answers) = mpsc::channel();
        std::thread::spawn(move || answer.send([Duration::MAX; N].map(&mut wait)));
        answers
    }

    #[test]
    fn a_wait_with_no_period_stands_until_a_wake_reaches_it() {
        let (wake, woken) = mpsc::sync_channel(0);
        let answers = answered(wait_on(woken));
        for wait in ["first", "second"] {
            wake.send(())
                .unwrap_or_else(|_| panic!("the {wait} wait takes no wake"));
        }
        assert_eq!(answers.recv(), Ok([Woke::Again; 2]));
    }

    #[test]
    fn a_wait_with_no_period_ends_where_every_wake_is_dropped() {
        let (wait, wake) = waking();
        drop(wake);
        assert_eq!(answered(wait).recv(), Ok([Woke::Again]));
    }

    #[test]
    fn the_position_moved_where_a_reading_differs_from_the_last_one_that_answered() {
        let mut seen = None;
        let base = Position::new(2).unwrap();
        for (row, read, answer) in [
            ("the first reading", Some(3), false),
            ("the same position", Some(3), false),
            ("another", Some(5), true),
            ("the same behind a move", Some(5), false),
            ("a failed reading", None, false),
            ("another behind a failed reading", Some(6), true),
            ("a second failed reading", None, false),
            ("the same behind a failed reading", Some(6), false),
        ] {
            assert_eq!(
                moved(&mut seen, read.and_then(Position::new), base),
                answer,
                "{row}"
            );
        }
    }

    #[test]
    fn reaching_the_aligned_end_of_a_full_spool_counts_as_a_delivery() {
        let mut seen = Some(Position::START);
        let base = Position::new(POSITIONS).unwrap();
        assert!(!moved(&mut seen, None, base));
        assert!(moved(&mut seen, Position::new(2 * POSITIONS), base));
    }

    #[test]
    fn the_period_counts_elapsed_store_time_up_to_the_clock_ceiling() {
        assert!(due(None, at(0)));
        assert!(due(None, at(u64::MAX)));
        assert!(due(Some(at(5)), at(5 + ALERTS_MS)));
        assert!(!due(Some(at(5)), at(4 + ALERTS_MS)));
        assert!(!due(Some(at(5)), at(5)));
        assert!(!due(Some(at(5)), at(4)));
        let below = u64::MAX - ALERTS_MS;
        assert!(due(Some(at(below)), at(u64::MAX)));
        assert!(!due(Some(at(below + 1)), at(u64::MAX)));
        assert!(!due(Some(at(u64::MAX)), at(u64::MAX)));
    }

    #[test]
    fn each_held_compartment_is_told_once_at_its_begin_and_once_at_its_end() {
        let [a, b] = [0xa, 0xb].map(|draw| ScopeId::mint(at(0), draw).expect("an id"));
        let [a, b] = [a, b].map(CompartmentId::of);
        let begun = |digit| {
            format!(
                "blobs: compartment 0000000000000000000000000000000{digit}: a connection outside the service refused the pass at its log's cut length when it was last tried: no new payload is taken in while that connection stands"
            )
        };
        let ended = |digit| {
            format!(
                "blobs: compartment 0000000000000000000000000000000{digit}: the service no longer reports a held pass"
            )
        };
        let mut told = Vec::new();
        let mut pass = |now: &[CompartmentId]| {
            let mut lines = Vec::new();
            turned(&mut told, now, &mut |line| {
                lines.push(line);
                true
            });
            lines
        };
        let none = Vec::<String>::new();
        assert_eq!(pass(&[]), none);
        assert_eq!(pass(&[a]), [begun('a')]);
        for _ in 0..9 {
            assert_eq!(pass(&[a]), none);
        }
        assert_eq!(pass(&[]), [ended('a')]);
        assert_eq!(pass(&[]), none);
        assert_eq!(pass(&[a, b]), [begun('a'), begun('b')]);
        assert_eq!(pass(&[b]), [ended('a')]);
        assert_eq!(pass(&[a]), [begun('a'), ended('b')]);
        assert_eq!(pass(&[a, b]), [begun('b')], "one joins the other");
        // Of each pass: the compartments, how many of its lines are written, and each line that it says.
        told.clear();
        for (now, written, said) in [
            (&[a, b][..], 1, vec![begun('a'), begun('b')]),
            (&[a, b], 0, vec![begun('b')]),
            (&[a, b], 1, vec![begun('b')]),
            (&[], 1, vec![ended('a'), ended('b')]),
            (&[], 1, vec![ended('b')]),
            (&[a], 0, vec![begun('a')]),
            (&[], 1, vec![]),
        ] {
            let mut lines = Vec::new();
            turned(&mut told, now, &mut |line| {
                lines.push(line);
                lines.len() <= written
            });
            assert_eq!(lines, said, "{written} written");
        }
        // Of a pass: moment, period's end, compartments, lines written, and the last letter of each line's second part.
        let (mut told, made) = (Told::default(), Instant::now());
        for (moment, period, held, written, said) in [
            (0, true, &[a][..], 0, "ad"),
            (1, false, &[a, b], 1, "b"),
            (29_999, false, &[a, b], 9, ""),
            (30_000, false, &[a, b], 1, "ad"),
            (59_999, true, &[a, b], 0, "d"),
            (89_999, false, &[], 9, "bad"),
        ] {
            let (mut read, now) = (String::new(), made + Duration::from_millis(moment));
            let lead = (Some(12_000), moment == 0);
            told.states(held, lead, (now, period), &mut |line| {
                read.extend(line.split(": ").nth(1).and_then(|part| part.chars().last()));
                read.len() <= written
            });
            assert_eq!(read, said, "at {moment} ms");
        }
    }
}
