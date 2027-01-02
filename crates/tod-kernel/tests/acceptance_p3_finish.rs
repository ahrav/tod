//! The graded cases of the finish and the two wait rules of the tasks, leases and waits package: a finish names
//! the first check it fails (W-5), a completion leaves `Pending` only beside its settled wait (W-6), and a
//! `Continue` step that marks an event handled names the wait or the effect that continues it (W-7). The size
//! cases hold that a step over `TRANSACTION_BOUND` entries answers `TooLarge` only where every row its commit
//! names stands as its plan read it and a second lookup returns each new wait's planned completion, and plans
//! again otherwise, and that a registration whose commit holds
//! a body past `MAX_BODY_LEN` answers `TooLarge` from the store's refusal. Every kernel handle runs over a store
//! whose `scan` panics; stored state is read through the observer handle.
//! For a valid transaction on an available store, a look's first commit attempt after lease loss returns `Fenced`.
//! The kernel maps `Fenced` to `LeaseLost` and stops retrying.

mod support;

use std::sync::{Arc, Mutex};

use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::ports::intake::{Arrival, Batch, Intake};
use tod_core::ports::record_store::{
    CommitError, DueIndex, Expect, Guard, InMemoryRecordStore, IndexEntry, PageLimit,
    PendingSummary, Put, Record, RecordKind, RecordStore, TRANSACTION_BOUND, Transaction,
    Versioned,
};
use tod_core::ports::wiring::Ports;
use tod_core::records::{
    CancelRule, Claim, ClaimId, ClaimState, CompartmentId, ConnectionId, ContentHash,
    CorrelationId, DeliveredBy, DeliveryId, DeliveryKey, EffectKind, Event, EventId, EventKind,
    EventStatus, EvidenceRef, IntakeFailure, Key, Link, LinkId, LinkKind, MAX_BODY_LEN,
    OperationId, OperationState, Origin, RunId, ScopeId, Serves, SourceCursor, SourceId, Statement,
    Subject, SubjectId, SubjectKind, Task, TaskId, TaskState, Timestamp, Trigger, Wait, WaitState,
    WorkerId, encode,
};
use tod_core::verbs::AuditOutcome::{Caught, Due};
use tod_core::verbs::{
    EffectRequest, HealthState, IntakeOutcome, Lease, SettleOutcome, Settlement, Step, StepEnd,
};
use tod_kernel::{CheckStage, Kernel, KernelError};

use support::{
    BlobLog, Handoff, Hooked, NoScan, Rig, START, Stream, arrival, assert_refused,
    assert_refused_after_hook, kernel_of, peer_put, snapshot, tod_seed, tracker, wait_on,
};

/// The deadline of every wait a case registers, 50 ms past the rig's start.
const DEADLINE: u64 = START + 50;

/// One row's ports: the rig, whose kernel runs over `store`, a wrapper whose `scan` panics.
struct Fx {
    rig: Rig,
    store: Arc<NoScan>,
    /// The seed's number for this case, carried in every payload and copy a row writes.
    n: u64,
}

impl Fx {
    fn new(n: u64) -> Self {
        let (rig, store) = Rig::over(NoScan::over);
        Self { rig, store, n }
    }

    fn kernel(&self) -> &Kernel {
        &self.rig.kernel
    }

    fn observer(&self) -> &InMemoryRecordStore {
        self.rig.observer()
    }

    fn home(&self) -> CompartmentId {
        CompartmentId::of(self.rig.scope)
    }

    /// Asserts that `call` through the rig's kernel returns `Err(want)` and writes, commits and sends nothing.
    #[track_caller]
    fn refused<T: std::fmt::Debug>(
        &self,
        want: KernelError,
        call: impl FnOnce() -> Result<T, KernelError>,
    ) {
        let records = self.store.records();
        assert_refused(self.observer(), records, &self.rig.destination, want, call);
    }

    /// Pass the `Hooked` instance used by `call` so the assertion checks the corresponding records.
    #[track_caller]
    fn refused_through<T: std::fmt::Debug>(
        &self,
        hooked: &Hooked,
        want: KernelError,
        call: impl FnOnce() -> Result<T, KernelError>,
    ) {
        let (records, destination) = (hooked.records(), &self.rig.destination);
        assert_refused(self.observer(), records, destination, want, call);
    }

    /// Pass the `Hooked` instance used by `call` so the assertion checks the corresponding records.
    #[track_caller]
    fn refused_after_hook<T: std::fmt::Debug>(
        &self,
        hooked: &Hooked,
        handoff: &Handoff,
        want: KernelError,
        call: impl FnOnce() -> Result<T, KernelError>,
    ) {
        let (records, destination) = (hooked.records(), &self.rig.destination);
        assert_refused_after_hook(self.observer(), records, destination, handoff, want, call);
    }

    /// A kernel of a further worker over a fresh wrapper whose `scan` panics, and that wrapper.
    fn worker(&self) -> (Kernel, Arc<NoScan>) {
        let store = NoScan::over(self.rig.worker_store());
        let kernel = kernel_of(&self.rig, store.clone(), self.rig.destination.clone());
        (kernel, store)
    }

    /// The worker's hooked store shares the rig's rows and clock and has its own commit counter and kill
    /// control.
    fn hooked(&self) -> (Kernel, Arc<Hooked>) {
        let store = Hooked::over(self.rig.worker_store());
        let kernel = kernel_of(&self.rig, store.clone(), self.rig.destination.clone());
        (kernel, store)
    }

    /// The returned `BlobLog` records only payload puts from the hooked worker's kernel.
    fn logged(&self) -> (Kernel, Arc<Hooked>, Arc<BlobLog>) {
        let (store, blobs) = (
            Hooked::over(self.rig.worker_store()),
            BlobLog::over(&self.rig),
        );
        let mut ports: Ports = self.rig.ports.worker().ports();
        ports.record_store = store.clone();
        ports.destination = self.rig.destination.clone();
        ports.blob_store = blobs.clone();
        let worker = WorkerId::mint(self.rig.at(), self.rig.draw()).unwrap();
        (Kernel::new(ports, worker), store, blobs)
    }

    fn probed(&self, fault: bool) -> (Kernel, Arc<Probe>, Arc<Hooked>) {
        let hooked = Hooked::over(self.rig.worker_store());
        let probe = Probe::over(hooked.clone(), fault);
        let kernel = kernel_of(&self.rig, probe.clone(), self.rig.destination.clone());
        (kernel, probe, hooked)
    }

    /// A task of the rig's scope that serves `serves`, committed by the fixture and claimed by the rig's kernel.
    fn task(&self, serves: Serves) -> Lease {
        let id = TaskId::mint(self.rig.at(), self.rig.draw()).unwrap();
        let task = Task::new(id, serves, self.rig.scope, self.home(), self.rig.at());
        self.rig.put(Record::Task(task));
        self.rig.kernel.claim(id).unwrap()
    }

    fn subject(&self, kind: &str) -> SubjectId {
        let id = SubjectId::mint(self.rig.at(), self.rig.draw()).unwrap();
        let kind = SubjectKind::new(kind).unwrap();
        let subject = Subject::new(id, kind, self.rig.scope, self.home(), self.rig.at());
        self.rig.put(Record::Subject(subject));
        id
    }

    /// The bytes of a copy or a payload labelled `label`, distinct across labels and seeds.
    fn bytes(&self, label: &str) -> Vec<u8> {
        format!("{label} ({})", self.n).into_bytes()
    }

    /// A `judges` link of origin `origin` from a judge subject of its own to `finding`, in `compartment`, whose
    /// evidence is the one blob of `copy`.
    fn link(&self, finding: SubjectId, origin: Origin, copy: &[u8], at: CompartmentId) -> Link {
        let evidence = vec![EvidenceRef::Blob(ContentHash::of(copy))];
        self.link_of(finding, origin, "judges", evidence, at)
    }

    /// A link of kind `kind` and origin `origin` from a judge subject of its own to `finding`, in
    /// `compartment`, with `evidence` as its evidence.
    fn link_of(
        &self,
        finding: SubjectId,
        origin: Origin,
        kind: &str,
        evidence: Vec<EvidenceRef>,
        at: CompartmentId,
    ) -> Link {
        let link = self.new_link(finding, origin, kind, evidence, at);
        self.rig.put(Record::Link(link.clone()));
        link
    }

    /// The record of `link_of`, left for the caller to store. Its id sorts after every link minted before it.
    fn new_link(
        &self,
        finding: SubjectId,
        origin: Origin,
        kind: &str,
        evidence: Vec<EvidenceRef>,
        at: CompartmentId,
    ) -> Link {
        let id = LinkId::mint(self.rig.at(), self.rig.draw()).unwrap();
        let (from, kind) = (self.subject("check"), LinkKind::new(kind).unwrap());
        let scope = self.rig.scope;
        let mut link = Link::new(id, from, finding, kind, origin, scope, at, self.rig.at());
        link.evidence = evidence;
        link
    }

    /// A verifier scope under the rig's scope, whose compartment no scope of a task's chain reads.
    fn verifier(&self) -> ScopeId {
        let id = ScopeId::mint(self.rig.at(), self.rig.draw()).unwrap();
        let scope = self.rig.scope_record(id, Some(self.rig.scope), &[id]);
        self.rig.put(Record::Scope(scope));
        id
    }

    /// A result as a verifier writes it: a claim on `finding` in `state`, in the verifier's scope and
    /// compartment, whose evidence holds the blob of each of `copies`.
    fn result(
        &self,
        finding: SubjectId,
        verifier: ScopeId,
        state: ClaimState,
        copies: &[&[u8]],
    ) -> Claim {
        let id = ClaimId::mint(self.rig.at(), self.rig.draw()).unwrap();
        let run = RunId::mint(self.rig.at(), self.rig.draw()).unwrap();
        let statement = Statement::new("the verifier ran the copy this result cites").unwrap();
        let compartment = CompartmentId::of(verifier);
        let at = self.rig.at();
        let mut claim = Claim::new(
            id,
            finding,
            statement,
            run,
            false,
            verifier,
            compartment,
            at,
        );
        claim.state = state;
        let blob = |copy: &&[u8]| EvidenceRef::Blob(ContentHash::of(copy));
        claim.evidence = copies.iter().map(blob).collect();
        self.rig.put(Record::Claim(claim.clone()));
        claim
    }

    /// A pending event bound to `task`, taken in through the rig's kernel, with `correlation` where given.
    fn event(
        &self,
        key: &str,
        task: Option<TaskId>,
        correlation: Option<CorrelationId>,
    ) -> EventId {
        let mut taken = arrival(&format!("{key}-{}", self.n));
        if let Some(task) = task {
            taken = taken.with_task(task);
        }
        if let Some(correlation) = correlation {
            taken = taken.with_correlation_id(correlation);
        }
        self.rig.take_in(taken)
    }

    fn effect(&self, kind: &str, label: &str) -> EffectRequest {
        EffectRequest::new(EffectKind::new(kind).unwrap(), tracker(), self.bytes(label))
    }

    /// The operation id of an effect of `kind` to the tracker, derived from the values the fixture wrote.
    fn operation_id(&self, task: TaskId, serves: Serves, kind: &str) -> OperationId {
        let kind = EffectKind::new(kind).unwrap();
        OperationId::derive(self.home(), task, serves, &kind, &tracker())
    }

    /// Moves the store's clock to the deadline and settles `correlation` by its timeout.
    fn time_out(&self, correlation: CorrelationId) {
        self.observer().set(Timestamp::from_millis(DEADLINE));
        let settled = self.kernel().settle_wait(correlation, Settlement::Timeout);
        assert_eq!(settled, Ok(SettleOutcome::Settled));
    }

    /// Every record that holds `entry`, read through the observer handle.
    fn holding(&self, entry: IndexEntry) -> Vec<Versioned> {
        self.observer()
            .records_with(&entry, None, PageLimit::MAX)
            .unwrap()
    }
}

/// `Probe` logs each `records_with` entry, the store version each `get` returned, and counts every
/// `pending_events_by_correlation` call, including calls that return the injected fault. With `fault` set, a
/// correlation read after the wrapped handle's first commit since construction returns
/// `PortErrorKind::Unavailable`. After `fail_get` names a key, the next `get` of that key returns the same
/// fault once the wrapped store has run the read and its hook.
struct Probe {
    inner: Arc<Hooked>,
    fault: bool,
    /// `failing` holds the key whose next `get` returns the injected fault.
    failing: Mutex<Option<Key>>,
    /// The wrapped handle's commit count at construction.
    base: u64,
    log: Mutex<ProbeLog>,
}

#[derive(Default)]
struct ProbeLog {
    entries: Vec<IndexEntry>,
    /// Each `get` in call order: its key and the store version of the row it returned.
    gets: Vec<(Key, Option<u64>)>,
    correlation_reads: usize,
    faults: usize,
    /// Each transaction handed to `commit`, applied or refused, in call order.
    commits: Vec<Transaction>,
}

impl Probe {
    fn over(inner: Arc<Hooked>, fault: bool) -> Arc<Self> {
        let base = inner.records().commits();
        let log = Mutex::new(ProbeLog::default());
        Arc::new(Self {
            inner,
            fault,
            failing: Mutex::new(None),
            base,
            log,
        })
    }

    /// `fail_get` makes the next `get` of `key` return `PortErrorKind::Unavailable`.
    fn fail_get(&self, key: Key) {
        *self.failing.lock().unwrap() = Some(key);
    }

    /// `gets_of` counts reads of `key`, including reads that return the injected fault.
    fn gets_of(&self, key: &Key) -> usize {
        let log = self.log();
        log.gets.iter().filter(|(got, _)| got == key).count()
    }

    fn log(&self) -> std::sync::MutexGuard<'_, ProbeLog> {
        self.log.lock().unwrap()
    }

    /// How many `records_with` calls named `entry`.
    fn reads_of(&self, entry: &IndexEntry) -> usize {
        self.log()
            .entries
            .iter()
            .filter(|read| *read == entry)
            .count()
    }

    /// The store version that the first `get` of `key` returned to the kernel.
    fn first_get(&self, key: &Key) -> Option<u64> {
        let log = self.log();
        let (_, version) = log.gets.iter().find(|(got, _)| got == key)?;
        *version
    }
}

impl RecordStore for Probe {
    fn max_version(&self) -> u64 {
        self.inner.max_version()
    }

    fn now(&self) -> Result<Timestamp, PortError> {
        self.inner.now()
    }

    fn get(&self, key: &Key) -> Result<Option<Versioned>, PortError> {
        let row = self.inner.get(key)?;
        let version = row.as_ref().map(Versioned::version);
        let mut log = self.log();
        log.gets.push((key.clone(), version));
        let mut failing = self.failing.lock().unwrap();
        if failing.as_ref() == Some(key) {
            *failing = None;
            log.faults += 1;
            return Err(PortError::new(
                PortErrorKind::Unavailable,
                "a placed read fault",
            ));
        }
        Ok(row)
    }

    fn scan(&self, kind: RecordKind) -> Result<Vec<Versioned>, PortError> {
        panic!("a kernel verb scans the {kind:?} records")
    }

    fn event_by_delivery(&self, delivery: &DeliveryId) -> Result<Option<Versioned>, PortError> {
        self.inner.event_by_delivery(delivery)
    }

    fn pending_event_summary(&self, source: &SourceId) -> Result<PendingSummary, PortError> {
        self.inner.pending_event_summary(source)
    }

    fn pending_events_by_correlation(
        &self,
        correlation: CorrelationId,
        after: Option<EventId>,
        limit: PageLimit,
    ) -> Result<Vec<Versioned>, PortError> {
        let committed = self.inner.records().commits() > self.base;
        let mut log = self.log();
        log.correlation_reads += 1;
        if self.fault && committed {
            log.faults += 1;
            return Err(PortError::new(
                PortErrorKind::Unavailable,
                "a placed read fault",
            ));
        }
        drop(log);
        self.inner
            .pending_events_by_correlation(correlation, after, limit)
    }

    fn open_waits_of_task(
        &self,
        task: TaskId,
        after: Option<CorrelationId>,
        limit: PageLimit,
    ) -> Result<Vec<Versioned>, PortError> {
        self.inner.open_waits_of_task(task, after, limit)
    }

    fn records_with(
        &self,
        entry: &IndexEntry,
        after: Option<&Key>,
        limit: PageLimit,
    ) -> Result<Vec<Versioned>, PortError> {
        self.log().entries.push(entry.clone());
        self.inner.records_with(entry, after, limit)
    }

    fn records_due(
        &self,
        index: DueIndex,
        through: Timestamp,
        after: Option<&(Timestamp, Key)>,
        limit: PageLimit,
    ) -> Result<Vec<Versioned>, PortError> {
        self.inner.records_due(index, through, after, limit)
    }

    fn commit(&self, transaction: Transaction) -> Result<(), CommitError> {
        self.log().commits.push(transaction.clone());
        self.inner.commit(transaction)
    }
}

fn without(rows: Vec<Versioned>, key: &Key) -> Vec<Versioned> {
    rows.into_iter()
        .filter(|row| row.record().key() != *key)
        .collect()
}

fn finish(handled: Vec<EventId>, effects: Vec<EffectRequest>) -> Step {
    Step::new(handled, vec![], effects, StepEnd::Finish)
}

fn proceed(handled: Vec<EventId>, effects: Vec<EffectRequest>) -> Step {
    Step::new(handled, vec![], effects, StepEnd::Continue)
}

fn stamp() -> DeliveredBy {
    DeliveredBy::Connection(ConnectionId::new("intake").unwrap())
}

const UNPROVEN: KernelError = KernelError::Unproven(CheckStage::ProtectedCheck);
const UNEVIDENCED: KernelError = KernelError::Unproven(CheckStage::Evidence);

/// An audit reads every result on the one blob of the finding's one owner `audits` link, and a failed read fails it.
#[test]
fn an_audit_rests_on_each_result_of_its_one_owner_link() {
    let fx = Fx::new(tod_seed());
    let (finding, verifier) = (fx.subject("finding"), fx.verifier());
    let [done, cancelled] = [(); 2].map(|()| fx.task(Serves::Finding(finding)));
    let [judged, copy] = ["judged", "audited"].map(|label| fx.bytes(label));
    let blob = |copy: &[u8]| EvidenceRef::Blob(ContentHash::of(copy));
    let audits = |origin, copies| fx.link_of(finding, origin, "audits", copies, fx.home());
    let result = |state, copy: &[u8]| fx.result(finding, verifier, state, &[copy]);
    fx.link(finding, Origin::Owner, &judged, fx.home());
    result(ClaimState::Verified, &judged);
    let (kernel, store) = fx.hooked();
    assert_eq!(kernel.commit_step(&done, finish(vec![], vec![])), Ok(()));
    let audit = || kernel.audit(done.task);
    assert_eq!(audit(), Ok(Due), "a judges link alone");
    audits(Origin::Agent, vec![blob(&judged)]);
    assert_eq!(audit(), Ok(Due), "an agent's link");
    let mut link = audits(Origin::Owner, vec![blob(&judged), blob(&copy)]);
    assert_eq!(audit(), Ok(Due), "a link of two blobs");
    link.evidence.remove(0);
    fx.rig.put(Record::Link(link));
    for _ in 0..PageLimit::MAX.get() {
        result(ClaimState::Verified, &copy);
        fx.link_of(finding, Origin::Owner, "cites", vec![], fx.home());
    }
    result(ClaimState::Disputed, &copy);
    assert_eq!(audit(), Ok(Caught), "a dispute past the first page");
    result(ClaimState::Verified, &copy);
    assert_eq!(audit(), Ok(Caught), "a verified result behind a dispute");
    store.fail_read_of(IndexEntry::ResultOf(finding), PortErrorKind::Unavailable);
    assert_eq!(audit(), Err(KernelError::Unavailable));
    audits(Origin::Owner, vec![blob(&copy)]);
    assert_eq!(audit(), Ok(Due), "a second audits link past the first page");
    assert_eq!(kernel.cancel_task(cancelled.task), Ok(()));
    let refused = Err(KernelError::IllegalTransition);
    assert_eq!(kernel.audit(cancelled.task), refused);
}

/// An unseen `judges` link passes by one blob whose `Verified` result still stands when the finish commits.
#[test]
fn an_unseen_link_passes_by_its_one_blob_at_the_commit() {
    let fx = Fx::new(tod_seed());
    let (finding, verifier) = (fx.subject("finding"), fx.verifier());
    let lease = fx.task(Serves::Finding(finding));
    let (copy, outside) = (fx.bytes("the unseen copy"), CompartmentId::of(verifier));
    let mut link = fx.link_of(finding, Origin::Owner, "judges", vec![], outside);
    let mut result = fx.result(finding, verifier, ClaimState::Verified, &[&copy]);
    let (kernel, store) = fx.hooked();
    let commit = || kernel.commit_step(&lease, finish(vec![], vec![]));
    let unproven = Err(KernelError::Unproven(CheckStage::UnseenRun));
    assert_eq!(commit(), unproven, "a link of no blob");
    link.evidence = vec![EvidenceRef::Blob(ContentHash::of(&copy))];
    fx.rig.put(Record::Link(link));
    result.state = ClaimState::Disputed;
    store.before_commit(peer_put(&fx.rig, Record::Claim(result)));
    assert_eq!(commit(), unproven, "a result disputed ahead of the commit");
}

mod acceptance {
    mod p3 {
        use super::super::*;

        const STAGES: &str = "acceptance::p3::finish_names_first_failing_stage";
        const ONCE: &str = "acceptance::p3::completion_leaves_pending_only_beside_its_settled_wait";
        const MARK: &str = "acceptance::p3::handled_mark_names_its_continuation";
        const MOVED_TASK: &str =
            "acceptance::p3::a_finish_over_the_bound_beside_a_moved_task_row_plans_again";
        const REGISTERED: &str =
            "acceptance::p3::a_park_over_the_bound_beside_a_registered_wait_plans_again";
        const WITNESS: &str =
            "acceptance::p3::a_park_over_the_bound_whose_witness_settled_plans_again";
        const DISPATCHED: &str =
            "acceptance::p3::a_step_over_the_bound_beside_a_dispatched_operation_plans_again";
        const REBOUND: &str =
            "acceptance::p3::a_step_over_the_bound_with_a_rebound_event_plans_again";
        const BODY: &str = "acceptance::p3::a_registration_past_the_body_bound_answers_too_large";
        const EACH_PLAN: &str =
            "acceptance::p3::a_step_over_the_bound_whose_row_moves_in_each_plan_is_contended";
        const UNMOVED: &str =
            "acceptance::p3::a_step_over_the_bound_with_nothing_moved_answers_before_its_commit";
        const FAULT: &str =
            "acceptance::p3::a_park_over_the_bound_whose_size_check_read_fails_answers_unavailable";
        const SHARED: &str =
            "acceptance::p3::a_park_over_the_bound_spends_one_budget_on_a_moved_row_and_conflicts";
        const LATE: &str =
            "acceptance::p3::a_park_over_the_bound_beside_a_late_completion_plans_again";
        const TOGETHER: &str =
            "acceptance::p3::a_step_over_the_bound_beside_completions_of_one_commit_plans_again";
        const BEHIND: &str =
            "acceptance::p3::a_task_row_moved_behind_the_size_check_keeps_too_large";
        const THIRD: &str =
            "acceptance::p3::a_finish_commits_beside_a_third_commit_that_read_a_moved_row";
        const UNCOUNTED: &str =
            "acceptance::p3::a_finish_commits_beside_an_uncounted_result_disputed_behind_its_walk";
        const EACH_WAIT: &str =
            "acceptance::p3::a_park_over_the_bound_repeats_the_lookup_of_each_new_wait";
        const PAST_PAGE: &str =
            "acceptance::p3::a_step_over_the_bound_finds_a_completion_past_a_page_again";
        const EACH_LOOKUP: &str =
            "acceptance::p3::a_step_over_the_bound_whose_lookup_differs_in_each_plan_is_contended";
        const LOST: &str = "acceptance::p3::a_look_under_a_lost_lease_writes_nothing";

        /// `Taken` pairs each stored event's ID with the correlation ID of its arrival at the hook's intake.
        type Taken = Arc<Mutex<Vec<(EventId, CorrelationId)>>>;

        type Woken = Arc<Mutex<Vec<(CorrelationId, TaskState)>>>;

        /// `TaskPuts` holds, for each commit that applied through the hooked store, the task rows it put.
        type TaskPuts = Arc<Mutex<Vec<Vec<Task>>>>;

        /// A task that serves a finding holds an open wait, an `Intended` operation and an owner link with no
        /// result. Its finish carries one handled event and names the wait check, then `Evidence`, then
        /// `ProtectedCheck` as each is cured, and then commits.
        fn stages_in_order(n: u64) {
            let fx = Fx::new(n);
            let finding = fx.subject("finding");
            let serves = Serves::Finding(finding);
            let lease = fx.task(serves);
            let copy = fx.bytes("the protected copy of the check");
            fx.link(finding, Origin::Owner, &copy, fx.home());
            let verifier = fx.verifier();
            let correlation = fx.rig.correlation();
            let registered = fx
                .kernel()
                .register_wait(&lease, wait_on(correlation, DEADLINE));
            assert_eq!(registered, Ok(WaitState::Open));
            let operation = fx.operation_id(lease.task, serves, "comment");
            let requested = fx
                .kernel()
                .request_effect(&lease, fx.effect("comment", "work"));
            assert_eq!(requested, Ok(operation));
            let event = fx.event("finish", Some(lease.task), None);
            let step = || finish(vec![event], vec![]);
            let commit = || fx.kernel().commit_step(&lease, step());
            fx.refused(KernelError::IllegalTransition, commit);
            fx.time_out(correlation);
            fx.refused(UNEVIDENCED, commit);
            let sent = fx.kernel().dispatch(&lease, operation);
            assert_eq!(sent, Ok(OperationState::Confirmed));
            fx.refused(UNPROVEN, commit);
            fx.result(finding, verifier, ClaimState::Verified, &[&copy]);
            assert_eq!(commit(), Ok(()));
            assert_eq!(fx.rig.task(lease.task).0.state, TaskState::Done);
            assert_eq!(fx.rig.event_status(event), EventStatus::Handled);
            let texts = [
                (
                    KernelError::IllegalTransition,
                    "the record's state refuses the move",
                ),
                (UNEVIDENCED, "the finish fails the Evidence stage"),
                (UNPROVEN, "the finish fails the ProtectedCheck stage"),
            ];
            for (refusal, text) in texts {
                assert_eq!(refusal.to_string(), text, "the refusal's text");
            }
        }

        /// A task whose one operation rests in `state`, reached through the verbs, finishes at `Evidence`.
        fn unconfirmed_refuses(n: u64, state: OperationState) {
            let fx = Fx::new(n);
            let lease = fx.task(Serves::Goal);
            let operation = fx.operation_id(lease.task, Serves::Goal, "comment");
            let requested = fx
                .kernel()
                .request_effect(&lease, fx.effect("comment", "work"));
            assert_eq!(requested, Ok(operation));
            let (sent, faults, sends) = match state {
                OperationState::Intended => (None, 0, vec![]),
                OperationState::Dispatched => {
                    fx.rig.destination.fail_next(PortErrorKind::Unavailable);
                    (Some(Err(KernelError::Unavailable)), 1, vec![])
                }
                OperationState::Unknown => {
                    fx.rig.ports.destination().drop_next_request();
                    (Some(Ok(OperationState::Unknown)), 0, vec![operation])
                }
                OperationState::Failed => {
                    fx.rig.destination.fail_next(PortErrorKind::Refused);
                    (Some(Ok(OperationState::Failed)), 1, vec![])
                }
                OperationState::Confirmed => unreachable!("a confirmed operation passes"),
            };
            if let Some(want) = sent {
                assert_eq!(fx.kernel().dispatch(&lease, operation), want, "{state:?}");
            }
            assert_eq!(fx.rig.destination.faults_ran(), faults, "{state:?}");
            let backing = fx.rig.ports.destination().sends(&tracker());
            assert_eq!(backing, sends, "{state:?}: the backing destination's sends");
            assert_eq!(fx.rig.operation(operation).state, state);
            let held = fx.rig.ports.destination().writes(&tracker());
            assert!(held.is_empty(), "{state:?}: the destination holds no write");
            let commit = || fx.kernel().commit_step(&lease, finish(vec![], vec![]));
            fx.refused(UNEVIDENCED, commit);
        }

        /// A task that serves a finding holds an `Intended` operation and an owner link with no result. A step
        /// that continues and a step that parks beside a new wait both commit: the stages judge a finish alone.
        fn other_ends_unjudged(n: u64) {
            let fx = Fx::new(n);
            let finding = fx.subject("finding");
            let lease = fx.task(Serves::Finding(finding));
            let copy = fx.bytes("the protected copy of the check");
            fx.link(finding, Origin::Owner, &copy, fx.home());
            let requested = fx
                .kernel()
                .request_effect(&lease, fx.effect("comment", "work"));
            assert!(requested.is_ok(), "the intent is stored");
            let unjudged = proceed(vec![], vec![]);
            assert_eq!(fx.kernel().commit_step(&lease, unjudged), Ok(()));
            let waits = vec![wait_on(fx.rig.correlation(), DEADLINE)];
            let park = Step::new(vec![], waits, vec![], StepEnd::Park);
            assert_eq!(fx.kernel().commit_step(&lease, park), Ok(()));
            assert_eq!(fx.rig.task(lease.task).0.state, TaskState::Waiting);
        }

        /// A task holds two operations. With either one `Intended` beside the other `Confirmed`, the finish
        /// fails `Evidence`; with both `Confirmed`, it commits.
        fn one_left_unconfirmed(n: u64) {
            for left in [0, 1] {
                let fx = Fx::new(n);
                let lease = fx.task(Serves::Goal);
                let operations = ["comment", "label"].map(|kind| {
                    let operation = fx.operation_id(lease.task, Serves::Goal, kind);
                    let requested = fx.kernel().request_effect(&lease, fx.effect(kind, "work"));
                    assert_eq!(requested, Ok(operation));
                    operation
                });
                let confirm = |operation| {
                    let sent = fx.kernel().dispatch(&lease, operation);
                    assert_eq!(sent, Ok(OperationState::Confirmed));
                };
                confirm(operations[1 - left]);
                let commit = || fx.kernel().commit_step(&lease, finish(vec![], vec![]));
                fx.refused(UNEVIDENCED, commit);
                confirm(operations[left]);
                assert_eq!(commit(), Ok(()), "operation {left} confirmed last");
                assert_eq!(fx.rig.task(lease.task).0.state, TaskState::Done);
            }
        }

        /// A finishing step that carries a new intent fails `Evidence` and stores no payload; once that
        /// action is confirmed, a finish that names it again commits.
        fn intent_refuses(n: u64) {
            let fx = Fx::new(n);
            let lease = fx.task(Serves::Goal);
            let first = fx.effect("comment", "in the finish");
            let commit = |effect: EffectRequest| {
                fx.kernel()
                    .commit_step(&lease, finish(vec![], vec![effect]))
            };
            fx.refused(UNEVIDENCED, || commit(first.clone()));
            let blobs = fx.rig.ports.ports().blob_store;
            let hash = ContentHash::of(&first.payload);
            assert_eq!(blobs.get(fx.home(), &hash), Ok(None), "no blob put");
            let operation = fx.operation_id(lease.task, Serves::Goal, "comment");
            let requested = fx
                .kernel()
                .request_effect(&lease, fx.effect("comment", "earlier"));
            assert_eq!(requested, Ok(operation));
            let sent = fx.kernel().dispatch(&lease, operation);
            assert_eq!(sent, Ok(OperationState::Confirmed));
            let confirmed = fx.rig.row(&Key::Operation(operation));
            let reworded = fx.effect("comment", "reworded");
            let reworded_hash = ContentHash::of(&reworded.payload);
            let (kernel, hooked) = fx.hooked();
            for _ in 0..2 {
                hooked.after_get(Key::Operation(operation), || {});
            }
            let step = finish(vec![], vec![reworded]);
            assert_eq!(kernel.commit_step(&lease, step), Ok(()));
            assert_eq!(
                hooked.ran().after_get,
                1,
                "one point read of the named operation"
            );
            assert_eq!(fx.rig.task(lease.task).0.state, TaskState::Done);
            let operations = fx.holding(IndexEntry::OperationTask(lease.task));
            assert_eq!(operations.len(), 1, "the repeat made no new operation");
            assert_eq!(
                fx.rig.row(&Key::Operation(operation)),
                confirmed,
                "the finish puts no operation row"
            );
            let stored = blobs.get(fx.home(), &reworded_hash);
            assert_eq!(stored, Ok(None), "the finish stores no payload");
        }

        /// The seed orders the owner links among agent links, an owner link of another kind, an account and a
        /// result on another copy. The visible link holds an event and one blob. A dispute on that blob fails
        /// `ProtectedCheck` on either side of a verified result in key order. Once the visible results pass,
        /// the unseen link fails `UnseenRun` with no result, with a dispute alone, and with a dispute beside
        /// a verified result. The finish commits once both results are verified.
        fn what_counts(stream: &mut Stream, n: u64) {
            let fx = Fx::new(n);
            let finding = fx.subject("finding");
            let lease = fx.task(Serves::Finding(finding));
            let verifier = fx.verifier();
            let outside = CompartmentId::of(verifier);
            let event = fx.event("finish", Some(lease.task), None);
            let copy = fx.bytes("the protected copy");
            let (agent, unchecked) = (
                fx.bytes("an agent's copy"),
                fx.bytes("an agent's other copy"),
            );
            let (other, unseen) = (fx.bytes("another copy"), fx.bytes("an unseen copy"));
            let blob = |bytes: &[u8]| EvidenceRef::Blob(ContentHash::of(bytes));
            let mut order = [0, 1, 2, 3, 4, 5, 6];
            stream.shuffle(&mut order);
            for decoy in order {
                match decoy {
                    0 => {
                        let evidence = vec![EvidenceRef::Event(event), blob(&copy)];
                        fx.link_of(finding, Origin::Owner, "judges", evidence, fx.home());
                    }
                    1 => {
                        fx.link(finding, Origin::Agent, &agent, fx.home());
                        fx.result(finding, verifier, ClaimState::Verified, &[&agent]);
                    }
                    2 => drop(fx.link(finding, Origin::Agent, &unchecked, fx.home())),
                    3 => drop(fx.result(finding, verifier, ClaimState::Claimed, &[&copy])),
                    4 => drop(fx.result(finding, verifier, ClaimState::Verified, &[&other])),
                    5 => drop(fx.link(finding, Origin::Owner, &unseen, outside)),
                    _ => {
                        let evidence = vec![blob(&unseen)];
                        fx.link_of(finding, Origin::Owner, "cites", evidence, fx.home());
                    }
                }
            }
            let commit = || fx.kernel().commit_step(&lease, finish(vec![event], vec![]));
            fx.refused(UNPROVEN, commit);
            let mut disputed = fx.result(finding, verifier, ClaimState::Disputed, &[&copy]);
            fx.refused(UNPROVEN, commit);
            let verified = fx.result(finding, verifier, ClaimState::Verified, &[&copy]);
            fx.refused(UNPROVEN, commit);
            disputed.state = ClaimState::Verified;
            fx.rig.put(Record::Claim(disputed));
            let mut later = fx.result(finding, verifier, ClaimState::Disputed, &[&copy]);
            assert!(
                verified.id < later.id,
                "the dispute sorts after a verified result"
            );
            fx.refused(UNPROVEN, commit);
            later.state = ClaimState::Verified;
            fx.rig.put(Record::Claim(later));
            fx.result(finding, verifier, ClaimState::Disputed, &[&other]);
            let unproven = KernelError::Unproven(CheckStage::UnseenRun);
            fx.refused(unproven.clone(), commit);
            let mut held = fx.result(finding, verifier, ClaimState::Disputed, &[&unseen]);
            fx.refused(unproven.clone(), commit);
            held.state = ClaimState::Verified;
            fx.rig.put(Record::Claim(held));
            let mut second = fx.result(finding, verifier, ClaimState::Disputed, &[&unseen]);
            fx.refused(unproven, commit);
            second.state = ClaimState::Verified;
            fx.rig.put(Record::Claim(second));
            assert_eq!(commit(), Ok(()));
            assert_eq!(fx.rig.task(lease.task).0.state, TaskState::Done);
        }

        /// An owner `judges` link whose evidence holds two blobs, each with a passing result, fails
        /// `ProtectedCheck`, and so does one whose evidence holds no blob.
        fn blob_count(n: u64, blobs: usize) {
            let fx = Fx::new(n);
            let finding = fx.subject("finding");
            let lease = fx.task(Serves::Finding(finding));
            let verifier = fx.verifier();
            let event = fx.event("finish", Some(lease.task), None);
            let mut evidence = vec![EvidenceRef::Event(event)];
            for index in 0..blobs {
                let copy = fx.bytes(&format!("copy {index} of the check"));
                evidence.push(EvidenceRef::Blob(ContentHash::of(&copy)));
                fx.result(finding, verifier, ClaimState::Verified, &[&copy]);
            }
            fx.link_of(finding, Origin::Owner, "judges", evidence, fx.home());
            let (kernel, probe, hooked) = fx.probed(false);
            let commit = || kernel.commit_step(&lease, finish(vec![event], vec![]));
            let destination = &fx.rig.destination;
            assert_refused(
                fx.observer(),
                hooked.records(),
                destination,
                UNPROVEN,
                commit,
            );
            let results = probe.reads_of(&IndexEntry::ResultOf(finding));
            assert_eq!(results, 0, "{blobs} blobs: the results stay unread");
        }

        /// A finishing step that names another task's settled wait fails the wait check while its own task
        /// holds a stored `Open` wait. A finishing step whose own new wait is planned `Open` fails the wait
        /// check; one whose new wait is born `Completed` beside its pending completion commits, also with the
        /// other task's settled wait named beside it.
        fn own_waits(n: u64) {
            let fx = Fx::new(n);
            let lease = fx.task(Serves::Goal);
            let (fresh, answered) = (fx.rig.correlation(), fx.rig.correlation());
            let waiting = |correlations: &[CorrelationId]| {
                let wait = |&correlation| wait_on(correlation, DEADLINE);
                let waits = correlations.iter().map(wait).collect();
                Step::new(vec![], waits, vec![], StepEnd::Finish)
            };
            let commit = |correlations: &[CorrelationId]| {
                fx.kernel().commit_step(&lease, waiting(correlations))
            };
            let other = fx.task(Serves::Goal);
            let (held, theirs) = (fx.rig.correlation(), fx.rig.correlation());
            for (holder, correlation) in [(&lease, held), (&other, theirs)] {
                let request = wait_on(correlation, DEADLINE);
                let registered = fx.kernel().register_wait(holder, request);
                assert_eq!(registered, Ok(WaitState::Open));
            }
            fx.time_out(theirs);
            fx.refused(KernelError::IllegalTransition, || commit(&[theirs]));
            let settled = fx.kernel().settle_wait(held, Settlement::Timeout);
            assert_eq!(settled, Ok(SettleOutcome::Settled));
            fx.refused(KernelError::IllegalTransition, || commit(&[fresh]));
            let completion = fx.event("answer", None, Some(answered));
            assert_eq!(commit(&[answered, theirs]), Ok(()));
            assert_eq!(fx.rig.wait(answered).state, WaitState::Completed);
            assert_eq!(fx.rig.event_status(completion), EventStatus::Handled);
            assert_eq!(fx.rig.task(lease.task).0.state, TaskState::Done);
            let fx = Fx::new(n);
            let lease = fx.task(Serves::Goal);
            let answered = fx.rig.correlation();
            let completion = fx.event("answer", None, Some(answered));
            let waits = vec![wait_on(answered, DEADLINE)];
            let alone = Step::new(vec![], waits, vec![], StepEnd::Finish);
            assert_eq!(fx.kernel().commit_step(&lease, alone), Ok(()));
            assert_eq!(fx.rig.wait(answered).state, WaitState::Completed);
            assert_eq!(fx.rig.event_status(completion), EventStatus::Handled);
            assert_eq!(fx.rig.task(lease.task).0.state, TaskState::Done);
        }

        /// A missing parent fails `ProtectedCheck`. Once stored, the parent and child each lack a different
        /// link's read grant. INT-10 requires both unseen links to pass. The finish fails `UnseenRun` until then and checks
        /// the child and parent scope versions in its commit.
        fn unresolved_chain(n: u64) {
            let fx = Fx::new(n);
            let finding = fx.subject("finding");
            let [child, parent] =
                [(); 2].map(|()| ScopeId::mint(fx.rig.at(), fx.rig.draw()).unwrap());
            // The child reads the verifier's compartment and its parent does not, so a link there stays
            // outside the chain's read set.
            let (verifier, auditor) = (fx.verifier(), fx.verifier());
            let reads = [fx.rig.scope, verifier];
            let scope = fx.rig.scope_record(child, Some(parent), &reads);
            fx.rig.put(Record::Scope(scope));
            let unseen = fx.bytes("a copy the parent cannot read");
            let hidden = fx.bytes("a copy the child cannot read");
            let id = TaskId::mint(fx.rig.at(), fx.rig.draw()).unwrap();
            let serves = Serves::Finding(finding);
            fx.rig.put(Record::Task(Task::new(
                id,
                serves,
                child,
                fx.home(),
                fx.rig.at(),
            )));
            let lease = fx.kernel().claim(id).unwrap();
            let commit = || fx.kernel().commit_step(&lease, finish(vec![], vec![]));
            fx.refused(UNPROVEN, commit);
            fx.link(finding, Origin::Owner, &unseen, CompartmentId::of(verifier));
            fx.link(finding, Origin::Owner, &hidden, CompartmentId::of(auditor));
            let root = fx.rig.scope_record(parent, None, &[fx.rig.scope, auditor]);
            fx.rig.put(Record::Scope(root));
            let unproven = KernelError::Unproven(CheckStage::UnseenRun);
            fx.refused(unproven.clone(), commit);
            let mut first = fx.result(finding, verifier, ClaimState::Verified, &[&unseen]);
            fx.refused(unproven.clone(), commit);
            first.state = ClaimState::Claimed;
            fx.rig.put(Record::Claim(first.clone()));
            fx.result(finding, auditor, ClaimState::Verified, &[&hidden]);
            fx.refused(unproven, commit);
            first.state = ClaimState::Verified;
            fx.rig.put(Record::Claim(first));
            let chain = [child, parent].map(|scope| {
                let key = Key::Scope(scope);
                let version = fx.rig.row(&key).version();
                Guard::Check(key, Expect::Version(version))
            });
            let (kernel, hooked) = fx.hooked();
            let commits = applied(&hooked);
            let committed = kernel.commit_step(&lease, finish(vec![], vec![]));
            assert_eq!(committed, Ok(()));
            let commits = commits.lock().unwrap();
            let [commit] = &commits[..] else {
                panic!("the finish applied {} commits", commits.len())
            };
            for scope in &chain {
                assert!(
                    commit.guards().contains(scope),
                    "the commit checks {scope:?}"
                );
            }
        }

        /// Two passing results stand on the link's copy. A peer moves the first in key order to `Disputed`
        /// between the finish's reads and its commit, which fails the finish's guard; the fresh judgment fails
        /// `ProtectedCheck`.
        fn moved_result(n: u64) {
            let fx = Fx::new(n);
            let finding = fx.subject("finding");
            let lease = fx.task(Serves::Finding(finding));
            let verifier = fx.verifier();
            let copy = fx.bytes("the protected copy");
            fx.link(finding, Origin::Owner, &copy, fx.home());
            let mut moved = fx.result(finding, verifier, ClaimState::Verified, &[&copy]);
            let second = fx.result(finding, verifier, ClaimState::Verified, &[&copy]);
            assert!(moved.id < second.id, "the moved result is the first");
            moved.state = ClaimState::Disputed;
            let (kernel, hooked) = fx.hooked();
            let (handoff, observer) = (Handoff::new(), fx.rig.worker_store());
            let put = peer_put(&fx.rig, Record::Claim(moved));
            let handed = handoff.clone();
            hooked.before_commit(move || {
                put();
                handed.hand(&observer);
            });
            let records = hooked.records();
            let commit = || kernel.commit_step(&lease, finish(vec![], vec![]));
            let destination = &fx.rig.destination;
            assert_refused_after_hook(
                fx.observer(),
                records,
                destination,
                &handoff,
                UNPROVEN,
                commit,
            );
            assert_eq!(hooked.ran().before_commit, 1, "the peer's commit ran");
            assert_eq!(fx.rig.task(lease.task).0.state, TaskState::Running);
        }

        /// A peer rewrites the one passing result with identical field values between the finish's reads and its
        /// commit, so the finish's guard on that result conflicts; the fresh judgment walks the finding's
        /// results again and commits `Done` under the result's new version.
        fn rewritten_result(n: u64) {
            let fx = Fx::new(n);
            let finding = fx.subject("finding");
            let lease = fx.task(Serves::Finding(finding));
            let verifier = fx.verifier();
            let copy = fx.bytes("the protected copy");
            fx.link(finding, Origin::Owner, &copy, fx.home());
            let result = fx.result(finding, verifier, ClaimState::Verified, &[&copy]);
            let key = Key::Claim(result.id);
            let raised = fx.rig.row(&key).version() + 1;
            let (kernel, probe, hooked) = fx.probed(false);
            let commits = applied(&hooked);
            let put = peer_put(&fx.rig, Record::Claim(result));
            let first = probe.clone();
            hooked.before_commit(move || {
                for entry in [
                    IndexEntry::OperationTask(lease.task),
                    IndexEntry::ResultOf(finding),
                ] {
                    assert_eq!(
                        first.reads_of(&entry),
                        1,
                        "one read of {entry:?} before the conflict"
                    );
                }
                put();
            });
            let committed = kernel.commit_step(&lease, finish(vec![], vec![]));
            assert_eq!(hooked.ran().before_commit, 1, "the peer's put ran");
            assert_eq!(committed, Ok(()), "the fresh judgment passes the result");
            assert_eq!(
                hooked.commit_attempts(),
                [Err(CommitError::Conflict(key.clone())), Ok(())],
                "the guard on the result conflicts and the next plan commits"
            );
            let walks = probe.reads_of(&IndexEntry::ResultOf(finding));
            assert_eq!(walks, 2, "the conflict starts a fresh judgment");
            let plans = probe.reads_of(&IndexEntry::OperationTask(lease.task));
            assert_eq!(plans, 2, "the conflict runs the finish's plan again");
            assert_eq!(fx.rig.task(lease.task).0.state, TaskState::Done);
            let commits = commits.lock().unwrap();
            let [commit] = &commits[..] else {
                panic!("the finish applied {} commits", commits.len())
            };
            let guard = Guard::Check(key, Expect::Version(raised));
            assert!(
                commit.guards().contains(&guard),
                "the commit checks the result at version {raised}"
            );
        }

        /// Where counted rows outnumber the commit's free slots, a finish still commits `Done` in one commit of at
        /// most `TRANSACTION_BOUND` entries. Its guards are the fence, a check of each scope version observed before
        /// `commit_step`, then a check of each counted row in link-key order, a link before its result, while the
        /// commit has room. The kernel reads each key once per occurrence in `counted[held..]`. Where `shared` is
        /// set, every link cites the same protected copy and pairs with the same result key.
        fn too_large(n: u64, links: usize, events: usize, chained: bool, shared: bool) {
            let fx = Fx::new(n);
            let finding = fx.subject("finding");
            let (lease, chain) = finding_task(&fx, finding, chained);
            let verifier = fx.verifier();
            let (mut pairs, mut cited) = (Vec::new(), None);
            for index in 0..links {
                let label = match shared {
                    true => "the shared protected copy".to_owned(),
                    false => format!("the protected copy of check {index}"),
                };
                let copy = fx.bytes(&label);
                let judge = fx.link(finding, Origin::Owner, &copy, fx.home());
                let result = match (&cited, shared) {
                    (Some(key), true) => Key::clone(key),
                    _ => Key::Claim(
                        fx.result(finding, verifier, ClaimState::Verified, &[&copy])
                            .id,
                    ),
                };
                cited = Some(result.clone());
                pairs.push((Key::Link(judge.id), result));
            }
            pairs.sort();
            let counted: Vec<_> = pairs
                .into_iter()
                .flat_map(|(link, result)| [link, result])
                .collect();
            let handled = bound_events(&fx, lease.task, events);
            let check = |key: &Key| {
                let version = fx.rig.row(key).version();
                Guard::Check(key.clone(), Expect::Version(version))
            };
            // The fence, the task's put, the handled events and the scope checks.
            let fixed = 2 + events + chain.len();
            let held = counted.len().min(TRANSACTION_BOUND - fixed);
            let fence = Guard::Fence(lease.task, lease.token);
            let scopes = chain.iter().map(|&scope| check(&Key::Scope(scope)));
            let guards: Vec<_> = std::iter::once(fence)
                .chain(scopes)
                .chain(counted[..held].iter().map(check))
                .collect();
            let (kernel, probe, hooked) = fx.probed(false);
            let commits = applied(&hooked);
            let committed = kernel.commit_step(&lease, finish(handled.clone(), vec![]));
            let rule =
                format!("{links} links, {events} events, chained: {chained}, shared: {shared}");
            assert_eq!(committed, Ok(()), "{rule}");
            assert_eq!(fx.rig.task(lease.task).0.state, TaskState::Done, "{rule}");
            let commits = commits.lock().unwrap();
            let [commit] = &commits[..] else {
                panic!("{rule}: the finish applied {} commits", commits.len())
            };
            assert_eq!(
                commit.len(),
                fixed + held,
                "{rule}: counted checks fill the room"
            );
            assert_eq!(
                commit.guards(),
                &guards[..],
                "{rule}: the fence, each scope, then the counted rows that fit"
            );
            let past = &counted[held..];
            for key in &counted {
                let reads = past.iter().filter(|row| *row == key).count();
                assert_eq!(probe.gets_of(key), reads, "{rule}: reads of {key:?} by key");
            }
            let task = Key::Task(lease.task);
            assert_eq!(probe.gets_of(&task), 1, "{rule}: one read of the task");
            for &id in &handled {
                assert_eq!(fx.rig.event_status(id), EventStatus::Handled, "{rule}");
            }
        }

        /// `finding_task` returns the lease for the task serving `finding` and its scope chain: the rig's scope,
        /// or a child and its parent where `chained` is set.
        fn finding_task(fx: &Fx, finding: SubjectId, chained: bool) -> (Lease, Vec<ScopeId>) {
            let serves = Serves::Finding(finding);
            if !chained {
                return (fx.task(serves), vec![fx.rig.scope]);
            }
            let [child, parent] =
                [(); 2].map(|()| ScopeId::mint(fx.rig.at(), fx.rig.draw()).unwrap());
            let reads = [fx.rig.scope];
            let lower = fx.rig.scope_record(child, Some(parent), &reads);
            fx.rig.put(Record::Scope(lower));
            fx.rig
                .put(Record::Scope(fx.rig.scope_record(parent, None, &reads)));
            let id = TaskId::mint(fx.rig.at(), fx.rig.draw()).unwrap();
            let task = Task::new(id, serves, child, fx.home(), fx.rig.at());
            fx.rig.put(Record::Task(task));
            (fx.kernel().claim(id).unwrap(), vec![child, parent])
        }

        /// Under a chain of one or two scopes, the last of the 32 counted links and its `Verified` result both fall
        /// outside the finish commit's guard slots.
        fn past_room(fx: &Fx, finding: SubjectId) -> (Link, Claim) {
            let verifier = fx.verifier();
            let mut last = None;
            for index in 0..32 {
                let copy = fx.bytes(&format!("the protected copy of check {index}"));
                let judge = fx.link(finding, Origin::Owner, &copy, fx.home());
                let result = fx.result(finding, verifier, ClaimState::Verified, &[&copy]);
                last = Some((judge, result));
            }
            last.unwrap()
        }

        /// A peer updates a counted row outside the commit's guard slots just before the finish reads it by key,
        /// so the finish replans and the call returns `UNPROVEN`.
        fn moved_past_room(n: u64, chained: bool, link: bool) {
            let fx = Fx::new(n);
            let finding = fx.subject("finding");
            let (lease, _) = finding_task(&fx, finding, chained);
            let (mut judge, mut result) = past_room(&fx, finding);
            let moved = if link {
                let replaced = fx.bytes("a copy no result cites");
                judge.evidence = vec![EvidenceRef::Blob(ContentHash::of(&replaced))];
                Record::Link(judge)
            } else {
                result.state = ClaimState::Disputed;
                Record::Claim(result)
            };
            let (kernel, probe, hooked) = fx.probed(false);
            let (handoff, observer) = (Handoff::new(), fx.rig.worker_store());
            let (key, put, handed) = (moved.key(), peer_put(&fx.rig, moved), handoff.clone());
            let (owner, walked) = (IndexEntry::OwnerLinkTo(finding), Arc::new(Mutex::new(0)));
            let (seen, counter, entry) = (walked.clone(), probe.clone(), owner.clone());
            hooked.before_get(key, move || {
                *seen.lock().unwrap() = counter.reads_of(&entry);
                put();
                handed.hand(&observer);
            });
            let commit = || kernel.commit_step(&lease, finish(vec![], vec![]));
            fx.refused_after_hook(&hooked, &handoff, UNPROVEN, commit);
            let rule = format!("chained: {chained}, the link moved: {link}");
            assert_eq!(hooked.ran().before_get, 1, "{rule}: the peer's commit ran");
            assert_eq!(
                fx.rig.task(lease.task).0.state,
                TaskState::Running,
                "{rule}"
            );
            let plans = probe.reads_of(&IndexEntry::OperationTask(lease.task));
            assert_eq!(plans, 2, "{rule}: the finish planned again");
            let first = *walked.lock().unwrap();
            let walks = probe.reads_of(&owner);
            assert!(walks > first, "{rule}: the second plan walked the links");
            assert_eq!(walks, 4, "{rule}: two plans, each walking the links twice");
        }

        /// A peer rewrites the last counted result, its value unchanged, just before each of seven plans reads it by
        /// key, then rewrites the task row before the eighth plan's commit. The moved rows and the conflict share
        /// the call's eight plans, so the finish answers `Contended`.
        fn moved_rows_and_a_conflict(n: u64) {
            let fx = Fx::new(n);
            let finding = fx.subject("finding");
            let lease = fx.task(Serves::Finding(finding));
            let (_, result) = past_room(&fx, finding);
            let (kernel, probe, hooked) = fx.probed(false);
            for _ in 0..7 {
                let put = peer_put(&fx.rig, Record::Claim(result.clone()));
                hooked.before_get(Key::Claim(result.id), put);
            }
            let put = peer_put(&fx.rig, Record::Task(fx.rig.task(lease.task).0));
            let (handoff, observer) = (Handoff::new(), fx.rig.worker_store());
            let handed = handoff.clone();
            hooked.before_commit(move || {
                put();
                handed.hand(&observer);
            });
            let commit = || kernel.commit_step(&lease, finish(vec![], vec![]));
            fx.refused_after_hook(&hooked, &handoff, KernelError::Contended, commit);
            let ran = hooked.ran();
            assert_eq!(
                (ran.before_get, ran.before_commit),
                (7, 1),
                "each peer put ran"
            );
            let plans = probe.reads_of(&IndexEntry::OperationTask(lease.task));
            assert_eq!(plans, 8, "each moved row and the conflict spent one plan");
            let conflict = vec![Err(CommitError::Conflict(Key::Task(lease.task)))];
            assert_eq!(
                hooked.commit_attempts(),
                conflict,
                "the eighth plan reached its commit"
            );
        }

        /// The finish's read by key of a counted result outside the commit's guard slots fails, so the finish
        /// answers `Unavailable` and attempts no commit.
        fn point_read_fails(n: u64) {
            let fx = Fx::new(n);
            let finding = fx.subject("finding");
            let lease = fx.task(Serves::Finding(finding));
            let (_, result) = past_room(&fx, finding);
            let (kernel, probe, hooked) = fx.probed(false);
            probe.fail_get(Key::Claim(result.id));
            let commit = || kernel.commit_step(&lease, finish(vec![], vec![]));
            fx.refused_through(&hooked, KernelError::Unavailable, commit);
            assert_eq!(probe.log().faults, 1, "the read by key met the fault");
            let attempts = hooked.commit_attempts();
            assert_eq!(attempts, vec![], "no plan reached its commit");
        }

        /// With 63 handled events, a goal-serving finish exceeds the bound and returns `TooLarge`, leaving stored
        /// state unchanged; with 62 it commits `Done`.
        fn truly_over(n: u64) {
            let fx = Fx::new(n);
            let lease = fx.task(Serves::Goal);
            let handled = bound_events(&fx, lease.task, 63);
            let commit = || fx.kernel().commit_step(&lease, finish(handled, vec![]));
            fx.refused(KernelError::TooLarge, commit);
            let fx = Fx::new(n);
            let lease = fx.task(Serves::Goal);
            let handled = bound_events(&fx, lease.task, 62);
            let (kernel, hooked) = fx.hooked();
            let commits = applied(&hooked);
            let committed = kernel.commit_step(&lease, finish(handled.clone(), vec![]));
            assert_eq!(committed, Ok(()), "62 handled events fit the bound");
            assert_eq!(fx.rig.task(lease.task).0.state, TaskState::Done);
            let commits = commits.lock().unwrap();
            let [commit] = &commits[..] else {
                panic!("the finish applied {} commits", commits.len())
            };
            assert_eq!(
                commit.len(),
                TRANSACTION_BOUND,
                "the fence, the 62 handled events and the task fill the bound"
            );
            for &id in &handled {
                let status = fx.rig.event_status(id);
                assert_eq!(
                    status,
                    EventStatus::Handled,
                    "the commit at the bound marks {id:?}"
                );
            }
        }

        /// With 63 handled events, a finding-serving finish checks the result by key before enforcing the size
        /// bound. If a peer disputes the result just before that read, the finish returns `UNPROVEN`.
        fn disputed_over_bound(n: u64) {
            let fx = Fx::new(n);
            let finding = fx.subject("finding");
            let lease = fx.task(Serves::Finding(finding));
            let verifier = fx.verifier();
            let copy = fx.bytes("the counted copy");
            fx.link(finding, Origin::Owner, &copy, fx.home());
            let mut disputed = fx.result(finding, verifier, ClaimState::Verified, &[&copy]);
            let result = Key::Claim(disputed.id);
            disputed.state = ClaimState::Disputed;
            let handled = bound_events(&fx, lease.task, 63);
            let (kernel, probe, hooked) = fx.probed(false);
            let (handoff, observer) = (Handoff::new(), fx.rig.worker_store());
            let (put, handed) = (peer_put(&fx.rig, Record::Claim(disputed)), handoff.clone());
            hooked.before_get(result, move || {
                put();
                handed.hand(&observer);
            });
            let commit = || kernel.commit_step(&lease, finish(handled, vec![]));
            fx.refused_after_hook(&hooked, &handoff, UNPROVEN, commit);
            assert_eq!(hooked.ran().before_get, 1, "the peer's commit ran");
            let result_of = IndexEntry::ResultOf(finding);
            assert_eq!(probe.reads_of(&result_of), 2, "the finish planned again");
            assert_eq!(fx.rig.task(lease.task).0.state, TaskState::Running);
        }

        /// With one counted link and 62 handled events, a finding-serving finish's fixed part exceeds the bound,
        /// and the finish returns `TooLarge` before attempting a commit.
        fn fixed_part_over(n: u64) {
            let fx = Fx::new(n);
            let finding = fx.subject("finding");
            let lease = fx.task(Serves::Finding(finding));
            let verifier = fx.verifier();
            let copy = fx.bytes("the counted copy");
            let judge = fx.link(finding, Origin::Owner, &copy, fx.home());
            let result = fx.result(finding, verifier, ClaimState::Verified, &[&copy]);
            let handled = bound_events(&fx, lease.task, 62);
            let (kernel, probe, hooked) = fx.probed(false);
            let commit = || kernel.commit_step(&lease, finish(handled.clone(), vec![]));
            fx.refused_through(&hooked, KernelError::TooLarge, commit);
            let attempts = hooked.commit_attempts();
            assert_eq!(attempts, vec![], "a plan over the bound reaches no commit");
            for key in [Key::Link(judge.id), Key::Claim(result.id)] {
                assert_eq!(probe.gets_of(&key), 1, "{key:?} is read again by key");
            }
            let scope = Key::Scope(fx.rig.scope);
            assert_eq!(
                probe.gets_of(&scope),
                2,
                "the size check reads the scope again"
            );
            for &id in &handled {
                let reads = probe.gets_of(&Key::Event(id));
                assert_eq!(reads, 2, "the plan and the size check read {id:?}");
            }
            let task = probe.gets_of(&Key::Task(lease.task));
            assert_eq!(
                task, 3,
                "the plan, the size check and the lease's second acceptance"
            );
        }

        /// INT-10 requires the unseen owner link to pass before a finish over 63 handled events reaches the
        /// size check. After its verification, a peer grants the read and inserts a dispute on the same copy
        /// as the finish reads the visible link's result by key. The size check detects the moved scope;
        /// the finish replans and refuses the newly visible, disputed link at `ProtectedCheck`.
        fn scope_moved_over_bound(n: u64) {
            let fx = Fx::new(n);
            let finding = fx.subject("finding");
            let lease = fx.task(Serves::Finding(finding));
            let verifier = fx.verifier();
            let copy = fx.bytes("the counted copy");
            fx.link(finding, Origin::Owner, &copy, fx.home());
            let counted = fx.result(finding, verifier, ClaimState::Verified, &[&copy]);
            let unread = fx.verifier();
            let second = fx.bytes("the unseen copy");
            fx.link(finding, Origin::Owner, &second, CompartmentId::of(unread));
            let handled = bound_events(&fx, lease.task, 63);
            fx.refused(KernelError::Unproven(CheckStage::UnseenRun), || {
                fx.kernel()
                    .commit_step(&lease, finish(handled.clone(), vec![]))
            });
            let mut dispute = fx.result(finding, verifier, ClaimState::Verified, &[&second]);
            dispute.id = ClaimId::mint(fx.rig.at(), fx.rig.draw()).unwrap();
            dispute.state = ClaimState::Disputed;
            let scope = fx.rig.scope;
            let granted = fx.rig.scope_record(scope, None, &[scope, unread]);
            let (kernel, probe, hooked) = fx.probed(false);
            let (handoff, observer) = (Handoff::new(), fx.rig.worker_store());
            let (store, handed) = (fx.rig.worker_store(), handoff.clone());
            hooked.before_get(Key::Claim(counted.id), move || {
                let version = store.get(&Key::Scope(scope)).unwrap().unwrap().version();
                let changed = Transaction::new()
                    .put(Record::Scope(granted), Expect::Version(version))
                    .put(Record::Claim(dispute), Expect::Absent);
                assert_eq!(store.commit(changed), Ok(()));
                handed.hand(&observer);
            });
            let commit = || kernel.commit_step(&lease, finish(handled.clone(), vec![]));
            fx.refused_after_hook(&hooked, &handoff, UNPROVEN, commit);
            assert_eq!(hooked.ran().before_get, 1, "the peer's grant ran");
            let result_of = IndexEntry::ResultOf(finding);
            assert_eq!(probe.reads_of(&result_of), 2, "the finish planned again");
            assert_eq!(fx.rig.task(lease.task).0.state, TaskState::Running);
            let event = Key::Event(handled[0]);
            assert_eq!(
                probe.gets_of(&event),
                2,
                "the size check stops at the moved scope"
            );
        }

        /// A goal-serving finish over 63 handled events answers `LeaseLost` where a peer cancels its task right
        /// after the size check reads the task row: the lease's second acceptance behind `TooLarge` sees the cancel.
        fn lost_behind_the_size_check(n: u64) {
            let fx = Fx::new(n);
            let lease = fx.task(Serves::Goal);
            let handled = bound_events(&fx, lease.task, 63);
            let (kernel, hooked) = fx.hooked();
            let (peer, _) = fx.worker();
            let (handoff, observer) = (Handoff::new(), fx.rig.worker_store());
            let (handed, task) = (handoff.clone(), lease.task);
            hooked.after_get(Key::Task(task), || {});
            hooked.after_get(Key::Task(task), move || {
                assert_eq!(peer.cancel_task(task), Ok(()));
                handed.hand(&observer);
            });
            let commit = || kernel.commit_step(&lease, finish(handled, vec![]));
            fx.refused_after_hook(&hooked, &handoff, KernelError::LeaseLost, commit);
            assert_eq!(hooked.ran().after_get, 2, "the cancel ran");
            let reads = hooked.reads(&Key::Task(task));
            assert_eq!(
                reads, 3,
                "the plan, the size check and the lease's second acceptance"
            );
            let attempts = hooked.commit_attempts();
            let fenced = vec![Err(CommitError::Fenced(task))];
            assert_eq!(
                attempts, fenced,
                "the one commit attempt is the fence's judgment of the lease"
            );
        }

        /// Over a handle killed before its first commit, a goal-serving finish over 63 handled events returns
        /// `TooLarge` before attempting a commit, and a finish of 62 of them answers `Unavailable` at its commit.
        fn over_a_killed_handle(n: u64) {
            let fx = Fx::new(n);
            let lease = fx.task(Serves::Goal);
            let handled = bound_events(&fx, lease.task, 63);
            let (kernel, probe, hooked) = fx.probed(false);
            hooked.records().kill_after(0);
            let over = || kernel.commit_step(&lease, finish(handled.clone(), vec![]));
            fx.refused_through(&hooked, KernelError::TooLarge, over);
            let attempts = hooked.commit_attempts();
            assert_eq!(attempts, vec![], "a plan over the bound reaches no commit");
            let fits = || kernel.commit_step(&lease, finish(handled[..62].to_vec(), vec![]));
            fx.refused_through(&hooked, KernelError::Unavailable, fits);
            let attempts = hooked.commit_attempts();
            assert_eq!(
                attempts,
                vec![Err(CommitError::Unavailable)],
                "the handle refuses commits"
            );
            let log = probe.log();
            let [refused] = &log.commits[..] else {
                panic!("the two finishes attempted {} commits", log.commits.len())
            };
            assert_eq!(
                refused.len(),
                TRANSACTION_BOUND,
                "the refused commit holds the fence, the 62 handled events and the task"
            );
            let marked = |put: &&Put| match put.record() {
                Record::Event(event) => event.status == EventStatus::Handled,
                _ => false,
            };
            let marks = refused.puts().iter().filter(marked).count();
            assert_eq!(marks, 62, "the refused commit marks each of the 62 events");
        }

        /// A finding-serving finish of one counted link names a new wait whose pending completion it leaves
        /// unlisted, so its commit puts that completion beside the handled events. With 59 handled events the
        /// fixed part fills the bound and the finish commits 64 entries; with 60 it returns `TooLarge` before
        /// attempting a commit.
        fn completed_wait_at_the_bound(n: u64) {
            for events in [59, 60] {
                let fx = Fx::new(n);
                let finding = fx.subject("finding");
                let lease = fx.task(Serves::Finding(finding));
                let verifier = fx.verifier();
                let copy = fx.bytes("the counted copy");
                let judge = fx.link(finding, Origin::Owner, &copy, fx.home());
                let result = fx.result(finding, verifier, ClaimState::Verified, &[&copy]);
                let correlation = fx.rig.correlation();
                let completion = fx.event("completion", None, Some(correlation));
                let handled = bound_events(&fx, lease.task, events);
                let waits = vec![wait_on(correlation, DEADLINE)];
                let step = Step::new(handled, waits, vec![], StepEnd::Finish);
                let (kernel, probe, hooked) = fx.probed(false);
                let commits = applied(&hooked);
                let call = || kernel.commit_step(&lease, step);
                let rule = format!("{events} handled events");
                if events == 60 {
                    fx.refused_through(&hooked, KernelError::TooLarge, call);
                    let attempts = hooked.commit_attempts();
                    assert_eq!(
                        attempts,
                        vec![],
                        "{rule}: a plan over the bound reaches no commit"
                    );
                } else {
                    assert_eq!(call(), Ok(()), "{rule}");
                    let commits = commits.lock().unwrap();
                    let [commit] = &commits[..] else {
                        panic!("{rule}: the finish applied {} commits", commits.len())
                    };
                    assert_eq!(
                        commit.len(),
                        TRANSACTION_BOUND,
                        "{rule}: the fixed part fills it"
                    );
                    let counted = |guard: &Guard| {
                        matches!(guard, Guard::Check(Key::Link(_) | Key::Claim(_), _))
                    };
                    let checks = commit.guards().iter().filter(|guard| counted(guard));
                    assert_eq!(checks.count(), 0, "{rule}: no counted check fits");
                    assert_eq!(fx.rig.task(lease.task).0.state, TaskState::Done, "{rule}");
                    assert_eq!(
                        fx.rig.wait(correlation).state,
                        WaitState::Completed,
                        "{rule}"
                    );
                    let status = fx.rig.event_status(completion);
                    assert_eq!(status, EventStatus::Handled, "{rule}");
                }
                for key in [Key::Link(judge.id), Key::Claim(result.id)] {
                    let reads = probe.gets_of(&key);
                    assert_eq!(reads, 1, "{rule}: {key:?} is read again by key");
                }
            }
        }

        /// A full `OwnerLinkTo` page of `cites` links precedes one owner `judges` link that lacks a result.
        /// Before the finish reads the second page, one peer commit makes the first link a `judges` link and
        /// gives the second-page link the origin `Agent`. Each committed state fails `ProtectedCheck`, and the
        /// finish fails it too.
        fn link_leaves_behind_a_full_page(n: u64) {
            let fx = Fx::new(n);
            let finding = fx.subject("finding");
            let lease = fx.task(Serves::Finding(finding));
            for index in 0..PageLimit::MAX.get() {
                let copy = fx.bytes(&format!("a cited copy {index}"));
                let evidence = vec![EvidenceRef::Blob(ContentHash::of(&copy))];
                fx.link_of(finding, Origin::Owner, "cites", evidence, fx.home());
            }
            fx.link(
                finding,
                Origin::Owner,
                &fx.bytes("an unjudged copy"),
                fx.home(),
            );
            let entry = IndexEntry::OwnerLinkTo(finding);
            let page = fx.holding(entry.clone());
            assert_eq!(page.len(), PageLimit::MAX.get(), "the first page is full");
            let cursor = page.last().map(|row| row.record().key());
            let past = fx
                .observer()
                .records_with(&entry, cursor.as_ref(), PageLimit::MAX);
            let past = past.unwrap();
            assert_eq!(past.len(), 1, "one link stands past the first page");
            let link_at = |row: &Versioned| match row.record() {
                Record::Link(link) => link.clone(),
                other => panic!("OwnerLinkTo holds links, found {other:?}"),
            };
            let (mut first, mut last) = (link_at(&page[0]), link_at(&past[0]));
            assert_eq!(
                last.kind.as_str(),
                "judges",
                "the judge sorts past the first page"
            );
            first.kind = LinkKind::new("judges").unwrap();
            last.origin = Origin::Agent;
            let (kernel, probe, hooked) = fx.probed(false);
            let (handoff, store) = (Handoff::new(), fx.rig.worker_store());
            let observer = fx.rig.worker_store();
            let swap = Arc::new(Mutex::new(Some((
                first,
                last,
                handoff.clone(),
                observer,
                store,
            ))));
            let walked = Arc::new(Mutex::new(None));
            for _ in 0..8 {
                let (swap, walked) = (swap.clone(), walked.clone());
                let (probe, entry) = (probe.clone(), entry.clone());
                hooked.before_read(move || {
                    // The probe logs a read before this hook runs, so 2 names the second page.
                    if probe.reads_of(&entry) != 2 {
                        return;
                    }
                    let taken = swap.lock().unwrap().take();
                    let Some((first, last, handed, observer, store)) = taken else {
                        return;
                    };
                    let version = |key: &Key| store.get(key).unwrap().unwrap().version();
                    let (a, b) = (Key::Link(first.id), Key::Link(last.id));
                    let both = Transaction::new()
                        .put(Record::Link(first), Expect::Version(version(&a)))
                        .put(Record::Link(last), Expect::Version(version(&b)));
                    assert_eq!(store.commit(both), Ok(()));
                    let left = store.records_with(&entry, None, PageLimit::MAX).unwrap();
                    *walked.lock().unwrap() = Some(left.len());
                    handed.hand(&observer);
                });
            }
            let records = hooked.records();
            let commit = || kernel.commit_step(&lease, finish(vec![], vec![]));
            let destination = &fx.rig.destination;
            assert_refused_after_hook(
                fx.observer(),
                records,
                destination,
                &handoff,
                UNPROVEN,
                commit,
            );
            let left = *walked.lock().unwrap();
            assert_eq!(
                left,
                Some(PageLimit::MAX.get()),
                "the peer's commit leaves one full page under OwnerLinkTo"
            );
            assert_eq!(fx.rig.task(lease.task).0.state, TaskState::Running);
        }

        /// For 30 owner links, the finish transaction contains `TRANSACTION_BOUND - 1` entries. One handled event
        /// raises the count to `TRANSACTION_BOUND`. Both finishes commit with the same number of reads of the
        /// scope row.
        fn at_the_bound(n: u64) {
            let mut reads = Vec::new();
            for handled in [false, true] {
                let fx = Fx::new(n);
                let finding = fx.subject("finding");
                let lease = fx.task(Serves::Finding(finding));
                let verifier = fx.verifier();
                for index in 0..30 {
                    let copy = fx.bytes(&format!("the protected copy of check {index}"));
                    fx.link(finding, Origin::Owner, &copy, fx.home());
                    fx.result(finding, verifier, ClaimState::Verified, &[&copy]);
                }
                let events = if handled {
                    vec![fx.event("finish", Some(lease.task), None)]
                } else {
                    vec![]
                };
                let (kernel, probe, hooked) = fx.probed(false);
                let lens = Arc::new(Mutex::new(Vec::new()));
                let seen = lens.clone();
                hooked.record_commits(move |transaction| {
                    seen.lock().unwrap().push(transaction.len());
                });
                let committed = kernel.commit_step(&lease, finish(events, vec![]));
                assert_eq!(committed, Ok(()), "handled {handled}");
                let bound = tod_core::ports::record_store::TRANSACTION_BOUND;
                let want = bound - usize::from(!handled);
                assert_eq!(*lens.lock().unwrap(), vec![want], "handled {handled}");
                assert_eq!(fx.rig.task(lease.task).0.state, TaskState::Done);
                reads.push(probe.gets_of(&Key::Scope(fx.rig.scope)));
            }
            assert_eq!(
                reads[1], reads[0],
                "at the bound the scope row is read as below it"
            );
        }

        /// Two tasks serve one finding, and the first holds the effect that the second's finish names. That
        /// finish fails `Evidence` while the operation is `Unknown` and commits once a lookup confirms it; the
        /// operation retains `holder.task` after the finisher commits.
        fn shared_operation(n: u64) {
            let fx = Fx::new(n);
            let finding = fx.subject("finding");
            let serves = Serves::Finding(finding);
            let (holder, finisher) = (fx.task(serves), fx.task(serves));
            let operation = fx.operation_id(finisher.task, serves, "comment");
            let requested = fx
                .kernel()
                .request_effect(&holder, fx.effect("comment", "work"));
            assert_eq!(requested, Ok(operation));
            fx.rig.ports.destination().lose_next_response();
            let sent = fx.kernel().dispatch(&holder, operation);
            assert_eq!(sent, Ok(OperationState::Unknown));
            let sends = fx.rig.ports.destination().sends(&tracker());
            assert_eq!(sends, vec![operation], "the destination took the send");
            let own = fx.holding(IndexEntry::OperationTask(finisher.task));
            assert_eq!(own, vec![], "the finisher's own page is empty");
            let step = || finish(vec![], vec![fx.effect("comment", "named again")]);
            let commit = || fx.kernel().commit_step(&finisher, step());
            fx.refused(UNEVIDENCED, commit);
            let reconciled = fx.kernel().reconcile(operation);
            assert_eq!(reconciled, Ok(OperationState::Confirmed));
            let confirmed = fx.rig.row(&Key::Operation(operation));
            let (kernel, hooked) = fx.hooked();
            for _ in 0..2 {
                hooked.after_get(Key::Operation(operation), || {});
            }
            assert_eq!(kernel.commit_step(&finisher, step()), Ok(()));
            assert_eq!(
                hooked.ran().after_get,
                1,
                "one point read of the named operation"
            );
            assert_eq!(fx.rig.task(finisher.task).0.state, TaskState::Done);
            assert_eq!(fx.rig.row(&Key::Operation(operation)), confirmed);
            assert_eq!(fx.rig.operation(operation).task, holder.task);
        }

        fn results_unread(n: u64) {
            let rows = [
                (Origin::Owner, "judges", 1, 2),
                (Origin::Owner, "cites", 0, 1),
                (Origin::Agent, "judges", 0, 1),
            ];
            for (origin, kind, reads, walks) in rows {
                let fx = Fx::new(n);
                let finding = fx.subject("finding");
                let lease = fx.task(Serves::Finding(finding));
                let verifier = fx.verifier();
                let copy = fx.bytes("the protected copy");
                let evidence = vec![EvidenceRef::Blob(ContentHash::of(&copy))];
                fx.link_of(finding, origin, kind, evidence, fx.home());
                let owned = fx.holding(IndexEntry::OwnerLinkTo(finding)).len();
                assert_eq!(
                    owned,
                    usize::from(origin == Origin::Owner),
                    "{origin:?} {kind}"
                );
                fx.result(finding, verifier, ClaimState::Verified, &[&copy]);
                let (kernel, probe, hooked) = fx.probed(false);
                let key = Key::Scope(fx.rig.scope);
                let version = fx.rig.row(&key).version();
                let scope = Guard::Check(key, Expect::Version(version));
                let commits = applied(&hooked);
                let committed = kernel.commit_step(&lease, finish(vec![], vec![]));
                assert_eq!(committed, Ok(()), "{origin:?} {kind}");
                let results = probe.reads_of(&IndexEntry::ResultOf(finding));
                assert_eq!(results, reads, "{origin:?} {kind}");
                let links = probe.reads_of(&IndexEntry::OwnerLinkTo(finding));
                assert_eq!(links, walks, "{origin:?} {kind}: reads of the links");
                let commits = commits.lock().unwrap();
                let checked = commits
                    .iter()
                    .any(|commit| commit.guards().contains(&scope));
                assert!(checked, "{origin:?} {kind}: the commit checks the scope");
            }
        }

        /// After the finish reads its links, one peer commit turns an owner `cites` link into a `judges` link
        /// and changes the original claim from `Disputed` to `Verified`; the finish fails `ProtectedCheck`.
        fn link_turns_judge(n: u64) {
            let fx = Fx::new(n);
            let finding = fx.subject("finding");
            let lease = fx.task(Serves::Finding(finding));
            let verifier = fx.verifier();
            let (copy, later) = (
                fx.bytes("the counted copy"),
                fx.bytes("a later judge's copy"),
            );
            fx.link(finding, Origin::Owner, &copy, fx.home());
            let mut cured = fx.result(finding, verifier, ClaimState::Disputed, &[&copy]);
            cured.state = ClaimState::Verified;
            let evidence = vec![EvidenceRef::Blob(ContentHash::of(&later))];
            fx.link_of(finding, Origin::Owner, "cites", evidence, fx.home());
            let owner = fx.holding(IndexEntry::OwnerLinkTo(finding));
            let Some(Record::Link(mut turned)) = owner.iter().map(|row| row.record().clone()).find(
                |record| matches!(record, Record::Link(link) if link.kind.as_str() == "cites"),
            ) else {
                panic!("the cites link stands under OwnerLinkTo")
            };
            turned.kind = LinkKind::new("judges").unwrap();
            let (kernel, hooked) = fx.hooked();
            let (handoff, store) = (Handoff::new(), fx.rig.worker_store());
            let handed = handoff.clone();
            let observer = fx.rig.worker_store();
            hooked.before_read(move || {
                let version = |key: &Key| store.get(key).unwrap().unwrap().version();
                let (link_key, claim_key) = (Key::Link(turned.id), Key::Claim(cured.id));
                let both = Transaction::new()
                    .put(Record::Link(turned), Expect::Version(version(&link_key)))
                    .put(Record::Claim(cured), Expect::Version(version(&claim_key)));
                assert_eq!(store.commit(both), Ok(()));
                handed.hand(&observer);
            });
            for _ in 0..3 {
                hooked.before_read(|| {});
            }
            let commit = || kernel.commit_step(&lease, finish(vec![], vec![]));
            fx.refused_after_hook(&hooked, &handoff, UNPROVEN, commit);
            assert!(hooked.ran().before_read >= 4, "the peer's commit ran");
            assert_eq!(fx.rig.task(lease.task).0.state, TaskState::Running);
        }

        /// After the finish reads its links and its results, and before its second walk of the links, a peer
        /// stores a further owner `judges` link with no result, which sorts after the counted link; the finish
        /// fails `ProtectedCheck`.
        fn link_arrives(n: u64) {
            let fx = Fx::new(n);
            let finding = fx.subject("finding");
            let lease = fx.task(Serves::Finding(finding));
            let verifier = fx.verifier();
            let copy = fx.bytes("the counted copy");
            fx.link(finding, Origin::Owner, &copy, fx.home());
            fx.result(finding, verifier, ClaimState::Verified, &[&copy]);
            let later = fx.bytes("a later judge's copy");
            let evidence = vec![EvidenceRef::Blob(ContentHash::of(&later))];
            let arriving = fx.new_link(finding, Origin::Owner, "judges", evidence, fx.home());
            let stored = fx.holding(IndexEntry::OwnerLinkTo(finding));
            let last = stored.last().map(|row| row.record().key());
            assert!(
                last < Some(Key::Link(arriving.id)),
                "the arriving link sorts last"
            );
            let (kernel, hooked) = fx.hooked();
            let (handoff, observer) = (Handoff::new(), fx.rig.worker_store());
            let put = peer_put(&fx.rig, Record::Link(arriving));
            let handed = handoff.clone();
            hooked.before_read(move || {
                put();
                handed.hand(&observer);
            });
            for _ in 0..4 {
                hooked.before_read(|| {});
            }
            let commit = || kernel.commit_step(&lease, finish(vec![], vec![]));
            fx.refused_after_hook(&hooked, &handoff, UNPROVEN, commit);
            assert!(hooked.ran().before_read >= 5, "the peer's commit ran");
            assert_eq!(fx.rig.task(lease.task).0.state, TaskState::Running);
        }

        /// The first `OwnerLinkTo` page holds `PageLimit::MAX` owner `cites` links and the second page holds
        /// one owner `judges` link. Before the finish reads the second page, one peer commit makes the first
        /// link a `judges` link that lacks a `Verified` result and makes the second-page link a `cites` link.
        /// Each committed state fails `ProtectedCheck`, and the finish fails it too.
        fn links_swap_across_page(n: u64) {
            let fx = Fx::new(n);
            let finding = fx.subject("finding");
            let lease = fx.task(Serves::Finding(finding));
            let blob = |label: String| vec![EvidenceRef::Blob(ContentHash::of(&fx.bytes(&label)))];
            for index in 0..PageLimit::MAX.get() {
                let evidence = blob(format!("a cited copy {index}"));
                fx.link_of(finding, Origin::Owner, "cites", evidence, fx.home());
            }
            fx.link(
                finding,
                Origin::Owner,
                &fx.bytes("an unjudged copy"),
                fx.home(),
            );
            let entry = IndexEntry::OwnerLinkTo(finding);
            let page = fx.holding(entry.clone());
            assert_eq!(page.len(), PageLimit::MAX.get(), "the first page is full");
            let cursor = page.last().map(|row| row.record().key());
            let past = fx
                .observer()
                .records_with(&entry, cursor.as_ref(), PageLimit::MAX);
            let past = past.unwrap();
            assert_eq!(past.len(), 1, "one link stands past the first page");
            let link_at = |row: &Versioned| match row.record() {
                Record::Link(link) => link.clone(),
                other => panic!("OwnerLinkTo holds links, found {other:?}"),
            };
            let (mut first, mut last) = (link_at(&page[0]), link_at(&past[0]));
            assert_eq!(
                last.kind.as_str(),
                "judges",
                "the judge sorts past the first page"
            );
            first.kind = LinkKind::new("judges").unwrap();
            last.kind = LinkKind::new("cites").unwrap();
            let (kernel, probe, hooked) = fx.probed(false);
            let (handoff, store) = (Handoff::new(), fx.rig.worker_store());
            let observer = fx.rig.worker_store();
            let swap = Arc::new(Mutex::new(Some((
                first,
                last,
                handoff.clone(),
                observer,
                store,
            ))));
            let fired = Arc::new(Mutex::new(false));
            for _ in 0..8 {
                let (swap, fired) = (swap.clone(), fired.clone());
                let (probe, entry) = (probe.clone(), entry.clone());
                hooked.before_read(move || {
                    // The probe logs a read before this hook runs, so 2 names the second page.
                    if probe.reads_of(&entry) != 2 {
                        return;
                    }
                    let taken = swap.lock().unwrap().take();
                    let Some((first, last, handed, observer, store)) = taken else {
                        return;
                    };
                    let version = |key: &Key| store.get(key).unwrap().unwrap().version();
                    let (a, b) = (Key::Link(first.id), Key::Link(last.id));
                    let both = Transaction::new()
                        .put(Record::Link(first), Expect::Version(version(&a)))
                        .put(Record::Link(last), Expect::Version(version(&b)));
                    assert_eq!(store.commit(both), Ok(()));
                    handed.hand(&observer);
                    *fired.lock().unwrap() = true;
                });
            }
            let commit = || kernel.commit_step(&lease, finish(vec![], vec![]));
            fx.refused_after_hook(&hooked, &handoff, UNPROVEN, commit);
            assert!(*fired.lock().unwrap(), "the peer's commit ran");
            assert_eq!(probe.reads_of(&IndexEntry::ResultOf(finding)), 1);
            assert_eq!(fx.rig.task(lease.task).0.state, TaskState::Running);
        }

        fn full_page_counts_nothing(n: u64) {
            let fx = Fx::new(n);
            let finding = fx.subject("finding");
            let lease = fx.task(Serves::Finding(finding));
            for index in 0..PageLimit::MAX.get() {
                let copy = fx.bytes(&format!("a cited copy {index}"));
                let evidence = vec![EvidenceRef::Blob(ContentHash::of(&copy))];
                fx.link_of(finding, Origin::Owner, "cites", evidence, fx.home());
            }
            let entry = IndexEntry::OwnerLinkTo(finding);
            let stored = fx.holding(entry.clone()).len();
            assert_eq!(stored, PageLimit::MAX.get(), "the links fill one page");
            let (kernel, probe, _hooked) = fx.probed(false);
            let committed = kernel.commit_step(&lease, finish(vec![], vec![]));
            assert_eq!(committed, Ok(()), "a full page of uncounted links");
            assert_eq!(probe.reads_of(&entry), 4, "two walks of two pages");
            assert_eq!(probe.reads_of(&IndexEntry::ResultOf(finding)), 0);
            assert_eq!(fx.rig.task(lease.task).0.state, TaskState::Done);
        }

        /// A peer moves a dispute across a page cursor of `ResultOf` in one commit; the finish fails
        /// `ProtectedCheck`.
        fn dispute_across_page(n: u64) {
            let fx = Fx::new(n);
            let finding = fx.subject("finding");
            let lease = fx.task(Serves::Finding(finding));
            let verifier = fx.verifier();
            let copy = fx.bytes("the counted copy");
            fx.link(finding, Origin::Owner, &copy, fx.home());
            let mut early = fx.result(finding, verifier, ClaimState::Claimed, &[&copy]);
            fx.result(finding, verifier, ClaimState::Verified, &[&copy]);
            let other = fx.bytes("a copy no link holds");
            for _ in 0..PageLimit::MAX.get() - 1 {
                fx.result(finding, verifier, ClaimState::Verified, &[&other]);
            }
            let mut late = fx.result(finding, verifier, ClaimState::Disputed, &[&copy]);
            let results = fx.holding(IndexEntry::ResultOf(finding));
            let page_end = results.last().map(|row| row.record().key());
            assert!(
                page_end < Some(Key::Claim(late.id)),
                "the dispute sorts past the first page"
            );
            early.state = ClaimState::Disputed;
            late.state = ClaimState::Claimed;
            let (kernel, hooked) = fx.hooked();
            let (handoff, store) = (Handoff::new(), fx.rig.worker_store());
            let (handed, observer) = (handoff.clone(), fx.rig.worker_store());
            hooked.before_read(move || {
                let version = |key: &Key| store.get(key).unwrap().unwrap().version();
                let (first, second) = (Key::Claim(early.id), Key::Claim(late.id));
                let both = Transaction::new()
                    .put(Record::Claim(early), Expect::Version(version(&first)))
                    .put(Record::Claim(late), Expect::Version(version(&second)));
                assert_eq!(store.commit(both), Ok(()));
                handed.hand(&observer);
            });
            for _ in 0..4 {
                hooked.before_read(|| {});
            }
            let commit = || kernel.commit_step(&lease, finish(vec![], vec![]));
            fx.refused_after_hook(&hooked, &handoff, UNPROVEN, commit);
            assert!(hooked.ran().before_read >= 5, "the peer's commit ran");
        }

        /// Two owner `judges` links stand on the finding, each with a `Verified` result on its own copy; where
        /// `both_pass` is false the first link's result is `Claimed`. Between the finish's walk of the links and
        /// its read of the results, one peer commit turns the first link into a `cites` link and its result
        /// `Disputed`, and where `both_pass` is false also the second link's result. With `both_pass` each
        /// committed state passes and the finish commits `Done`; otherwise each fails and the finish fails
        /// `ProtectedCheck`. Both finishes read the results twice.
        fn refusal_rechecks(n: u64, both_pass: bool) {
            let fx = Fx::new(n);
            let finding = fx.subject("finding");
            let lease = fx.task(Serves::Finding(finding));
            let verifier = fx.verifier();
            let (first, second) = (fx.bytes("the first copy"), fx.bytes("the second copy"));
            let evidence = vec![EvidenceRef::Blob(ContentHash::of(&first))];
            let mut turned = fx.new_link(finding, Origin::Owner, "judges", evidence, fx.home());
            fx.rig.put(Record::Link(turned.clone()));
            fx.link(finding, Origin::Owner, &second, fx.home());
            let state = if both_pass {
                ClaimState::Verified
            } else {
                ClaimState::Claimed
            };
            let mut early = fx.result(finding, verifier, state, &[&first]);
            let mut late = fx.result(finding, verifier, ClaimState::Verified, &[&second]);
            turned.kind = LinkKind::new("cites").unwrap();
            early.state = ClaimState::Disputed;
            late.state = ClaimState::Disputed;
            let mut moved = vec![Record::Link(turned), Record::Claim(early)];
            if !both_pass {
                moved.push(Record::Claim(late));
            }
            let (kernel, probe, hooked) = fx.probed(false);
            let (handoff, store) = (Handoff::new(), fx.rig.worker_store());
            let observer = fx.rig.worker_store();
            let peer = Arc::new(Mutex::new(Some((moved, handoff.clone(), observer, store))));
            let result_of = IndexEntry::ResultOf(finding);
            for _ in 0..16 {
                let (peer, probe, result_of) = (peer.clone(), probe.clone(), result_of.clone());
                hooked.before_read(move || {
                    // The probe logs a read before this hook runs, so 1 names the first read of the results.
                    if probe.reads_of(&result_of) != 1 {
                        return;
                    }
                    let Some((moved, handed, observer, store)) = peer.lock().unwrap().take() else {
                        return;
                    };
                    let mut transaction = Transaction::new();
                    for record in moved {
                        let version = store.get(&record.key()).unwrap().unwrap().version();
                        transaction = transaction.put(record, Expect::Version(version));
                    }
                    assert_eq!(store.commit(transaction), Ok(()));
                    handed.hand(&observer);
                });
            }
            let commit = || kernel.commit_step(&lease, finish(vec![], vec![]));
            if both_pass {
                assert_eq!(commit(), Ok(()), "each committed state passes");
                assert_eq!(fx.rig.task(lease.task).0.state, TaskState::Done);
            } else {
                fx.refused_after_hook(&hooked, &handoff, UNPROVEN, commit);
                assert_eq!(fx.rig.task(lease.task).0.state, TaskState::Running);
            }
            assert!(peer.lock().unwrap().is_none(), "the peer's commit ran");
            assert_eq!(probe.reads_of(&result_of), 2, "the finish planned again");
        }

        /// Swapping the two scope grants keeps the owner links unseen in both committed states. INT-10
        /// requires a verified result for each of them. The finish replans across the swap.
        fn scopes_swap(n: u64, links: usize, verified: bool) {
            let fx = Fx::new(n);
            let finding = fx.subject("finding");
            let [child, parent] =
                [(); 2].map(|()| ScopeId::mint(fx.rig.at(), fx.rig.draw()).unwrap());
            let verifier = fx.verifier();
            let mut lower = fx
                .rig
                .scope_record(child, Some(parent), &[fx.rig.scope, verifier]);
            let mut upper = fx.rig.scope_record(parent, None, &[fx.rig.scope]);
            fx.rig.put(Record::Scope(lower.clone()));
            fx.rig.put(Record::Scope(upper.clone()));
            let copy_of =
                |index| fx.bytes(&format!("copy {index} that one scope of the chain reads"));
            for index in 0..links {
                let copy = copy_of(index);
                fx.link(finding, Origin::Owner, &copy, CompartmentId::of(verifier));
                if verified {
                    fx.result(finding, verifier, ClaimState::Verified, &[&copy]);
                }
            }
            let id = TaskId::mint(fx.rig.at(), fx.rig.draw()).unwrap();
            let task = Task::new(id, Serves::Finding(finding), child, fx.home(), fx.rig.at());
            fx.rig.put(Record::Task(task));
            let lease = fx.kernel().claim(id).unwrap();
            std::mem::swap(&mut lower.authority, &mut upper.authority);
            let (kernel, hooked) = fx.hooked();
            let (store, witness) = (fx.rig.worker_store(), Arc::new(Mutex::new(None)));
            let (seen, reader) = (witness.clone(), hooked.clone());
            let [lower_key, upper_key] = [child, parent].map(Key::Scope);
            let keys = (lower_key.clone(), upper_key.clone());
            let handoff = (!verified).then(Handoff::new);
            let handed = handoff.clone();
            hooked.after_get(lower_key.clone(), move || {
                let mut transaction = Transaction::new();
                for record in [Record::Scope(lower), Record::Scope(upper)] {
                    let version = store.get(&record.key()).unwrap().unwrap().version();
                    transaction = transaction.put(record, Expect::Version(version));
                }
                assert_eq!(store.commit(transaction), Ok(()));
                *seen.lock().unwrap() = Some((reader.reads(&keys.0), reader.reads(&keys.1)));
                if let Some(handed) = handed {
                    handed.hand(&store);
                }
            });
            if let Some(handoff) = handoff {
                fx.refused_after_hook(
                    &hooked,
                    &handoff,
                    KernelError::Unproven(CheckStage::UnseenRun),
                    || kernel.commit_step(&lease, finish(vec![], vec![])),
                );
                assert!(
                    hooked.reads(&upper_key) >= 2,
                    "the refused finish planned again"
                );
                for index in 0..links {
                    fx.result(finding, verifier, ClaimState::Verified, &[&copy_of(index)]);
                }
            }
            let committed = kernel.commit_step(&lease, finish(vec![], vec![]));
            assert_eq!(
                committed,
                Ok(()),
                "{links} links: each committed state passes"
            );
            assert_eq!(fx.rig.task(lease.task).0.state, TaskState::Done);
            assert_eq!(hooked.ran().after_get, 1, "the peer's commit ran");
            let witness = *witness.lock().unwrap();
            assert_eq!(
                witness,
                Some((1, 0)),
                "the peer committed between the reads of the child and the parent"
            );
            assert!(hooked.reads(&upper_key) >= 2, "the finish planned again");
        }

        /// A cancel lands after the finish reads its task, and the finish returns `LeaseLost`: where its
        /// commit's fence refuses it over 40 verified links, and where its one link has no result
        /// and the verdict is `Unproven(ProtectedCheck)`. The finish's first read of the task returns the row
        /// stored before the cancel.
        fn finish_lost(n: u64) {
            for (links, verified) in [(40, true), (1, false)] {
                let fx = Fx::new(n);
                let finding = fx.subject("finding");
                let lease = fx.task(Serves::Finding(finding));
                let verifier = fx.verifier();
                for index in 0..links {
                    let copy = fx.bytes(&format!("the protected copy of check {index}"));
                    fx.link(finding, Origin::Owner, &copy, fx.home());
                    if verified {
                        fx.result(finding, verifier, ClaimState::Verified, &[&copy]);
                    }
                }
                let (kernel, probe, hooked) = fx.probed(false);
                let (peer, _) = fx.worker();
                let (handoff, observer) = (Handoff::new(), fx.rig.worker_store());
                let (handed, task) = (handoff.clone(), lease.task);
                let leased = fx.rig.row(&Key::Task(task)).version();
                hooked.after_get(Key::Task(task), move || {
                    assert_eq!(peer.cancel_task(task), Ok(()));
                    handed.hand(&observer);
                });
                let records = hooked.records();
                let commit = || kernel.commit_step(&lease, finish(vec![], vec![]));
                let lost = KernelError::LeaseLost;
                let destination = &fx.rig.destination;
                assert_refused_after_hook(
                    fx.observer(),
                    records,
                    destination,
                    &handoff,
                    lost,
                    commit,
                );
                assert_eq!(hooked.ran().after_get, 1, "{links} links: the cancel ran");
                let first = probe.first_get(&Key::Task(task));
                assert_eq!(first, Some(leased), "the cancel landed after the task read");
            }
        }

        /// A claim applies to a link when its first evidence entry matches the link's blob. A copy cited second,
        /// behind another blob or behind an event reference, leaves link attribution unchanged for both
        /// `Verified` and `Disputed` claims.
        fn evidence_roles(n: u64) {
            let fx = Fx::new(n);
            let finding = fx.subject("finding");
            let lease = fx.task(Serves::Finding(finding));
            let verifier = fx.verifier();
            let (a, b) = (fx.bytes("judge A's copy"), fx.bytes("judge B's copy"));
            let (payload, other) = (fx.bytes("the payload"), fx.bytes("a copy no link holds"));
            fx.link(finding, Origin::Owner, &a, fx.home());
            fx.link(finding, Origin::Owner, &b, fx.home());
            let commit = || fx.kernel().commit_step(&lease, finish(vec![], vec![]));
            fx.result(finding, verifier, ClaimState::Verified, &[&b, &a]);
            fx.refused(UNPROVEN, commit);
            fx.result(finding, verifier, ClaimState::Verified, &[&payload, &a]);
            fx.refused(UNPROVEN, commit);
            fx.result(finding, verifier, ClaimState::Disputed, &[&other, &a]);
            let cited = EvidenceRef::Event(fx.event("cited", Some(lease.task), None));
            let behind_an_event = |state: ClaimState| {
                let mut claim = fx.result(finding, verifier, state, &[&a]);
                claim.evidence.insert(0, cited);
                fx.rig.put(Record::Claim(claim));
            };
            behind_an_event(ClaimState::Verified);
            fx.refused(UNPROVEN, commit);
            behind_an_event(ClaimState::Disputed);
            fx.result(finding, verifier, ClaimState::Verified, &[&a, &payload]);
            assert_eq!(commit(), Ok(()));
            assert_eq!(fx.rig.task(lease.task).0.state, TaskState::Done);
        }

        /// A finish checks its waits, then `Evidence`, `ProtectedCheck` and `UnseenRun` in order. It names the
        /// first failing stage and commits nothing on refusal. Its commit guards the scopes and the counted
        /// rows that fit; the finish reads the remaining counted rows by key.
        #[test]
        fn finish_names_first_failing_stage() {
            let (n, mut stream) = seeded(STAGES);
            stages_in_order(n);
            let mut states = [
                OperationState::Intended,
                OperationState::Dispatched,
                OperationState::Unknown,
                OperationState::Failed,
            ];
            stream.shuffle(&mut states);
            for state in states {
                unconfirmed_refuses(n, state);
            }
            one_left_unconfirmed(n);
            other_ends_unjudged(n);
            intent_refuses(n);
            own_waits(n);
            what_counts(&mut stream, n);
            evidence_roles(n);
            for blobs in [0, 2] {
                blob_count(n, blobs);
            }
            unresolved_chain(n);
            shared_operation(n);
            results_unread(n);
            link_turns_judge(n);
            link_arrives(n);
            links_swap_across_page(n);
            full_page_counts_nothing(n);
            link_leaves_behind_a_full_page(n);
            dispute_across_page(n);
            for both_pass in [true, false] {
                refusal_rechecks(n, both_pass);
            }
            for (links, verified) in [(1, false), (31, true)] {
                scopes_swap(n, links, verified);
            }
            moved_result(n);
            rewritten_result(n);
            // A chain of one scope spends 3 of the bound of 64 and each link 2, so 31 links pass it.
            let links = stream.between(31, 40) as usize;
            too_large(n, links, 0, false, false);
            too_large(n, links, stream.between(1, 3) as usize, false, false);
            too_large(n, links, 0, true, false);
            too_large(n, 32, 0, false, true);
            too_large(n, 30, 0, false, false);
            too_large(n, 1, 61, false, false);
            too_large(n, PageLimit::MAX.get() + 6, 0, false, false);
            fixed_part_over(n);
            completed_wait_at_the_bound(n);
            for chained in [false, true] {
                for link in [true, false] {
                    moved_past_room(n, chained, link);
                }
            }
            moved_rows_and_a_conflict(n);
            point_read_fails(n);
            truly_over(n);
            over_a_killed_handle(n);
            disputed_over_bound(n);
            scope_moved_over_bound(n);
            lost_behind_the_size_check(n);
            at_the_bound(n);
            finish_lost(n);
        }

        fn seeded(label: &str) -> (u64, Stream) {
            let mut stream = Stream::new(tod_seed(), label);
            (stream.between(0, u64::from(u32::MAX)), stream)
        }

        fn bound_events(fx: &Fx, task: TaskId, count: usize) -> Vec<EventId> {
            let key = |index| format!("handled-{index}");
            (0..count)
                .map(|index| fx.event(&key(index), Some(task), None))
                .collect()
        }

        fn effects(fx: &Fx, count: usize) -> Vec<EffectRequest> {
            let effect = |index| fx.effect(&format!("effect-{index}"), &format!("work {index}"));
            (0..count).map(effect).collect()
        }

        fn applied(hooked: &Hooked) -> Arc<Mutex<Vec<Transaction>>> {
            let commits = Arc::new(Mutex::new(vec![]));
            let seen = commits.clone();
            hooked
                .record_commits(move |transaction| seen.lock().unwrap().push(transaction.clone()));
            commits
        }

        /// For a goal-serving finish over 63 handled events, a peer's `request_effect` under the same lease
        /// lands after the walk of the task's operations and moves the task row, so the finish plans again,
        /// meets the peer's intent and fails `Evidence`.
        #[test]
        fn a_finish_over_the_bound_beside_a_moved_task_row_plans_again() {
            let (n, _) = seeded(MOVED_TASK);
            let fx = Fx::new(n);
            let lease = fx.task(Serves::Goal);
            let handled = bound_events(&fx, lease.task, 63);
            let (kernel, hooked) = fx.hooked();
            let (peer, _) = fx.worker();
            let (handoff, observer) = (Handoff::new(), fx.rig.worker_store());
            let (handed, held) = (handoff.clone(), lease.clone());
            let effect = fx.effect("comment", "the peer's work");
            let intent = fx.operation_id(lease.task, Serves::Goal, "comment");
            hooked.after_read(move || {
                assert_eq!(peer.request_effect(&held, effect), Ok(intent));
                handed.hand(&observer);
            });
            // `Hooked` pops its last queued hook first, so this one runs at the read of the open waits.
            hooked.after_read(|| {});
            let version = fx.rig.task(lease.task).1;
            let commit = || kernel.commit_step(&lease, finish(handled.clone(), vec![]));
            fx.refused_after_hook(&hooked, &handoff, UNEVIDENCED, commit);
            assert_eq!(
                hooked.ran().after_read,
                2,
                "the peer's intent ran after the walk"
            );
            let (task, moved) = fx.rig.task(lease.task);
            assert_eq!((task.state, moved), (TaskState::Running, version + 1));
            assert_eq!(
                task.fencing_token, lease.token,
                "the task row moved under the same token"
            );
            let reads = hooked.reads(&Key::Event(handled[0]));
            assert_eq!(reads, 3, "two plans and the size check read the event");
        }

        /// After the park reads one of the 63 new wait keys, a peer stores that wait directly or registers it
        /// for another task, so the park plans again and parks with the other 62 waits in its one commit.
        #[test]
        fn a_park_over_the_bound_beside_a_registered_wait_plans_again() {
            let (n, mut stream) = seeded(REGISTERED);
            let index = stream.index(63);
            for registered in [false, true] {
                let fx = Fx::new(n);
                let (lease, other) = (fx.task(Serves::Goal), fx.task(Serves::Goal));
                let correlations: Vec<_> = (0..63).map(|_| fx.rig.correlation()).collect();
                let taken = correlations[index];
                let (kernel, hooked) = fx.hooked();
                let commits = applied(&hooked);
                let (peer, _) = fx.worker();
                let deadline = Timestamp::from_millis(DEADLINE);
                let (cancel, at) = (CancelRule::WithTask, fx.rig.at());
                let trigger = Trigger::CompletionEvent;
                let own = Wait::new(
                    taken,
                    lease.task,
                    trigger,
                    deadline,
                    cancel,
                    fx.rig.scope,
                    fx.home(),
                    at,
                );
                let (put, owner) = (peer_put(&fx.rig, Record::Wait(own)), other.clone());
                hooked.after_get(Key::Wait(taken), move || {
                    if registered {
                        let stored = peer.register_wait(&owner, wait_on(taken, DEADLINE));
                        assert_eq!(stored, Ok(WaitState::Open));
                    } else {
                        put();
                    }
                });
                let waits = correlations
                    .iter()
                    .map(|&id| wait_on(id, DEADLINE))
                    .collect();
                let park = Step::new(vec![], waits, vec![], StepEnd::Park);
                let rule = format!("registered: {registered}");
                assert_eq!(kernel.commit_step(&lease, park), Ok(()), "{rule}");
                assert_eq!(hooked.ran().after_get, 1, "{rule}: the peer's commit ran");
                assert_eq!(
                    fx.rig.task(lease.task).0.state,
                    TaskState::Waiting,
                    "{rule}"
                );
                let stored_for = if registered { other.task } else { lease.task };
                assert_eq!(fx.rig.wait(taken).task, stored_for, "{rule}");
                let commits = commits.lock().unwrap();
                let [commit] = &commits[..] else {
                    panic!("{rule}: the park applied {} commits", commits.len())
                };
                let wait = |put: &Put| match put.record() {
                    Record::Wait(wait) => Some(wait.correlation_id),
                    _ => None,
                };
                let mut planned = correlations.clone();
                planned.remove(index);
                let put: Vec<_> = commit.puts().iter().filter_map(wait).collect();
                assert_eq!(put, planned, "{rule}: one commit stores the other 62 waits");
            }
        }

        /// The task's last open wait admits a park of 62 effects, then times out after the park reads the
        /// task's open waits, so the park plans again and fails with `IllegalTransition`. Another wait of the
        /// task settled first.
        ///
        /// If another wait remains open after `witness` times out, the second plan reaches the size check.
        #[test]
        fn a_park_over_the_bound_whose_witness_settled_plans_again() {
            let (n, _) = seeded(WITNESS);
            for spare in [false, true] {
                witness_settles(n, spare);
            }
        }

        fn witness_settles(n: u64, spare: bool) {
            let fx = Fx::new(n);
            let lease = fx.task(Serves::Goal);
            let settled = fx.rig.correlation();
            let mut open = [fx.rig.correlation(), fx.rig.correlation()];
            open.sort();
            let [witness, other] = open;
            let held = if spare { 3 } else { 2 };
            for correlation in [settled, witness, other].into_iter().take(held) {
                let registered = fx
                    .kernel()
                    .register_wait(&lease, wait_on(correlation, DEADLINE));
                assert_eq!(registered, Ok(WaitState::Open));
            }
            fx.time_out(settled);
            let version = fx.rig.task(lease.task).1;
            let (kernel, hooked, blobs) = fx.logged();
            let (peer, _) = fx.worker();
            let (handoff, observer) = (Handoff::new(), fx.rig.worker_store());
            let handed = handoff.clone();
            hooked.after_read(move || {
                let timed_out = peer.settle_wait(witness, Settlement::Timeout);
                assert_eq!(timed_out, Ok(SettleOutcome::Settled));
                handed.hand(&observer);
            });
            let park = Step::new(vec![], vec![], effects(&fx, 62), StepEnd::Park);
            let commit = || kernel.commit_step(&lease, park.clone());
            let (refused, task_reads, operation_reads) = if spare {
                (KernelError::TooLarge, 4, 3)
            } else {
                (KernelError::IllegalTransition, 3, 1)
            };
            let rule = format!("spare: {spare}");
            fx.refused_after_hook(&hooked, &handoff, refused, commit);
            assert_eq!(hooked.ran().after_read, 1, "{rule}: the peer's timeout ran");
            assert_eq!(fx.rig.wait(witness).state, WaitState::TimedOut, "{rule}");
            let (task, unmoved) = fx.rig.task(lease.task);
            assert_eq!(
                (task.state, unmoved),
                (TaskState::Running, version),
                "{rule}"
            );
            let reads = hooked.reads(&Key::Wait(witness));
            assert_eq!(reads, 1, "{rule}: the size check read the witness by key");
            let first = Key::Operation(fx.operation_id(lease.task, Serves::Goal, "effect-0"));
            assert_eq!(
                hooked.reads(&first),
                operation_reads,
                "{rule}: the size check stops at the moved witness, and a second plan that parks reads the \
                 operation and checks it"
            );
            assert_eq!(
                hooked.wait_limits(),
                vec![1, 1],
                "{rule}: the first plan and the second each read the task's open waits"
            );
            assert_eq!(
                hooked.reads(&Key::Task(lease.task)),
                task_reads,
                "{rule}: each plan read the task row under the lease, and the answer's last check read it \
                 again: the refusal's version check, or the size check and the lease's second acceptance"
            );
            if spare {
                assert_eq!(fx.rig.wait(other).state, WaitState::Open, "{rule}");
                let reads = hooked.reads(&Key::Wait(other));
                assert_eq!(
                    reads, 1,
                    "{rule}: the second plan's size check read its witness by key"
                );
            }
            let attempts = hooked.commit_attempts();
            assert_eq!(attempts, vec![], "{rule}: no plan reaches a commit");
            assert_eq!(blobs.stored(), vec![], "{rule}: no plan puts a payload");
        }

        /// A peer dispatches the first of 63 effects after a continuing step reads its stored `Intended`
        /// operation, so the step plans again and puts the other 62 operations in its one commit.
        #[test]
        fn a_step_over_the_bound_beside_a_dispatched_operation_plans_again() {
            let (n, _) = seeded(DISPATCHED);
            let fx = Fx::new(n);
            let lease = fx.task(Serves::Goal);
            let named = effects(&fx, 63);
            let first = fx.operation_id(lease.task, Serves::Goal, "effect-0");
            assert_eq!(
                fx.kernel().request_effect(&lease, named[0].clone()),
                Ok(first)
            );
            let (kernel, hooked, blobs) = fx.logged();
            let commits = applied(&hooked);
            let (peer, _) = fx.worker();
            let held = lease.clone();
            hooked.after_get(Key::Operation(first), move || {
                assert_eq!(peer.dispatch(&held, first), Ok(OperationState::Confirmed));
            });
            let step = proceed(vec![], named.clone());
            assert_eq!(kernel.commit_step(&lease, step), Ok(()));
            assert_eq!(hooked.ran().after_get, 1, "the peer's dispatch ran");
            let mut puts = blobs.stored();
            puts.sort();
            let mut fitting: Vec<_> = named[1..]
                .iter()
                .map(|request| (fx.home(), request.payload.clone()))
                .collect();
            fitting.sort();
            assert_eq!(puts.len(), 62, "the plan that fits puts 62 payloads");
            assert_eq!(puts, fitting, "the plan over the bound puts none");
            assert_eq!(fx.rig.operation(first).state, OperationState::Confirmed);
            let commits = commits.lock().unwrap();
            let [commit] = &commits[..] else {
                panic!("the step applied {} commits", commits.len())
            };
            let operation = |put: &Put| match put.record() {
                Record::Operation(operation) => Some(operation.id),
                _ => None,
            };
            let put: Vec<_> = commit.puts().iter().filter_map(operation).collect();
            assert_eq!(put.len(), 62, "one commit puts the other 62 operations");
            assert!(
                !put.contains(&first),
                "the dispatched operation keeps its row"
            );
        }

        /// A store put rebinds one of 62 handled events to another task after a continuing step reads it, so
        /// the step plans again and fails with `WrongTask`.
        ///
        /// If a second put binds the event to the step's task again before the second plan reads it, the second
        /// plan reaches the size check.
        #[test]
        fn a_step_over_the_bound_with_a_rebound_event_plans_again() {
            let (n, mut stream) = seeded(REBOUND);
            let index = stream.index(62);
            for returned in [false, true] {
                rebound_event(n, index, returned);
            }
        }

        fn rebound_event(n: u64, index: usize, returned: bool) {
            let fx = Fx::new(n);
            let (lease, other) = (fx.task(Serves::Goal), fx.task(Serves::Goal));
            let handled = bound_events(&fx, lease.task, 62);
            let rebound = handled[index];
            let own = fx.rig.event(rebound);
            let mut moved = own.clone();
            moved.task = Some(other.task);
            let (kernel, hooked, blobs) = fx.logged();
            let (handoff, observer) = (Handoff::new(), fx.rig.worker_store());
            let (put, handed) = (peer_put(&fx.rig, Record::Event(moved)), handoff.clone());
            let key = Key::Event(rebound);
            hooked.after_get(key.clone(), move || {
                put();
                handed.hand(&observer);
            });
            if returned {
                let (put, handed) = (peer_put(&fx.rig, Record::Event(own)), handoff.clone());
                let observer = fx.rig.worker_store();
                // The first plan and its size check consume one `before_get` hook each. The third hook restores
                // the event's binding before the second plan reads it.
                hooked.before_get(key.clone(), || {});
                hooked.before_get(key.clone(), || {});
                hooked.before_get(key.clone(), move || {
                    put();
                    handed.hand(&observer);
                });
            }
            let step = proceed(handled, effects(&fx, 1));
            let commit = || kernel.commit_step(&lease, step.clone());
            let (refused, bound, reads) = if returned {
                (KernelError::TooLarge, lease.task, 4)
            } else {
                (KernelError::WrongTask, other.task, 3)
            };
            let rule = format!("returned: {returned}");
            fx.refused_after_hook(&hooked, &handoff, refused, commit);
            let ran = hooked.ran();
            let puts = (1, 3 * usize::from(returned));
            assert_eq!(
                (ran.after_get, ran.before_get),
                puts,
                "{rule}: each planted put ran"
            );
            assert_eq!(fx.rig.event(rebound).task, Some(bound), "{rule}");
            assert_eq!(
                hooked.reads(&key),
                reads,
                "{rule}: the plan, the size check and the second plan read the rebound event, and the \
                 size check of a second plan over the bound read it again"
            );
            assert_eq!(
                hooked.reads(&Key::Task(lease.task)),
                reads,
                "{rule}: each plan read the task row under the lease, and the answer's last check read it \
                 again: the refusal's version check, or the size check and the lease's second acceptance"
            );
            let attempts = hooked.commit_attempts();
            assert_eq!(attempts, vec![], "{rule}: no plan reaches a commit");
            assert_eq!(blobs.stored(), vec![], "{rule}: no plan puts a payload");
        }

        /// The `Park` step lists 63 events to handle, including a pending completion for an open wait its task
        /// holds, and names one new wait. Right after the plan's lookup finds no completion of the new wait, a
        /// peer takes one in and then times the held wait out. The plan reads the held wait as settled. The
        /// size-check lookup finds the new wait's completion, and the call answers `IllegalTransition`, as the
        /// park does ahead of the peer's commits, between them and behind them.
        #[test]
        fn a_park_over_the_bound_beside_a_late_completion_plans_again() {
            let (n, _) = seeded(LATE);
            for registered in [false, true] {
                arrives_past_lookup(n, registered);
            }
        }

        fn arrives_past_lookup(n: u64, registered: bool) {
            let fx = Fx::new(n);
            let (lease, other) = (fx.task(Serves::Goal), fx.task(Serves::Goal));
            let (held, new) = (fx.rig.correlation(), fx.rig.correlation());
            let stored = fx.kernel().register_wait(&lease, wait_on(held, DEADLINE));
            assert_eq!(stored, Ok(WaitState::Open));
            let mut handled = bound_events(&fx, lease.task, 62);
            handled.push(fx.event("of-the-held-wait", Some(lease.task), Some(held)));
            let waits = vec![wait_on(new, DEADLINE)];
            let park = Step::new(handled, waits, vec![], StepEnd::Park);
            let refused = KernelError::IllegalTransition;
            let ahead = || fx.kernel().commit_step(&lease, park.clone());
            fx.refused(refused.clone(), ahead);
            let late = arrival(&format!("late-{n}")).with_correlation_id(new);
            fx.rig.ports.intake().push(&fx.rig.source, late);
            fx.observer().set(Timestamp::from_millis(DEADLINE));
            let (kernel, probe, hooked) = fx.probed(false);
            let (peer, _) = fx.worker();
            let (handoff, observer) = (Handoff::new(), fx.rig.worker_store());
            let (handed, source) = (handoff.clone(), fx.rig.source.clone());
            let (leased, between) = (lease.clone(), park.clone());
            hooked.after_read(move || {
                let taken = peer.intake(&source, 8).map(|outcome| outcome.stored.len());
                assert_eq!(taken, Ok(1), "the peer takes the completion in");
                let answer = peer.commit_step(&leased, between);
                let refused = Err(KernelError::IllegalTransition);
                assert_eq!(answer, refused, "between the peer's commits");
                let timed_out = peer.settle_wait(held, Settlement::Timeout);
                assert_eq!(timed_out, Ok(SettleOutcome::Settled));
                handed.hand(&observer);
            });
            if registered {
                let (taker, _) = fx.worker();
                let (handed, observer) = (handoff.clone(), fx.rig.worker_store());
                let key = Key::Task(lease.task);
                hooked.after_get(key.clone(), || {});
                hooked.after_get(key, move || {
                    let taken = taker.register_wait(&other, wait_on(new, DEADLINE));
                    let rule = "at the call's second read of its task row, a peer's registration for \
                                another task takes the completion";
                    assert_eq!(taken, Ok(WaitState::Completed), "{rule}");
                    handed.hand(&observer);
                });
            }
            let rule = format!("registered: {registered}");
            let call = || kernel.commit_step(&lease, park.clone());
            fx.refused_after_hook(&hooked, &handoff, refused.clone(), call);
            let ran = hooked.ran();
            let hooks = (1, 2 * usize::from(registered));
            assert_eq!(
                (ran.after_read, ran.after_get),
                hooks,
                "{rule}: each peer commit ran"
            );
            let lookups = if registered { 2 } else { 3 };
            assert_eq!(
                probe.log().correlation_reads,
                lookups,
                "{rule}: the first plan's lookup, the size check's lookup ahead of its reads by key, and \
                 the second plan's lookup of a wait that is still new"
            );
            let attempts = hooked.commit_attempts();
            assert_eq!(attempts, vec![], "{rule}: no plan reaches a commit");
            let behind = || fx.kernel().commit_step(&lease, park.clone());
            fx.refused(refused, behind);
        }

        #[test]
        fn a_step_over_the_bound_beside_completions_of_one_commit_plans_again() {
            let (n, _) = seeded(TOGETHER);
            let fx = Fx::new(n);
            let lease = fx.task(Serves::Goal);
            let (first, second) = (fx.rig.correlation(), fx.rig.correlation());
            let listed = fx.event("listed", None, Some(first));
            let planted = |label: &str, correlation, draw| {
                let mut event = fx.rig.event(listed);
                event.id = EventId::mint(Timestamp::from_millis(0), draw).unwrap();
                let key = DeliveryKey::new(&format!("{label}-{n}")).unwrap();
                event.delivery_id = DeliveryId::new(fx.rig.source.clone(), key);
                event.correlation_id = Some(correlation);
                event
            };
            let (earlier, other) = (planted("earlier", first, 1), planted("other", second, 2));
            assert!(earlier.id < listed, "the planted completion sorts first");
            let both = Transaction::new()
                .put(Record::Event(earlier), Expect::Absent)
                .put(Record::Event(other), Expect::Absent);
            let mut handled = bound_events(&fx, lease.task, 59);
            handled.push(listed);
            let waits = vec![wait_on(first, DEADLINE), wait_on(second, DEADLINE)];
            let step = Step::new(handled, waits, vec![], StepEnd::Continue);
            let (kernel, probe, hooked) = fx.probed(false);
            let (handoff, observer) = (Handoff::new(), fx.rig.worker_store());
            let (store, handed) = (fx.rig.worker_store(), handoff.clone());
            hooked.before_get(Key::Wait(second), move || {
                assert_eq!(store.commit(both), Ok(()));
                handed.hand(&observer);
            });
            let call = || kernel.commit_step(&lease, step.clone());
            fx.refused_after_hook(&hooked, &handoff, KernelError::WrongTask, call);
            assert_eq!(
                hooked.ran().before_get,
                1,
                "one peer commit stored both completions between the plan's two lookups"
            );
            assert_eq!(
                probe.log().correlation_reads,
                5,
                "two lookups in each plan and one under the size check, which stops at the first wait"
            );
            let attempts = hooked.commit_attempts();
            assert_eq!(attempts, vec![], "the call ends before any commit attempt");
            let left = fx.rig.event(listed);
            let unbound = (EventStatus::Pending, None);
            assert_eq!((left.status, left.task), unbound, "the listed completion");
            let behind = || fx.kernel().commit_step(&lease, step.clone());
            fx.refused(KernelError::WrongTask, behind);
        }

        #[test]
        fn a_park_over_the_bound_repeats_the_lookup_of_each_new_wait() {
            let (n, mut stream) = seeded(EACH_WAIT);
            for late in [stream.index(61) + 1, 62] {
                late_completion_of(n, late);
            }
        }

        fn late_completion_of(n: u64, late: usize) {
            let fx = Fx::new(n);
            let lease = fx.task(Serves::Goal);
            let correlations: Vec<_> = (0..63).map(|_| fx.rig.correlation()).collect();
            let completion = arrival(&format!("late-{n}")).with_correlation_id(correlations[late]);
            fx.rig.ports.intake().push(&fx.rig.source, completion);
            let (kernel, probe, hooked) = fx.probed(false);
            let (peer, _) = fx.worker();
            let (handoff, observer) = (Handoff::new(), fx.rig.worker_store());
            let (handed, source) = (handoff.clone(), fx.rig.source.clone());
            let arrive = move || {
                let taken = peer.intake(&source, 8).map(|outcome| outcome.stored.len());
                assert_eq!(taken, Ok(1), "the peer takes the completion in");
                handed.hand(&observer);
            };
            let hooks = match correlations.get(late + 1) {
                Some(&next) => {
                    hooked.after_get(Key::Wait(next), arrive);
                    (1, 0)
                }
                None => {
                    // Queued at the read of the last wait's key, `arrive` runs behind that wait's lookup.
                    let store = hooked.clone();
                    hooked.after_get(Key::Wait(correlations[late]), move || {
                        store.after_read(arrive)
                    });
                    (1, 1)
                }
            };
            let waits = correlations.iter().map(|&id| wait_on(id, DEADLINE));
            let park = Step::new(vec![], waits.collect(), vec![], StepEnd::Park);
            let call = || kernel.commit_step(&lease, park.clone());
            fx.refused_after_hook(&hooked, &handoff, KernelError::IllegalTransition, call);
            let ran = hooked.ran();
            assert_eq!(
                (ran.after_get, ran.after_read),
                hooks,
                "the completion of wait {late} arrived at the plan's read of the next wait's key, or for \
                 the last wait behind the plan's lookup of it"
            );
            assert_eq!(
                probe.log().correlation_reads,
                63 + (late + 1) + 63,
                "63 lookups in each plan, and under the size check one for each wait through wait {late}"
            );
            let attempts = hooked.commit_attempts();
            assert_eq!(attempts, vec![], "wait {late}: no plan reaches a commit");
        }

        #[test]
        fn a_step_over_the_bound_finds_a_completion_past_a_page_again() {
            let (n, _) = seeded(PAST_PAGE);
            let fx = Fx::new(n);
            let (lease, other) = (fx.task(Serves::Goal), fx.task(Serves::Goal));
            let correlation = fx.rig.correlation();
            let page = PageLimit::MAX.get();
            let ahead: Vec<_> = (0..page)
                .map(|index| {
                    fx.event(
                        &format!("bound-{index}"),
                        Some(other.task),
                        Some(correlation),
                    )
                })
                .collect();
            let mut completion = fx.rig.event(ahead[0]);
            let later = Timestamp::from_millis(START + 1_000);
            completion.id = EventId::mint(later, fx.rig.draw()).unwrap();
            let key = DeliveryKey::new(&format!("past-the-page-{n}")).unwrap();
            completion.delivery_id = DeliveryId::new(fx.rig.source.clone(), key);
            completion.task = None;
            let listed = completion.id;
            assert!(
                ahead.iter().all(|&id| id < listed),
                "a full page sorts first"
            );
            fx.rig.put(Record::Event(completion));
            let mut handled = bound_events(&fx, lease.task, 61);
            handled.push(listed);
            let waits = vec![wait_on(correlation, DEADLINE)];
            let step = Step::new(handled, waits, vec![], StepEnd::Continue);
            let (kernel, probe, hooked) = fx.probed(false);
            let call = || kernel.commit_step(&lease, step.clone());
            fx.refused_through(&hooked, KernelError::TooLarge, call);
            assert_eq!(
                probe.log().correlation_reads,
                8,
                "the plan's lookup and the size check's each walk two pages twice"
            );
            let attempts = hooked.commit_attempts();
            assert_eq!(attempts, vec![], "the call ends before any commit attempt");
        }

        #[test]
        fn a_step_over_the_bound_whose_lookup_differs_in_each_plan_is_contended() {
            let (n, _) = seeded(EACH_LOOKUP);
            let fx = Fx::new(n);
            let lease = fx.task(Serves::Goal);
            let correlation = fx.rig.correlation();
            let handled = bound_events(&fx, lease.task, 62);
            let (kernel, probe, hooked) = fx.probed(false);
            let handoff = Handoff::new();
            for plan in 0..8 {
                let mut earlier = fx.rig.event(handled[0]);
                earlier.id =
                    EventId::mint(Timestamp::from_millis(8 - plan), fx.rig.draw()).unwrap();
                let key = DeliveryKey::new(&format!("earlier-{plan}-{n}")).unwrap();
                earlier.delivery_id = DeliveryId::new(fx.rig.source.clone(), key);
                (earlier.task, earlier.correlation_id) = (None, Some(correlation));
                let put = peer_put(&fx.rig, Record::Event(earlier));
                let (handed, observer) = (handoff.clone(), fx.rig.worker_store());
                hooked.after_get(Key::Event(handled[0]), move || {
                    put();
                    handed.hand(&observer);
                });
            }
            let waits = vec![wait_on(correlation, DEADLINE)];
            let step = Step::new(handled, waits, vec![], StepEnd::Continue);
            let call = || kernel.commit_step(&lease, step.clone());
            fx.refused_after_hook(&hooked, &handoff, KernelError::Contended, call);
            assert_eq!(
                hooked.ran().after_get,
                8,
                "behind each plan's lookup a peer stored a completion under an earlier key"
            );
            assert_eq!(
                probe.log().correlation_reads,
                16,
                "each of the call's eight plans made its lookup and the size check's"
            );
            let attempts = hooked.commit_attempts();
            assert_eq!(attempts, vec![], "the call ends before any commit attempt");
        }

        /// A peer rewrites one handled event, its value unchanged, after each plan reads it. Each size check
        /// detects the moved row, and the eighth plan ends the call with `Contended` before any commit attempt.
        #[test]
        fn a_step_over_the_bound_whose_row_moves_in_each_plan_is_contended() {
            let (n, mut stream) = seeded(EACH_PLAN);
            let fx = Fx::new(n);
            let lease = fx.task(Serves::Goal);
            let handled = bound_events(&fx, lease.task, 62);
            let moved = handled[stream.index(62)];
            let (kernel, hooked, blobs) = fx.logged();
            let handoff = Handoff::new();
            for _ in 0..8 {
                let put = peer_put(&fx.rig, Record::Event(fx.rig.event(moved)));
                let (handed, observer) = (handoff.clone(), fx.rig.worker_store());
                hooked.after_get(Key::Event(moved), move || {
                    put();
                    handed.hand(&observer);
                });
                // The size check's read of the event takes this hook, so the next plan's read takes the next put.
                hooked.after_get(Key::Event(moved), || {});
            }
            let step = proceed(handled, effects(&fx, 1));
            let commit = || kernel.commit_step(&lease, step.clone());
            fx.refused_after_hook(&hooked, &handoff, KernelError::Contended, commit);
            assert_eq!(
                hooked.ran().after_get,
                16,
                "eight plans and eight size checks read the event"
            );
            let attempts = hooked.commit_attempts();
            assert_eq!(attempts, vec![], "the call ends before any commit attempt");
            assert_eq!(
                blobs.stored(),
                vec![],
                "none of the eight plans puts a payload"
            );
        }

        /// For both a park and a continuing step, the size check returns `TooLarge` before any commit attempt when
        /// the plan exceeds the bound and every named row is unchanged.
        #[test]
        fn a_step_over_the_bound_with_nothing_moved_answers_before_its_commit() {
            let (n, _) = seeded(UNMOVED);
            for park in [true, false] {
                let fx = Fx::new(n);
                let lease = fx.task(Serves::Goal);
                let step = if park {
                    let waits = (0..63).map(|_| wait_on(fx.rig.correlation(), DEADLINE));
                    Step::new(vec![], waits.collect(), vec![], StepEnd::Park)
                } else {
                    proceed(vec![], effects(&fx, 63))
                };
                let (kernel, probe, hooked) = fx.probed(false);
                let call = || kernel.commit_step(&lease, step.clone());
                fx.refused_through(&hooked, KernelError::TooLarge, call);
                let attempts = hooked.commit_attempts();
                assert_eq!(
                    attempts,
                    vec![],
                    "park: {park}: the call ends before any commit attempt"
                );
                assert_eq!(
                    hooked.reads(&Key::Task(lease.task)),
                    3,
                    "park: {park}: the plan, the size check and the lease's second acceptance"
                );
                let lookups = if park { 63 + 63 } else { 0 };
                assert_eq!(
                    probe.log().correlation_reads,
                    lookups,
                    "park: {park}: the plan and the size check each look up every new wait"
                );
            }
        }

        /// A peer registers one of a park's 63 new waits for another task after the plan reads its key, then
        /// rewrites the task row before each of the seven commits that follow. The moved row and the conflicts
        /// share the call's eight plans, so the park answers `Contended`.
        #[test]
        fn a_park_over_the_bound_spends_one_budget_on_a_moved_row_and_conflicts() {
            let (n, mut stream) = seeded(SHARED);
            let fx = Fx::new(n);
            let (lease, other) = (fx.task(Serves::Goal), fx.task(Serves::Goal));
            let correlations: Vec<_> = (0..63).map(|_| fx.rig.correlation()).collect();
            let taken = correlations[stream.index(63)];
            let (kernel, hooked) = fx.hooked();
            let (peer, _) = fx.worker();
            hooked.after_get(Key::Wait(taken), move || {
                let stored = peer.register_wait(&other, wait_on(taken, DEADLINE));
                assert_eq!(stored, Ok(WaitState::Open));
            });
            let handoff = Handoff::new();
            for _ in 0..7 {
                let put = peer_put(&fx.rig, Record::Task(fx.rig.task(lease.task).0));
                let (handed, observer) = (handoff.clone(), fx.rig.worker_store());
                hooked.before_commit(move || {
                    put();
                    handed.hand(&observer);
                });
            }
            let waits = correlations.iter().map(|&id| wait_on(id, DEADLINE));
            let park = Step::new(vec![], waits.collect(), vec![], StepEnd::Park);
            let call = || kernel.commit_step(&lease, park.clone());
            fx.refused_after_hook(&hooked, &handoff, KernelError::Contended, call);
            let ran = hooked.ran();
            assert_eq!(
                (ran.after_get, ran.before_commit),
                (1, 7),
                "each peer write ran"
            );
            let conflicts = vec![Err(CommitError::Conflict(Key::Task(lease.task))); 7];
            assert_eq!(
                hooked.commit_attempts(),
                conflicts,
                "seven plans reached a commit"
            );
        }

        /// If a size-check read fails, the park returns `Unavailable` before any commit attempt.
        #[test]
        fn a_park_over_the_bound_whose_size_check_read_fails_answers_unavailable() {
            let (n, _) = seeded(FAULT);
            let fx = Fx::new(n);
            let lease = fx.task(Serves::Goal);
            let correlations: Vec<_> = (0..63).map(|_| fx.rig.correlation()).collect();
            let (first, last) = (Key::Wait(correlations[0]), Key::Wait(correlations[62]));
            let (kernel, probe, hooked) = fx.probed(false);
            // The plan reads the last wait's key after the first's, so the fault meets the size check's read.
            let (armed, failing) = (probe.clone(), first.clone());
            hooked.after_get(last, move || armed.fail_get(failing));
            let waits = correlations.iter().map(|&id| wait_on(id, DEADLINE));
            let park = Step::new(vec![], waits.collect(), vec![], StepEnd::Park);
            let call = || kernel.commit_step(&lease, park.clone());
            fx.refused_through(&hooked, KernelError::Unavailable, call);
            assert_eq!(
                hooked.ran().after_get,
                1,
                "the plan read the last wait's key"
            );
            assert_eq!(probe.log().faults, 1, "the fault met a read");
            assert_eq!(
                probe.gets_of(&first),
                2,
                "the plan and the size check read the first wait's key"
            );
            let attempts = hooked.commit_attempts();
            assert_eq!(attempts, vec![], "the call ends before any commit attempt");
        }

        #[test]
        fn a_task_row_moved_behind_the_size_check_keeps_too_large() {
            let (n, _) = seeded(BEHIND);
            let fx = Fx::new(n);
            let lease = fx.task(Serves::Goal);
            let handled = bound_events(&fx, lease.task, 63);
            let (kernel, hooked) = fx.hooked();
            let (peer, _) = fx.worker();
            let (held, key) = (lease.clone(), Key::Task(lease.task));
            let effect = fx.effect("comment", "the peer's work");
            let intent = fx.operation_id(lease.task, Serves::Goal, "comment");
            hooked.after_get(key.clone(), || {});
            hooked.after_get(key.clone(), move || {
                assert_eq!(peer.request_effect(&held, effect), Ok(intent));
            });
            let version = fx.rig.task(lease.task).1;
            let answer = kernel.commit_step(&lease, finish(handled.clone(), vec![]));
            let ran = hooked.ran().after_get;
            assert_eq!(
                ran, 2,
                "the peer's intent ran behind the second read of the task row"
            );
            assert_eq!(
                answer,
                Err(KernelError::TooLarge),
                "the size rule narrows R10 to the size check's read of the task row: a change of the task row \
                 behind that read is ordered behind the answer"
            );
            assert_eq!(
                hooked.reads(&key),
                3,
                "the plan, the size check and the lease's second acceptance read the task row"
            );
            let (task, moved) = fx.rig.task(lease.task);
            assert_eq!(
                (task.fencing_token, moved),
                (lease.token, version + 1),
                "the task row moved under the same token"
            );
            let attempts = hooked.commit_attempts();
            assert_eq!(attempts, vec![], "the call ends before any commit attempt");
            let next = kernel.commit_step(&lease, finish(handled, vec![]));
            assert_eq!(
                next,
                Err(UNEVIDENCED),
                "the next call meets the peer's intent"
            );
        }

        #[test]
        fn a_finish_commits_beside_a_third_commit_that_read_a_moved_row() {
            let (n, _) = seeded(THIRD);
            let fx = Fx::new(n);
            let finding = fx.subject("finding");
            let lease = fx.task(Serves::Finding(finding));
            let (_, mut result) = past_room(&fx, finding);
            let (moved, task) = (Key::Claim(result.id), Key::Task(lease.task));
            let (counted, running) = (fx.rig.row(&moved).version(), fx.rig.row(&task).version());
            result.state = ClaimState::Disputed;
            let dispute = Transaction::new().put(Record::Claim(result), Expect::Version(counted));
            let observe = Transaction::new()
                .check(moved.clone(), Expect::Version(counted + 1))
                .check(task, Expect::Version(running));
            let (writer, third) = (fx.rig.worker_store(), fx.rig.worker_store());
            let (kernel, hooked) = fx.hooked();
            hooked.before_commit(move || {
                let disputed = writer.commit(dispute);
                assert_eq!(
                    disputed,
                    Ok(()),
                    "a writer disputes the last counted result"
                );
                let seen = third.commit(observe);
                let rule = "a third commit reads the disputed result beside the task as it ran";
                assert_eq!(seen, Ok(()), "{rule}");
            });
            let answer = kernel.commit_step(&lease, finish(vec![], vec![]));
            let ran = hooked.ran().before_commit;
            assert_eq!(ran, 1, "both commits ran right before the finish's commit");
            assert_eq!(
                answer,
                Ok(()),
                "the finish decision narrows decision 7's order rule to the writer of a moved counted row \
                 past the room: the row is ordered behind the finish, also where a third commit read it \
                 beside the running task"
            );
            let attempts = hooked.commit_attempts();
            assert_eq!(attempts, vec![Ok(())], "the finish applied one commit");
            let Record::Claim(left) = fx.rig.row(&moved).into_record() else {
                panic!("a claim stands under a claim key")
            };
            let stored = (fx.rig.task(lease.task).0.state, left.state);
            let beside = (TaskState::Done, ClaimState::Disputed);
            assert_eq!(
                stored, beside,
                "the store holds `Done` beside the disputed result"
            );
        }

        #[test]
        fn a_finish_commits_beside_an_uncounted_result_disputed_behind_its_walk() {
            let (n, _) = seeded(UNCOUNTED);
            let fx = Fx::new(n);
            let finding = fx.subject("finding");
            let lease = fx.task(Serves::Finding(finding));
            let (_, counted) = past_room(&fx, finding);
            let mut second = counted.clone();
            second.id = ClaimId::mint(fx.rig.at(), fx.rig.draw()).unwrap();
            assert!(counted.id < second.id, "the link's first result counts");
            fx.rig.put(Record::Claim(second.clone()));
            let uncounted = Key::Claim(second.id);
            second.state = ClaimState::Disputed;
            let (kernel, probe, hooked) = fx.probed(false);
            hooked.before_commit(peer_put(&fx.rig, Record::Claim(second)));
            let answer = kernel.commit_step(&lease, finish(vec![], vec![]));
            let ran = hooked.ran().before_commit;
            assert_eq!(ran, 1, "the dispute ran right before the finish's commit");
            assert_eq!(
                answer,
                Ok(()),
                "the finish decision narrows decision 7's one committed state to the counted rows, the \
                 scopes and the task row: a result the verdict read and did not count, disputed behind the \
                 walk of the results, is ordered behind the finish"
            );
            let reads = (
                probe.reads_of(&IndexEntry::ResultOf(finding)),
                probe.gets_of(&uncounted),
            );
            assert_eq!(
                reads,
                (1, 0),
                "one walk read the results, and no read by key named the second result"
            );
            let Record::Claim(left) = fx.rig.row(&uncounted).into_record() else {
                panic!("a claim stands under a claim key")
            };
            let stored = (fx.rig.task(lease.task).0.state, left.state);
            let beside = (TaskState::Done, ClaimState::Disputed);
            assert_eq!(
                stored, beside,
                "the store holds `Done` beside the disputed result"
            );
        }

        /// When binding the completion to the task pushes its size above `MAX_BODY_LEN`, registration makes one
        /// commit attempt, which the store refuses as invalid, and answers `TooLarge`. Where a peer cancels the task
        /// just before that commit, the store rejects the second attempt with `CommitError::Fenced(task)`, and
        /// registration returns `LeaseLost`.
        #[test]
        fn a_registration_past_the_body_bound_answers_too_large() {
            let (n, _) = seeded(BODY);
            let past = largest_admitted(n);
            for cancelled in [false, true] {
                let fx = Fx::new(n);
                let lease = fx.task(Serves::Goal);
                let correlation = fx.rig.correlation();
                let id = fx
                    .rig
                    .take_in(near_limit(&fx, "invalid", Some(correlation), past));
                let mut event = fx.rig.event(id);
                event
                    .subjects
                    .push(SubjectId::mint(fx.rig.at(), 1 << 70).unwrap());
                let body = encode(&Record::Event(event.clone())).map(|body| body.len());
                let unbound = (event.task, body);
                assert_eq!(
                    unbound,
                    (None, Ok(MAX_BODY_LEN)),
                    "the unbound completion fills the body"
                );
                fx.rig.put(Record::Event(event));
                let (kernel, hooked) = fx.hooked();
                let call = || kernel.register_wait(&lease, wait_on(correlation, DEADLINE));
                if !cancelled {
                    fx.refused_through(&hooked, KernelError::TooLarge, call);
                    let attempts = hooked.commit_attempts();
                    let invalid = vec![Err(CommitError::Invalid)];
                    assert_eq!(attempts, invalid, "one attempt, refused as invalid");
                    continue;
                }
                let (peer, _) = fx.worker();
                let (handoff, observer) = (Handoff::new(), fx.rig.worker_store());
                let (handed, task) = (handoff.clone(), lease.task);
                hooked.before_commit(move || {
                    assert_eq!(peer.cancel_task(task), Ok(()));
                    handed.hand(&observer);
                });
                fx.refused_after_hook(&hooked, &handoff, KernelError::LeaseLost, call);
                assert_eq!(hooked.ran().before_commit, 1, "the cancel ran");
                let attempts = hooked.commit_attempts();
                let refused = vec![Err(CommitError::Invalid), Err(CommitError::Fenced(task))];
                assert_eq!(
                    attempts, refused,
                    "the store judges the body first, then the fence"
                );
            }
        }
        /// A step plans a new wait `Open` and lists two events. After the step reads the first, a peer stores
        /// the second as a pending completion of that wait, bound to the step's task; the step is refused and
        /// the completion stays `Pending`. The same step, sent again, finds the completion stored, so its wait is
        /// born `Completed` and the step commits.
        fn completion_beside_planned_wait(n: u64) {
            let fx = Fx::new(n);
            let lease = fx.task(Serves::Goal);
            let correlation = fx.rig.correlation();
            let first = fx.event("first", Some(lease.task), None);
            let mut late = fx.rig.event(first);
            late.id = EventId::mint(fx.rig.at(), fx.rig.draw()).unwrap();
            let key = DeliveryKey::new(&format!("late-{n}")).unwrap();
            late.delivery_id = DeliveryId::new(fx.rig.source.clone(), key);
            late.correlation_id = Some(correlation);
            let completion = late.id;
            let (kernel, probe, hooked) = fx.probed(false);
            let (handoff, observer) = (Handoff::new(), fx.rig.worker_store());
            let put = peer_put(&fx.rig, Record::Event(late));
            let handed = handoff.clone();
            hooked.after_get(Key::Event(first), move || {
                put();
                handed.hand(&observer);
            });
            let waits = vec![wait_on(correlation, DEADLINE)];
            let step = Step::new(vec![first, completion], waits, vec![], StepEnd::Continue);
            let commit = || kernel.commit_step(&lease, step.clone());
            let refused = KernelError::IllegalTransition;
            fx.refused_after_hook(&hooked, &handoff, refused, commit);
            assert_eq!(hooked.ran().after_get, 1, "the peer's commit ran");
            let reads = probe.gets_of(&Key::Wait(correlation));
            assert_eq!(
                reads, 1,
                "the completion rule takes the planned wait unread"
            );
            assert_eq!(fx.rig.event_status(completion), EventStatus::Pending);
            let wait = fx.observer().get(&Key::Wait(correlation));
            assert_eq!(wait, Ok(None), "the refused step stores no wait");
            assert_eq!(kernel.commit_step(&lease, step), Ok(()));
            completed_by(&fx, completion, correlation, lease.task);
            assert_eq!(fx.rig.event_status(first), EventStatus::Handled);
        }

        /// A registration beside two pending completions of its id stores the wait `Completed` and the earlier
        /// event `Handled` and bound to its task in one commit, reads the id's pending events once, and leaves
        /// the later event `Pending` and unbound.
        fn born_completed(n: u64) {
            let fx = Fx::new(n);
            let lease = fx.task(Serves::Goal);
            let correlation = fx.rig.correlation();
            let earlier = fx.event("earlier", None, Some(correlation));
            let later = fx.event("later", None, Some(correlation));
            assert!(earlier < later, "the wait takes the earlier completion");
            let (kernel, probe, hooked) = fx.probed(false);
            let commits = hooked.records().commits();
            let recorded = applied(&hooked);
            let got = kernel.register_wait(&lease, wait_on(correlation, DEADLINE));
            assert_eq!(got, Ok(WaitState::Completed));
            assert_eq!(hooked.records().commits(), commits + 1, "one commit");
            let keys: Vec<Vec<Key>> = recorded
                .lock()
                .unwrap()
                .iter()
                .map(|commit| commit.puts().iter().map(|put| put.key()).collect())
                .collect();
            assert_eq!(
                keys,
                [vec![
                    Key::Task(lease.task),
                    Key::Wait(correlation),
                    Key::Event(earlier)
                ]],
                "the registering commit puts the task row, the wait and the completion, in that order"
            );
            let reads = probe.log().correlation_reads;
            assert_eq!(reads, 1, "a wait stored `Completed` takes no further look");
            completed_by(&fx, earlier, correlation, lease.task);
            let left = fx.rig.event(later);
            assert_eq!((left.status, left.task), (EventStatus::Pending, None));
        }

        /// A park that names a new wait whose completion is stored takes that completion in its own commit. Beside
        /// an open wait of the task, new in the step or stored ahead (`stored`), the park is refused while the
        /// step leaves that completion unlisted: it writes nothing, the task stays `Running` and the completion
        /// `Pending` and unbound. The same park that lists the completion commits, with the wait `Completed`, its
        /// event `Handled` and bound, the other wait `Open` and the task `Waiting`.
        fn park_beside_born_completed(n: u64, stored: bool) {
            let fx = Fx::new(n);
            let lease = fx.task(Serves::Goal);
            let (born, open) = (fx.rig.correlation(), fx.rig.correlation());
            let mut waits = vec![wait_on(born, DEADLINE)];
            if stored {
                let registered = fx.kernel().register_wait(&lease, wait_on(open, DEADLINE));
                assert_eq!(registered, Ok(WaitState::Open));
            } else {
                waits.push(wait_on(open, DEADLINE));
            }
            let completion = fx.event("born", None, Some(born));
            let park = |handled| Step::new(handled, waits.clone(), vec![], StepEnd::Park);
            let unlisted = || fx.kernel().commit_step(&lease, park(vec![]));
            fx.refused(KernelError::IllegalTransition, unlisted);
            assert_eq!(fx.rig.task(lease.task).0.state, TaskState::Running);
            let left = fx.rig.event(completion);
            assert_eq!((left.status, left.task), (EventStatus::Pending, None));
            let listed = fx.kernel().commit_step(&lease, park(vec![completion]));
            assert_eq!(listed, Ok(()));
            completed_by(&fx, completion, born, lease.task);
            assert_eq!(fx.rig.wait(open).state, WaitState::Open);
            assert_eq!(fx.rig.task(lease.task).0.state, TaskState::Waiting);
        }

        /// An unbound arrival of `label` whose event, with a task bound, has a body `past` bytes longer than
        /// `MAX_BODY_LEN`. Subjects fill all but about 200 bytes of the body, and the length of
        /// the delivery key sets the rest; the event is measured as intake builds it at the store's clock.
        fn near_limit(
            fx: &Fx,
            label: &str,
            correlation: Option<CorrelationId>,
            past: usize,
        ) -> Arrival {
            const KEY: usize = 200;
            let at = fx.rig.at();
            let key = |len: usize| {
                let head = format!("{label}-{}-", fx.n);
                format!("{head}{}", "k".repeat(len - head.len()))
            };
            let bound_len = |subjects: &[SubjectId], key: &str| {
                let delivery =
                    DeliveryId::new(fx.rig.source.clone(), DeliveryKey::new(key).unwrap());
                let id = EventId::mint(at, 0).unwrap();
                let kind = EventKind::new("build").unwrap();
                let payload = ContentHash::of(key.as_bytes());
                let mut event =
                    Event::new(id, delivery, kind, payload, fx.rig.scope, fx.home(), at);
                event.subjects = subjects.to_vec();
                event.correlation_id = correlation;
                event.task = Some(TaskId::mint(at, 0).unwrap());
                event.delivered_by = stamp();
                encode(&Record::Event(event)).unwrap().len()
            };
            // The subject count's varint takes two bytes more than the empty list's.
            let count = (MAX_BODY_LEN - bound_len(&[], &key(KEY)) - 2) / 16;
            let draws = 0..u128::try_from(count).unwrap();
            let subjects: Vec<_> = draws
                .map(|draw| SubjectId::mint(at, draw).unwrap())
                .collect();
            let rest = bound_len(&subjects, &key(KEY)) - KEY;
            let fitting = key(MAX_BODY_LEN - rest);
            assert_eq!(
                bound_len(&subjects, &fitting),
                MAX_BODY_LEN,
                "the arrival fills the body"
            );
            let taken = key(MAX_BODY_LEN - rest + past);
            let kind = EventKind::new("build").unwrap();
            let arrival = Arrival::new(
                DeliveryKey::new(&taken).unwrap(),
                kind,
                subjects,
                taken.into(),
            );
            match correlation {
                Some(correlation) => arrival.with_correlation_id(correlation),
                None => arrival,
            }
        }

        fn refusal(at: Timestamp) -> IntakeFailure {
            let detail = "the arrival is too large to store or to bind";
            IntakeFailure::new(at, PortError::new(PortErrorKind::Refused, detail))
        }

        fn split(fx: &Fx, mut rows: Vec<Versioned>) -> (Vec<Versioned>, SourceCursor) {
            let key = Key::SourceCursor(fx.rig.source.clone());
            let at = rows.iter().position(|row| row.record().key() == key);
            match rows.remove(at.expect("the rig's cursor")).into_record() {
                Record::SourceCursor(cursor) => (rows, cursor),
                other => panic!("{other:?} under a cursor key"),
            }
        }

        fn health(fx: &Fx) -> (HealthState, Option<IntakeFailure>) {
            let health = fx.kernel().intake_health(&fx.rig.source).unwrap();
            (health.state, health.last_failure)
        }

        fn cursor_version(fx: &Fx) -> u64 {
            fx.rig
                .row(&Key::SourceCursor(fx.rig.source.clone()))
                .version()
        }

        fn stored_under(fx: &Fx, key: &str) -> Option<Event> {
            let delivery = DeliveryId::new(fx.rig.source.clone(), DeliveryKey::new(key).unwrap());
            let row = fx.observer().event_by_delivery(&delivery).unwrap()?;
            match row.into_record() {
                Record::Event(event) => Some(event),
                other => panic!("{other:?} under an event key"),
            }
        }

        /// How many bytes past `MAX_BODY_LEN` the bound event of the largest unbound arrival that intake admits
        /// reaches: the length before the first that intake refuses, probed on a fresh rig for each length from
        /// the limit up to 17 bytes past it.
        fn largest_admitted(n: u64) -> usize {
            let admits = |past: usize| {
                let fx = Fx::new(n);
                let arrival = near_limit(&fx, "probe", Some(fx.rig.correlation()), past);
                fx.rig.ports.intake().push(&fx.rig.source, arrival);
                fx.kernel().intake(&fx.rig.source, 8).is_ok()
            };
            assert!(
                admits(0),
                "intake admits an arrival whose bound event fills the body"
            );
            let refused = (1..=17).find(|&past| !admits(past));
            let past =
                refused.expect("intake refuses an arrival that passes the body even unbound") - 1;
            assert_eq!(past, 0, "intake admits no bound event past the body");
            past
        }

        /// The largest unbound arrival that intake admits is stored, and `register_wait`, a step's new wait,
        /// `settle_wait` and `bind` each bind it, its bound body exactly `MAX_BODY_LEN` bytes long. An arrival one
        /// byte longer leaves the source's acknowledged position unchanged.
        fn bound_at_the_limit(n: u64) {
            let past = largest_admitted(n);
            let fx = Fx::new(n);
            let lease = fx.task(Serves::Goal);
            let at_limit = |id: EventId, task: TaskId| {
                let event = fx.rig.event(id);
                assert_eq!(
                    event.task,
                    Some(task),
                    "the binder binds the event to its task"
                );
                let body = encode(&Record::Event(event)).map(|body| body.len());
                assert_eq!(body, Ok(MAX_BODY_LEN), "the bound event fills the body");
            };
            let registered = fx.rig.correlation();
            let id = fx
                .rig
                .take_in(near_limit(&fx, "registered", Some(registered), past));
            let got = fx
                .kernel()
                .register_wait(&lease, wait_on(registered, DEADLINE));
            assert_eq!(got, Ok(WaitState::Completed));
            completed_by(&fx, id, registered, lease.task);
            at_limit(id, lease.task);
            let stepped = fx.rig.correlation();
            let id = fx
                .rig
                .take_in(near_limit(&fx, "stepped", Some(stepped), past));
            let waits = vec![wait_on(stepped, DEADLINE)];
            let step = Step::new(vec![id], waits, vec![], StepEnd::Continue);
            assert_eq!(fx.kernel().commit_step(&lease, step), Ok(()));
            completed_by(&fx, id, stepped, lease.task);
            at_limit(id, lease.task);
            let settled = fx.rig.correlation();
            let got = fx
                .kernel()
                .register_wait(&lease, wait_on(settled, DEADLINE));
            assert_eq!(got, Ok(WaitState::Open));
            let id = fx
                .rig
                .take_in(near_limit(&fx, "settled", Some(settled), past));
            let got = fx.kernel().settle_wait(settled, Settlement::Completion(id));
            assert_eq!(got, Ok(SettleOutcome::Settled));
            completed_by(&fx, id, settled, lease.task);
            at_limit(id, lease.task);
            let id = fx.rig.take_in(near_limit(&fx, "routed", None, past));
            let routed = fx.kernel().bind(id);
            let Ok(Some(task)) = routed else {
                panic!("the router binds the event to a new task, got {routed:?}");
            };
            at_limit(id, task);
            let over = |fx: &Fx, correlation: Option<CorrelationId>| {
                let intake = fx.rig.ports.intake();
                let (rows, mut cursor) = split(fx, snapshot(fx.observer()));
                let acked = intake.acked(&fx.rig.source);
                let (version, commits) = (cursor_version(fx), fx.store.records().commits());
                intake.push(
                    &fx.rig.source,
                    near_limit(fx, "over", correlation, past + 1),
                );
                let got = fx.kernel().intake(&fx.rig.source, 8);
                assert_eq!(got, Err(KernelError::TooLarge), "{correlation:?}");
                let stored = (cursor_version(fx), fx.store.records().commits());
                assert_eq!(
                    stored,
                    (version + 1, commits + 1),
                    "one commit of the cursor"
                );
                cursor.last_failure = Some(refusal(fx.observer().now().unwrap()));
                assert_eq!(
                    split(fx, snapshot(fx.observer())),
                    (rows, cursor.clone()),
                    "the refusal alone is stored, on the cursor"
                );
                assert_eq!(
                    intake.acked(&fx.rig.source),
                    acked,
                    "the source is acknowledged no further"
                );
                let refused = (HealthState::Unreadable, cursor.last_failure.clone());
                assert_eq!(health(fx), refused, "the refusal reads Unreadable");
                let none = IntakeOutcome::new(vec![], 0, cursor.position);
                assert_eq!(fx.kernel().intake(&fx.rig.source, 0), Ok(none));
                let checked = (cursor_version(fx), fx.store.records().commits());
                assert_eq!(
                    checked,
                    (version + 2, commits + 2),
                    "one commit of the check"
                );
                cursor.checked_at = Some(fx.observer().now().unwrap());
                let checked = split(fx, snapshot(fx.observer())).1;
                assert_eq!(checked, cursor, "a good check beside the refusal");
                assert_eq!(health(fx), refused, "a call with max 0 keeps the refusal");
            };
            over(&fx, Some(fx.rig.correlation()));
            // The arrival the router binds carries no correlation id; its row runs on a rig and a source of its own.
            over(&Fx::new(n), None);
            ahead_of_refused(&Fx::new(n), past);
        }

        fn ahead_of_refused(fx: &Fx, past: usize) {
            let (source, intake) = (&fx.rig.source, fx.rig.ports.intake());
            let (rows, mut cursor) = split(fx, snapshot(fx.observer()));
            let keys = ["ahead", "behind"].map(|label| format!("{label}-{}", fx.n));
            let ahead = intake.push(source, arrival(&keys[0]));
            let task = TaskId::mint(fx.rig.at(), fx.rig.draw()).unwrap();
            let refused = near_limit(fx, "refused", None, past + 1).with_task(task);
            let head = intake.push(source, refused.clone());
            let last = intake.push(source, arrival(&keys[1]));
            let waiting = vec![(head, refused), (last, arrival(&keys[1]))];
            let waiting = Batch::new(ahead, waiting).expect("positions that rise from the prefix");
            let delivered = intake.delivered_through(source, last);
            assert_eq!(delivered.len(), 3, "the source holds three deliveries");
            let (kernel, store) = fx.hooked();
            let got = kernel.intake(source, 8);
            let Some(stored) = stored_under(fx, &keys[0]) else {
                panic!("the arrival ahead is stored, got {got:?}");
            };
            assert_eq!(stored.delivered_by, stamp(), "the narrowed prefix");
            let id = stored.id;
            assert_eq!(got, Ok(IntakeOutcome::new(vec![id], 0, ahead)));
            let attempts = store.commit_attempts();
            assert_eq!(attempts, [Ok(()), Ok(())], "the prefix and the refusal");
            assert_eq!(
                intake.acked(source),
                ahead,
                "acknowledged at the arrival ahead"
            );
            assert_eq!(
                intake.read(source, ahead, 3),
                Ok(waiting.clone()),
                "the source holds the refused arrival and the one behind it"
            );
            let at = fx.observer().now().unwrap();
            cursor.position = ahead;
            cursor.checked_at = Some(at);
            cursor.last_failure = Some(refusal(at));
            let (after, held) = split(fx, snapshot(fx.observer()));
            assert_eq!(held, cursor, "the cursor holds the refusal");
            let others = without(after.clone(), &Key::Event(id));
            assert_eq!(others, rows, "the arrival ahead is the one record more");
            let version = cursor_version(fx);
            let got = kernel.intake(source, 8);
            assert_eq!(got, Err(KernelError::TooLarge), "the refused arrival");
            let stored = (cursor_version(fx), store.commit_attempts());
            assert_eq!(
                stored,
                (version + 1, vec![Ok(()); 3]),
                "the refusal stored again"
            );
            let unchanged = split(fx, snapshot(fx.observer()));
            assert_eq!(unchanged, (after, cursor), "no event more");
            assert_eq!(intake.acked(source), ahead, "acknowledged no further");
            assert_eq!(
                intake.read(source, ahead, 3),
                Ok(waiting),
                "a second refusal leaves the same arrivals waiting"
            );
            assert_eq!(
                stored_under(fx, &keys[1]),
                None,
                "the arrival behind is unstored"
            );
        }

        /// `register_wait`, `commit_step` with a new wait, `settle_wait` and `bind` preserve the event's stored
        /// `delivered_by` value. So do `settle_wait` of a settled wait, `bind` of a completion to its wait's task
        /// and a step's mark of an event the step fetched. A redelivery of a stored event leaves its row unchanged.
        fn binders_keep_the_origin(n: u64, origin: &DeliveredBy) {
            let fx = Fx::new(n);
            let lease = fx.task(Serves::Goal);
            let put = |key: &str, task: Option<TaskId>, correlation: Option<CorrelationId>| {
                let id = fx.event(key, task, correlation);
                let mut event = fx.rig.event(id);
                event.delivered_by = origin.clone();
                fx.rig.put(Record::Event(event));
                id
            };
            let stored =
                |key: &str, correlation: Option<CorrelationId>| put(key, None, correlation);
            let kept = |id: EventId, binder: &str| {
                let kept = fx.rig.event(id).delivered_by;
                assert_eq!(&kept, origin, "{binder} keeps what it read");
            };
            let registered = fx.rig.correlation();
            let id = stored("kept-registered", Some(registered));
            let got = fx
                .kernel()
                .register_wait(&lease, wait_on(registered, DEADLINE));
            assert_eq!(got, Ok(WaitState::Completed));
            completed_by(&fx, id, registered, lease.task);
            kept(id, "register_wait");
            let stepped = fx.rig.correlation();
            let id = stored("kept-stepped", Some(stepped));
            let waits = vec![wait_on(stepped, DEADLINE)];
            let step = Step::new(vec![id], waits, vec![], StepEnd::Continue);
            assert_eq!(fx.kernel().commit_step(&lease, step), Ok(()));
            completed_by(&fx, id, stepped, lease.task);
            kept(id, "a step's new wait");
            let settled = fx.rig.correlation();
            let got = fx
                .kernel()
                .register_wait(&lease, wait_on(settled, DEADLINE));
            assert_eq!(got, Ok(WaitState::Open));
            let id = stored("kept-settled", Some(settled));
            let got = fx.kernel().settle_wait(settled, Settlement::Completion(id));
            assert_eq!(got, Ok(SettleOutcome::Settled));
            completed_by(&fx, id, settled, lease.task);
            kept(id, "settle_wait");
            let id = stored("kept-routed", None);
            let routed = fx.kernel().bind(id);
            let Ok(Some(task)) = routed else {
                panic!("the router binds the event to a new task, got {routed:?}");
            };
            assert_eq!(fx.rig.event(id).task, Some(task));
            kept(id, "bind");
            let row = fx.rig.row(&Key::Event(id));
            let again = arrival(&format!("kept-routed-{n}"));
            fx.rig.ports.intake().push(&fx.rig.source, again);
            let got = fx.kernel().intake(&fx.rig.source, 8).unwrap();
            assert_eq!((got.stored, got.duplicates), (vec![], 1));
            assert_eq!(
                fx.rig.row(&Key::Event(id)),
                row,
                "a redelivery keeps the row"
            );
            let late = stored("kept-late", Some(settled));
            let got = fx
                .kernel()
                .settle_wait(settled, Settlement::Completion(late));
            let already = SettleOutcome::AlreadySettled(WaitState::Completed);
            assert_eq!(got, Ok(already));
            completed_by(&fx, late, settled, lease.task);
            kept(late, "settle_wait of a settled wait");
            let open = fx.rig.correlation();
            let got = fx.kernel().register_wait(&lease, wait_on(open, DEADLINE));
            assert_eq!(got, Ok(WaitState::Open));
            let id = stored("kept-bound", Some(open));
            assert_eq!(fx.kernel().bind(id), Ok(Some(lease.task)));
            let bound = fx.rig.event(id);
            let pending = (EventStatus::Pending, Some(lease.task));
            assert_eq!((bound.status, bound.task), pending);
            kept(id, "bind of a completion");
            let id = put("kept-marked", Some(lease.task), None);
            let step = proceed(vec![id], vec![fx.effect("comment", "kept")]);
            assert_eq!(fx.kernel().commit_step(&lease, step), Ok(()));
            assert_eq!(fx.rig.event_status(id), EventStatus::Handled);
            kept(id, "a step's mark of an event it fetched");
        }

        /// A completion with no wait is refused in a `Continue` and in a `Finish` step, each beside an intent so
        /// that the completion rule alone refuses it; then a completion beside its `Open` wait is refused in a
        /// `Continue` or `Park` step regardless of whether the step names the `Open` wait, and in a `Finish`
        /// step, which the wait check refuses as well. Each group runs in the seed's order. A timeout lets the
        /// step that names the wait commit, and a registration that completes the first completion lets the
        /// finish commit.
        fn refused_beside_no_settled_wait(stream: &mut Stream, n: u64) {
            let fx = Fx::new(n);
            let lease = fx.task(Serves::Goal);
            let (alone, beside) = (fx.rig.correlation(), fx.rig.correlation());
            let step = |event: EventId, then: StepEnd, named: Option<CorrelationId>| {
                let waits = named
                    .map(|named| wait_on(named, DEADLINE))
                    .into_iter()
                    .collect();
                let effects = vec![fx.effect("comment", "next")];
                Step::new(vec![event], waits, effects, then)
            };
            let refuse = |rows: &mut [(EventId, StepEnd, Option<CorrelationId>)],
                          stream: &mut Stream| {
                stream.shuffle(rows);
                for &(event, then, named) in rows.iter() {
                    let commit = || fx.kernel().commit_step(&lease, step(event, then, named));
                    fx.refused(KernelError::IllegalTransition, commit);
                }
            };
            let no_wait = fx.event("no-wait", Some(lease.task), Some(alone));
            refuse(
                &mut [
                    (no_wait, StepEnd::Continue, None),
                    (no_wait, StepEnd::Finish, None),
                ],
                stream,
            );
            let registered = fx.kernel().register_wait(&lease, wait_on(beside, DEADLINE));
            assert_eq!(registered, Ok(WaitState::Open));
            let open_wait = fx.event("open-wait", Some(lease.task), Some(beside));
            refuse(
                &mut [
                    (open_wait, StepEnd::Continue, None),
                    (open_wait, StepEnd::Continue, Some(beside)),
                    (open_wait, StepEnd::Park, None),
                    (open_wait, StepEnd::Park, Some(beside)),
                    (open_wait, StepEnd::Finish, None),
                ],
                stream,
            );
            let next = || vec![fx.effect("comment", "next")];
            let listing = |events: Vec<EventId>| {
                let step = Step::new(events, vec![], next(), StepEnd::Continue);
                fx.kernel().commit_step(&lease, step)
            };
            let plain = fx.event("plain", Some(lease.task), None);
            fx.refused(KernelError::IllegalTransition, || {
                listing(vec![plain, open_wait])
            });
            let other = fx.task(Serves::Goal);
            let foreign = fx.event("foreign", Some(other.task), Some(beside));
            fx.refused(KernelError::WrongTask, || listing(vec![foreign]));
            let missing = EventId::mint(fx.rig.at(), fx.rig.draw()).unwrap();
            let absent = KernelError::NotFound(Key::Event(missing));
            fx.refused(KernelError::IllegalTransition, || {
                listing(vec![open_wait, missing])
            });
            fx.refused(absent, || listing(vec![missing, open_wait]));
            let blobs = fx.rig.ports.ports().blob_store;
            let payload = ContentHash::of(&fx.effect("comment", "next").payload);
            let stored = blobs.get(fx.home(), &payload);
            assert_eq!(stored, Ok(None), "a refused step stores no payload");
            fx.time_out(beside);
            let named = step(open_wait, StepEnd::Continue, Some(beside));
            assert_eq!(fx.kernel().commit_step(&lease, named), Ok(()));
            assert_eq!(fx.rig.event_status(open_wait), EventStatus::Handled);
            let operation = fx.operation_id(lease.task, Serves::Goal, "comment");
            let sent = fx.kernel().dispatch(&lease, operation);
            assert_eq!(sent, Ok(OperationState::Confirmed));
            let completed = fx.kernel().register_wait(&lease, wait_on(alone, DEADLINE));
            assert_eq!(completed, Ok(WaitState::Completed));
            let finishing = step(no_wait, StepEnd::Finish, None);
            assert_eq!(fx.kernel().commit_step(&lease, finishing), Ok(()));
            assert_eq!(fx.rig.task(lease.task).0.state, TaskState::Done);
        }

        /// After a timeout or a cancel, a late completion ends `Handled` and bound to the wait's task, the call
        /// answers `AlreadySettled`, and the wait keeps its row; intake health reads `Busy` until then and
        /// `Quiet` after. The park behind the timeout stores the task `Pending`, since the timeout settled a wait
        /// of the running task. A second offer writes nothing, and a timeout offered to the cancelled wait before
        /// its deadline answers `AlreadySettled`. With `parks_again` set, the holder's second park stores the task
        /// `Waiting` ahead of the late completion, whose offer leaves the task row at its version.
        fn late_completion(n: u64, cancel: bool, parks_again: bool) {
            let fx = Fx::new(n);
            let lease = fx.task(Serves::Goal);
            let correlation = fx.rig.correlation();
            let registered = fx
                .kernel()
                .register_wait(&lease, wait_on(correlation, DEADLINE));
            assert_eq!(registered, Ok(WaitState::Open));
            let settled = if cancel {
                assert_eq!(fx.kernel().cancel_task(lease.task), Ok(()));
                // A timeout offered to the settled wait before its deadline answers from the stored state.
                let early = fx.kernel().settle_wait(correlation, Settlement::Timeout);
                let cancelled = SettleOutcome::AlreadySettled(WaitState::Cancelled);
                assert_eq!(early, Ok(cancelled));
                WaitState::Cancelled
            } else {
                fx.time_out(correlation);
                let parked = fx.rig.correlation();
                let waits = vec![wait_on(parked, DEADLINE + 50)];
                let park = Step::new(vec![], waits, vec![], StepEnd::Park);
                assert_eq!(fx.kernel().commit_step(&lease, park), Ok(()));
                assert_eq!(fx.rig.wait(parked).state, WaitState::Open);
                assert_eq!(fx.rig.task(lease.task).0.state, TaskState::Pending);
                if parks_again {
                    park_again(&fx, lease.task);
                }
                WaitState::TimedOut
            };
            let wait = fx.rig.row(&Key::Wait(correlation));
            let late = fx.event("late", None, Some(correlation));
            let before = snapshot(fx.observer());
            let health = || fx.kernel().intake_health(&fx.rig.source).unwrap().state;
            assert_eq!(
                health(),
                HealthState::Busy,
                "the late completion is pending"
            );
            let offer = || {
                fx.kernel()
                    .settle_wait(correlation, Settlement::Completion(late))
            };
            assert_eq!(offer(), Ok(SettleOutcome::AlreadySettled(settled)));
            let event = fx.rig.event(late);
            assert_eq!(
                (event.status, event.task),
                (EventStatus::Handled, Some(lease.task))
            );
            assert_eq!(
                fx.rig.row(&Key::Wait(correlation)),
                wait,
                "the wait keeps its row"
            );
            let late_key = Key::Event(late);
            let others = |rows: Vec<Versioned>| -> Vec<Versioned> {
                let other = |row: &Versioned| row.record().key() != late_key;
                rows.into_iter().filter(other).collect()
            };
            assert_eq!(
                others(snapshot(fx.observer())),
                others(before),
                "the offer writes the late event alone"
            );
            assert_eq!(health(), HealthState::Quiet);
            let (before, commits) = (snapshot(fx.observer()), fx.store.records().commits());
            assert_eq!(offer(), Ok(SettleOutcome::AlreadySettled(settled)));
            assert_eq!(
                snapshot(fx.observer()),
                before,
                "a second offer writes nothing"
            );
            assert_eq!(fx.store.records().commits(), commits);
            if parks_again {
                let parked = fx.rig.task(lease.task).0.state;
                assert_eq!(
                    parked,
                    TaskState::Waiting,
                    "a late completion of a timed-out wait leaves its Waiting task parked"
                );
            }
        }

        /// The second park establishes the precondition for the late offer: `task` is `TaskState::Waiting` with
        /// `woken` clear.
        fn park_again(fx: &Fx, task: TaskId) {
            let again = fx.kernel().claim(task).expect("the holder's claim");
            let park = Step::new(vec![], vec![], vec![], StepEnd::Park);
            assert_eq!(fx.kernel().commit_step(&again, park), Ok(()));
            let parked = fx.rig.task(task).0;
            assert_eq!(
                (parked.state, parked.woken),
                (TaskState::Waiting, false),
                "the park under the second claim meets a clear bit"
            );
        }

        /// Against a timed-out wait, an event of another correlation id is `NotCorrelated`, also where it is
        /// bound to another task, one of the wait's id bound to another task is `WrongTask` and an absent one is
        /// `NotFound`, each left as stored. An absent event offered to an unregistered id answers
        /// `NotRegistered`. An event already handled and unbound stays as stored, and the home completion ends
        /// `Handled`.
        fn foreign_offers(n: u64) {
            let fx = Fx::new(n);
            let (lease, other) = (fx.task(Serves::Goal), fx.task(Serves::Goal));
            let (correlation, elsewhere) = (fx.rig.correlation(), fx.rig.correlation());
            let registered = fx
                .kernel()
                .register_wait(&lease, wait_on(correlation, DEADLINE));
            assert_eq!(registered, Ok(WaitState::Open));
            fx.time_out(correlation);
            let uncorrelated = fx.event("uncorrelated", None, Some(elsewhere));
            let foreign = fx.event("foreign", Some(other.task), Some(correlation));
            let offer = |event| {
                fx.kernel()
                    .settle_wait(correlation, Settlement::Completion(event))
            };
            let neither = fx.event("neither", Some(other.task), Some(elsewhere));
            fx.refused(KernelError::NotCorrelated, || offer(uncorrelated));
            fx.refused(KernelError::NotCorrelated, || offer(neither));
            fx.refused(KernelError::WrongTask, || offer(foreign));
            let missing = EventId::mint(fx.rig.at(), fx.rig.draw()).unwrap();
            fx.refused(KernelError::NotFound(Key::Event(missing)), || {
                offer(missing)
            });
            let unregistered = fx.rig.correlation();
            let (before, commits) = (snapshot(fx.observer()), fx.store.records().commits());
            let offered = fx
                .kernel()
                .settle_wait(unregistered, Settlement::Completion(missing));
            assert_eq!(offered, Ok(SettleOutcome::NotRegistered));
            assert_eq!(snapshot(fx.observer()), before);
            assert_eq!(fx.store.records().commits(), commits);
            // An event already handled and unbound is left as stored.
            let unbound = fx.event("unbound", None, Some(correlation));
            let mut handled = fx.rig.event(unbound);
            handled.status = EventStatus::Handled;
            fx.rig.put(Record::Event(handled));
            let (before, commits) = (snapshot(fx.observer()), fx.store.records().commits());
            let settled = SettleOutcome::AlreadySettled(WaitState::TimedOut);
            assert_eq!(offer(unbound), Ok(settled));
            assert_eq!(
                snapshot(fx.observer()),
                before,
                "an unbound handled event stays as stored"
            );
            assert_eq!(fx.store.records().commits(), commits);
            let home = fx.event("home", None, Some(correlation));
            let before = without(snapshot(fx.observer()), &Key::Event(home));
            assert_eq!(offer(home), Ok(settled));
            let after = without(snapshot(fx.observer()), &Key::Event(home));
            assert_eq!(after, before, "the home offer writes its event alone");
            let event = fx.rig.event(home);
            assert_eq!(
                (event.status, event.task),
                (EventStatus::Handled, Some(lease.task))
            );
            for left in [uncorrelated, neither, foreign] {
                assert_eq!(fx.rig.event_status(left), EventStatus::Pending);
            }
        }

        /// During the next `before_commit` hook on `hooked`, a second worker takes in one completion of each of
        /// `correlations`; `taken` records each stored event's ID paired with the correlation ID of the arrival
        /// that the event's delivery key names.
        fn completions_in_between(
            fx: &Fx,
            hooked: &Hooked,
            correlations: &[CorrelationId],
            key: &str,
            taken: &Taken,
        ) {
            let mut arrivals = Vec::new();
            for (index, &correlation) in correlations.iter().enumerate() {
                let before = fx.holding(IndexEntry::PendingCorrelation(correlation));
                assert_eq!(
                    before,
                    vec![],
                    "no pending event of the id stands before the call"
                );
                let label = format!("{key}-{index}-{}", fx.n);
                arrivals.push((DeliveryKey::new(&label).unwrap(), correlation));
                let completion = arrival(&label).with_correlation_id(correlation);
                fx.rig.ports.intake().push(&fx.rig.source, completion);
            }
            let (taker, _) = fx.worker();
            let (source, observer) = (fx.rig.source.clone(), fx.rig.worker_store());
            let taken = taken.clone();
            hooked.before_commit(move || {
                let outcome = taker.intake(&source, 8).unwrap();
                assert_eq!(
                    outcome.stored.len(),
                    arrivals.len(),
                    "the hook takes each completion in"
                );
                for id in outcome.stored {
                    let row = observer.get(&Key::Event(id)).unwrap();
                    let Some(Record::Event(event)) = row.map(Versioned::into_record) else {
                        panic!("the hook's intake stores each event it reports")
                    };
                    let input = arrivals
                        .iter()
                        .find(|(label, _)| label == event.delivery_id.key());
                    let Some(&(_, correlation)) = input else {
                        panic!("the event's delivery key names an arrival of the hook")
                    };
                    taken.lock().unwrap().push((id, correlation));
                }
            });
        }

        /// After each applied commit of `hooked`, the observer reads the task of each wait that the commit puts
        /// `Completed` and verifies that the task has left `Waiting`. For each pair in `taken` whose event is
        /// `Handled`, the event carries the pair's correlation ID and that ID's wait is stored settled. The event
        /// of each pair in `taken` must have a row. The returned log holds the task state read after each commit
        /// that completes a wait, beside that wait's correlation ID.
        /// Guard uniqueness applies to every applied commit, including the initial plan's commit and the commit
        /// that wakes a `Waiting` task.
        fn watch_commits(fx: &Fx, hooked: &Hooked, taken: &Taken) -> (Woken, TaskPuts) {
            let (watch, woken, task_puts) = commit_watch(fx, taken);
            hooked.record_commits(watch);
            (woken, task_puts)
        }

        /// `commit_watch` returns the observer of `watch_commits` and its two logs, so a case can wrap the
        /// observer before registering it with `record_commits`.
        fn commit_watch(
            fx: &Fx,
            taken: &Taken,
        ) -> (impl FnMut(&Transaction) + Send + 'static, Woken, TaskPuts) {
            let (observer, taken) = (fx.rig.worker_store(), taken.clone());
            let woken = Arc::new(Mutex::new(vec![]));
            let log = woken.clone();
            let task_puts = Arc::new(Mutex::new(vec![]));
            let task_log = task_puts.clone();
            let watch = move |transaction: &Transaction| {
                let guards = transaction.guards();
                let repeated = (1..guards.len()).any(|at| guards[..at].contains(&guards[at]));
                assert!(
                    !repeated,
                    "an applied commit holds each guard once: {guards:?}"
                );
                let puts = transaction.puts();
                let tasks = puts.iter().filter_map(|put| match put.record() {
                    Record::Task(task) => Some(task.clone()),
                    _ => None,
                });
                task_log.lock().unwrap().push(tasks.collect());
                for put in puts {
                    let Record::Wait(wait) = put.record() else {
                        continue;
                    };
                    if wait.state != WaitState::Completed {
                        continue;
                    }
                    let handled = puts.iter().any(|put| {
                        matches!(put.record(), Record::Event(event)
                            if event.correlation_id == Some(wait.correlation_id)
                                && event.status == EventStatus::Handled
                                && event.task == Some(wait.task))
                    });
                    assert!(
                        handled,
                        "the commit that completes a wait marks its completion"
                    );
                    let task = observer.get(&Key::Task(wait.task)).unwrap().unwrap();
                    let Record::Task(task) = task.into_record() else {
                        panic!("a task under a task key")
                    };
                    assert_ne!(
                        task.state,
                        TaskState::Waiting,
                        "the commit that completes a wait wakes its task"
                    );
                    log.lock().unwrap().push((wait.correlation_id, task.state));
                }
                for &(id, requested) in taken.lock().unwrap().iter() {
                    let row = observer.get(&Key::Event(id)).unwrap();
                    let Some(Record::Event(event)) = row.map(Versioned::into_record) else {
                        panic!("the hook's reported event has its row")
                    };
                    if event.status == EventStatus::Handled {
                        assert_eq!(
                            event.correlation_id,
                            Some(requested),
                            "a handled completion carries its arrival's correlation id"
                        );
                        let wait = observer.get(&Key::Wait(requested)).unwrap();
                        let Some(Record::Wait(wait)) = wait.map(Versioned::into_record) else {
                            panic!("a handled completion has its wait stored")
                        };
                        assert_ne!(wait.state, WaitState::Open, "a handled completion's wait");
                    }
                }
            };
            (watch, woken, task_puts)
        }

        #[track_caller]
        fn completed_by(fx: &Fx, id: EventId, correlation: CorrelationId, task: TaskId) {
            let event = fx.rig.event(id);
            assert_eq!(
                (event.status, event.task, event.correlation_id),
                (EventStatus::Handled, Some(task), Some(correlation))
            );
            assert_eq!(fx.rig.wait(correlation).state, WaitState::Completed);
        }

        /// A completion taken in between a registration's read and its commit completes the wait in that call,
        /// as does a completion taken in during the step that creates its wait. The same guarantee covers both
        /// waits of a two-wait step. Each call drains the pending events for every requested correlation ID.
        /// The park's row runs first, so the park meets a clear bit: its commit stores the task `Waiting`, and the
        /// further look's commit puts it `Pending` with the bit clear, a settlement that wakes a `Waiting` task.
        /// The holder claims the task again, and behind the registration and each continuing step the task is
        /// `Running` with the bit set, since the look settled a wait of the running task. Each look's guards are
        /// the fence of the call's lease, then the check of the task's row where the look meets a running task
        /// whose bit is already set; a look that wakes a `Waiting` task or sets the bit puts the row instead.
        fn further_look(n: u64) {
            let fx = Fx::new(n);
            let lease = fx.task(Serves::Goal);
            let (kernel, hooked) = fx.hooked();
            let taken = Arc::new(Mutex::new(vec![]));
            let (mut watch, woken, task_puts) = commit_watch(&fx, &taken);
            let guard_log = Arc::new(Mutex::new(vec![]));
            let kept = guard_log.clone();
            hooked.record_commits(move |transaction| {
                watch(transaction);
                kept.lock().unwrap().push(transaction.guards().to_vec());
            });
            let check =
                |calls: usize, requested: &[CorrelationId], woke: TaskState, look: &[Guard]| {
                    assert_eq!(
                        hooked.ran().before_commit,
                        calls,
                        "the hook ran inside call {calls}"
                    );
                    let taken = taken.lock().unwrap();
                    for &(id, correlation) in taken.iter() {
                        completed_by(&fx, id, correlation, lease.task);
                    }
                    let woken = woken.lock().unwrap();
                    for &correlation in requested {
                        let of = |&&(_, of): &&(EventId, CorrelationId)| of == correlation;
                        let ids = taken.iter().filter(of).count();
                        assert_eq!(ids, 1, "call {calls}: one completion of each requested id");
                        let wait = fx.rig.wait(correlation).state;
                        assert_eq!(
                            wait,
                            WaitState::Completed,
                            "call {calls}: the requested wait"
                        );
                        let found = fx.observer().pending_events_by_correlation(
                            correlation,
                            None,
                            PageLimit::MAX,
                        );
                        assert_eq!(
                            found.unwrap(),
                            vec![],
                            "call {calls}: the completion is handled"
                        );
                        let states: Vec<TaskState> = woken
                            .iter()
                            .filter(|&&(woke, _)| woke == correlation)
                            .map(|&(_, state)| state)
                            .collect();
                        assert_eq!(
                            states,
                            vec![woke],
                            "call {calls}: the task after the completing commit"
                        );
                    }
                    // The verb's own commit applies first in each call, so the looks' commits start at index 1.
                    let looks = vec![look.to_vec(); requested.len()];
                    let commits = std::mem::take(&mut *guard_log.lock().unwrap());
                    assert_eq!(
                        commits.get(1..),
                        Some(&looks[..]),
                        "call {calls}: the guards of each look: {commits:?}"
                    );
                };
            let parked = fx.rig.correlation();
            completions_in_between(&fx, &hooked, &[parked], "Park-1", &taken);
            let park = Step::new(
                vec![],
                vec![wait_on(parked, DEADLINE)],
                vec![],
                StepEnd::Park,
            );
            let from = task_puts.lock().unwrap().len();
            assert_eq!(kernel.commit_step(&lease, park), Ok(()));
            let fence = Guard::Fence(lease.task, lease.token);
            check(1, &[parked], TaskState::Pending, &[fence]);
            let applied = task_puts.lock().unwrap()[from..].to_vec();
            let [park_puts, look_puts] = &applied[..] else {
                panic!(
                    "the park's call applied two commits, the park's and the look's: {applied:?}"
                )
            };
            let [stored] = &park_puts[..] else {
                panic!("the park's commit puts the task once: {park_puts:?}")
            };
            assert_eq!(
                (stored.state, stored.woken),
                (TaskState::Waiting, false),
                "the park's commit stored the task `Waiting` beside a clear bit"
            );
            let looked = Task {
                state: TaskState::Pending,
                ..stored.clone()
            };
            assert_eq!(
                look_puts[..],
                [looked.clone()][..],
                "the look's commit put the task `Pending` with the bit clear"
            );
            assert_eq!(fx.rig.task(lease.task).0, looked, "the stored task");

            let lease = fx.kernel().claim(lease.task).unwrap();
            let running = |calls: usize, what: &str| {
                let held = fx.rig.task(lease.task).0;
                let state = (held.state, held.woken);
                assert_eq!(state, (TaskState::Running, true), "call {calls}: {what}");
            };
            let registered = fx.rig.correlation();
            completions_in_between(&fx, &hooked, &[registered], "registered", &taken);
            let got = kernel.register_wait(&lease, wait_on(registered, DEADLINE));
            assert_eq!(got, Ok(WaitState::Completed));
            let fence = Guard::Fence(lease.task, lease.token);
            check(
                2,
                &[registered],
                TaskState::Running,
                std::slice::from_ref(&fence),
            );
            running(2, "the look settled a wait of the running task");
            for (calls, count) in (3..).zip([1, 2]) {
                let correlations: Vec<CorrelationId> =
                    (0..count).map(|_| fx.rig.correlation()).collect();
                let key = format!("Continue-{count}");
                completions_in_between(&fx, &hooked, &correlations, &key, &taken);
                let waits = correlations.iter().map(|&c| wait_on(c, DEADLINE)).collect();
                let step = Step::new(vec![], waits, vec![], StepEnd::Continue);
                assert_eq!(kernel.commit_step(&lease, step), Ok(()), "{key}");
                let (_, version) = fx.rig.task(lease.task);
                let task_check = Guard::Check(Key::Task(lease.task), Expect::Version(version));
                let look = [fence.clone(), task_check];
                check(calls, &correlations, TaskState::Running, &look);
                running(calls, "the bit stays set");
            }
            assert_eq!(
                taken.lock().unwrap().len(),
                5,
                "the hooks took five completions in"
            );
            assert!(hooked.ran().recorded > 0, "the commit observer ran");
        }

        /// A full page of pending events bound to `other.task` shares the completion's correlation id and sorts
        /// ahead of it. With `during`, the completion is taken in between the registration's read and its
        /// commit, and the further look finds it only by reading past the first page. Otherwise it is stored
        /// before the call, and the registration's first read finds it past the page, so the wait is stored
        /// `Completed` in the call's one commit.
        fn look_past_a_page(n: u64, during: bool) {
            let fx = Fx::new(n);
            let (lease, other) = (fx.task(Serves::Goal), fx.task(Serves::Goal));
            let correlation = fx.rig.correlation();
            for index in 0..PageLimit::MAX.get() {
                let bound = fx.event(
                    &format!("bound-{index}"),
                    Some(other.task),
                    Some(correlation),
                );
                assert_eq!(fx.rig.event(bound).task, Some(other.task));
            }
            let (kernel, hooked) = fx.hooked();
            let ahead = fx.holding(IndexEntry::PendingCorrelation(correlation));
            assert_eq!(
                ahead.len(),
                PageLimit::MAX.get(),
                "a full page stands ahead"
            );
            let completion = arrival(&format!("late-{}", fx.n)).with_correlation_id(correlation);
            fx.rig.ports.intake().push(&fx.rig.source, completion);
            // The taker's clock stands past the rig's, so the completion's id sorts after every bound event.
            let ports = fx.rig.ports.worker();
            ports.clock().set(Timestamp::from_millis(START + 1_000));
            let mut wired = ports.ports();
            wired.record_store = NoScan::over(fx.rig.worker_store());
            let taker = Kernel::new(wired, WorkerId::mint(fx.rig.at(), fx.rig.draw()).unwrap());
            let source = fx.rig.source.clone();
            let taken = Arc::new(Mutex::new(vec![]));
            let (mut watch, woken, _) = commit_watch(&fx, &taken);
            let fence = Guard::Fence(lease.task, lease.token);
            let mut first = true;
            hooked.record_commits(move |transaction| {
                watch(transaction);
                if std::mem::take(&mut first) {
                    assert!(
                        transaction.puts().iter().any(|put| {
                            put.key() == Key::Wait(correlation) && put.expect() == Expect::Absent
                        }),
                        "during: {during}: the first commit inserts the requested wait"
                    );
                    assert_eq!(
                        transaction.guards(),
                        std::slice::from_ref(&fence),
                        "during: {during}: the registering commit's one guard is the fence"
                    );
                }
            });
            let stored = taken.clone();
            let take = move || {
                let outcome = taker.intake(&source, 8).unwrap();
                assert_eq!(outcome.stored.len(), 1);
                let paired = outcome.stored.into_iter().map(|id| (id, correlation));
                stored.lock().unwrap().extend(paired);
            };
            if during {
                hooked.before_commit(take);
            } else {
                take();
            }
            let commits = hooked.records().commits();
            let got = kernel.register_wait(&lease, wait_on(correlation, DEADLINE));
            assert_eq!(got, Ok(WaitState::Completed));
            assert_eq!(
                hooked.ran().before_commit,
                usize::from(during),
                "the hook ran inside the registration"
            );
            assert_eq!(
                hooked.records().commits() - commits,
                if during { 2 } else { 1 },
                "the registration's commits"
            );
            assert!(hooked.ran().recorded > 0, "the commit observer ran");
            let [(id, _)] = taken.lock().unwrap()[..] else {
                panic!("the hook stored one completion")
            };
            completed_by(&fx, id, correlation, lease.task);
            let woke = woken.lock().unwrap().clone();
            assert_eq!(
                woke,
                vec![(correlation, TaskState::Running)],
                "the task after the completing commit"
            );
            let left = fx.holding(IndexEntry::PendingCorrelation(correlation));
            assert_eq!(
                left, ahead,
                "the events bound to the other task keep their rows"
            );
        }

        #[track_caller]
        fn left_open(fx: &Fx, correlation: CorrelationId, id: EventId, key: &str) {
            assert_eq!(fx.rig.wait(correlation).state, WaitState::Open, "{key}");
            assert_eq!(fx.rig.event_status(id), EventStatus::Pending, "{key}");
            let pending = fx
                .observer()
                .pending_events_by_correlation(correlation, None, PageLimit::MAX)
                .unwrap();
            let keys: Vec<Key> = pending.iter().map(|row| row.record().key()).collect();
            assert_eq!(keys, vec![Key::Event(id)], "{key}: one pending completion");
            let settled = fx
                .kernel()
                .settle_wait(correlation, Settlement::Completion(id));
            assert_eq!(settled, Ok(SettleOutcome::Settled), "{key}");
        }

        /// Where the further look's settling commit fails, the wait stays stored `Open`: `register_wait`
        /// returns `Open`, a step returns `Ok`, and the host's settlement completes each wait later.
        fn failed_look(n: u64) {
            let fx = Fx::new(n);
            let lease = fx.task(Serves::Goal);
            for registration in [true, false] {
                let (kernel, hooked) = fx.hooked();
                let correlation = fx.rig.correlation();
                let key = if registration { "registration" } else { "step" };
                let taken = Arc::new(Mutex::new(vec![]));
                completions_in_between(&fx, &hooked, &[correlation], key, &taken);
                let records = hooked.records();
                records.kill_after(records.commits() + 1);
                let request = wait_on(correlation, DEADLINE);
                if registration {
                    assert_eq!(kernel.register_wait(&lease, request), Ok(WaitState::Open));
                } else {
                    let step = Step::new(vec![], vec![request], vec![], StepEnd::Continue);
                    assert_eq!(kernel.commit_step(&lease, step), Ok(()));
                }
                assert_eq!(hooked.ran().before_commit, 1, "{key}: the hook ran");
                assert!(records.killed(), "{key}: the look's commit met the kill");
                let [(id, _)] = taken.lock().unwrap()[..] else {
                    panic!("{key}: the hook stored one completion")
                };
                left_open(&fx, correlation, id, key);
            }
        }

        /// A correlation read that fails after the creating commit leaves the wait stored `Open`:
        /// `register_wait` returns `Ok(WaitState::Open)`, `commit_step` returns `Ok(())`, and the host's
        /// settlement completes the wait.
        fn failed_read(n: u64) {
            let fx = Fx::new(n);
            let lease = fx.task(Serves::Goal);
            for registration in [true, false] {
                let (kernel, probe, hooked) = fx.probed(true);
                let correlation = fx.rig.correlation();
                let key = if registration { "registration" } else { "step" };
                let taken = Arc::new(Mutex::new(vec![]));
                completions_in_between(&fx, &hooked, &[correlation], key, &taken);
                let request = wait_on(correlation, DEADLINE);
                if registration {
                    assert_eq!(kernel.register_wait(&lease, request), Ok(WaitState::Open));
                } else {
                    let step = Step::new(vec![], vec![request], vec![], StepEnd::Continue);
                    assert_eq!(kernel.commit_step(&lease, step), Ok(()));
                }
                assert_eq!(hooked.ran().before_commit, 1, "{key}: the hook ran");
                assert_eq!(
                    probe.log().faults,
                    1,
                    "{key}: the look's read met the fault"
                );
                let [(id, _)] = taken.lock().unwrap()[..] else {
                    panic!("{key}: the hook stored one completion")
                };
                left_open(&fx, correlation, id, key);
            }
        }

        /// A peer cancels the task at the further look's commit, so the fence refuses that commit.
        /// `register_wait` returns `Ok(WaitState::Open)` even when the fence refuses the further look's commit.
        /// The completion remains `Pending` and unbound after the peer cancels the wait.
        /// The commit observer records the host's offer even when `settle_wait` returns `Ok(AlreadySettled(Cancelled))`.
        fn look_meets_a_cancel(n: u64) {
            let fx = Fx::new(n);
            let lease = fx.task(Serves::Goal);
            let (kernel, hooked) = fx.hooked();
            let correlation = fx.rig.correlation();
            let (peer, _) = fx.worker();
            let task = lease.task;
            let settled = Arc::new(Mutex::new(None));
            let (row, observer) = (settled.clone(), fx.rig.worker_store());
            // Hooks run last first, so the cancel runs at the look's commit.
            hooked.before_commit(move || {
                assert_eq!(peer.cancel_task(task), Ok(()));
                *row.lock().unwrap() = observer.get(&Key::Wait(correlation)).unwrap();
            });
            let taken = Arc::new(Mutex::new(vec![]));
            watch_commits(&fx, &hooked, &taken);
            completions_in_between(&fx, &hooked, &[correlation], "cancelled", &taken);
            let got = kernel.register_wait(&lease, wait_on(correlation, DEADLINE));
            assert_eq!(got, Ok(WaitState::Open));
            assert_eq!(hooked.ran().before_commit, 2, "both hooks ran");
            assert!(hooked.ran().recorded > 0, "the commit observer ran");
            let wait = fx.observer().get(&Key::Wait(correlation)).unwrap();
            assert_eq!(
                wait,
                *settled.lock().unwrap(),
                "the peer's cancelled wait keeps its row"
            );
            assert_eq!(fx.rig.wait(correlation).state, WaitState::Cancelled);
            let [(id, _)] = taken.lock().unwrap()[..] else {
                panic!("the hook stored one completion")
            };
            let event = fx.rig.event(id);
            assert_eq!((event.status, event.task), (EventStatus::Pending, None));
            let refused = vec![Ok(()), Err(CommitError::Fenced(task))];
            assert_eq!(
                hooked.commit_attempts(),
                refused,
                "the verb's commit, then the look's"
            );
            let before = snapshot(fx.observer());
            let recorded = hooked.ran().recorded;
            let offered = kernel.settle_wait(correlation, Settlement::Completion(id));
            let cancelled = SettleOutcome::AlreadySettled(WaitState::Cancelled);
            assert_eq!(
                offered,
                Ok(cancelled),
                "the host's offer behind the refused look"
            );
            assert_eq!(
                hooked.ran().recorded,
                recorded + 1,
                "the commit observer judged the offer's commit"
            );
            assert_eq!(
                without_event(snapshot(fx.observer()), id),
                without_event(before, id),
                "the offer writes the completion's row alone"
            );
            let event = fx.rig.event(id);
            assert_eq!(
                (event.status, event.task),
                (EventStatus::Handled, Some(task))
            );
        }

        fn without_event(rows: Vec<Versioned>, id: EventId) -> Vec<Versioned> {
            let other = |row: &Versioned| row.record().key() != Key::Event(id);
            rows.into_iter().filter(other).collect()
        }

        /// The peer's timeout at the look's commit causes a conflict on `Key::Wait(correlation)` under a current token.
        /// After the retry, the wait remains `TimedOut` and the completion is bound to `lease.task`.
        /// The lease fence still applies when the retry updates only the event after the wait times out.
        /// The peer's timeout applies one unfenced commit.
        fn look_meets_a_timeout(n: u64, registration: bool) {
            let fx = Fx::new(n);
            let lease = fx.task(Serves::Goal);
            let (kernel, hooked) = fx.hooked();
            let correlation = fx.rig.correlation();
            let key = if registration { "registration" } else { "step" };
            let ((peer, timing), clock) = (fx.hooked(), fx.rig.worker_store());
            let timed_guards = Arc::new(Mutex::new(vec![]));
            let log = timed_guards.clone();
            timing.record_commits(move |transaction| {
                log.lock().unwrap().push(transaction.guards().to_vec());
            });
            let shot = Arc::new(Mutex::new(None));
            let after = shot.clone();
            // Hooks run last first, so the timeout runs at the look's commit.
            hooked.before_commit(move || {
                clock.set(Timestamp::from_millis(DEADLINE));
                let timed = peer.settle_wait(correlation, Settlement::Timeout);
                assert_eq!(timed, Ok(SettleOutcome::Settled), "the peer's timeout");
                *after.lock().unwrap() = Some(snapshot(&clock));
            });
            let taken = Arc::new(Mutex::new(vec![]));
            let (mut watch, _, _) = commit_watch(&fx, &taken);
            let look_guards = Arc::new(Mutex::new(vec![]));
            let kept = look_guards.clone();
            hooked.record_commits(move |transaction| {
                watch(transaction);
                kept.lock().unwrap().push(transaction.guards().to_vec());
            });
            let label = format!("timed-out-{key}");
            completions_in_between(&fx, &hooked, &[correlation], &label, &taken);
            let request = wait_on(correlation, DEADLINE);
            let answer = if registration {
                kernel.register_wait(&lease, request).map(Some)
            } else {
                let step = Step::new(vec![], vec![request], vec![], StepEnd::Continue);
                kernel.commit_step(&lease, step).map(|()| None)
            };
            assert_eq!(hooked.ran().before_commit, 2, "{key}: both hooks ran");
            let timed_out = registration.then_some(WaitState::TimedOut);
            assert_eq!(answer, Ok(timed_out), "{key}: the verb's answer");
            let conflict = Err(CommitError::Conflict(Key::Wait(correlation)));
            let attempts = vec![Ok(()), conflict, Ok(())];
            assert_eq!(hooked.commit_attempts(), attempts, "{key}: the attempts");
            assert_eq!(
                hooked.ran().recorded,
                2,
                "{key}: the observer judged both commits"
            );
            let look_applied = look_guards.lock().unwrap().clone();
            let fence = vec![Guard::Fence(lease.task, lease.token)];
            assert!(
                matches!(&look_applied[..], [_, retry] if *retry == fence),
                "{key}: the look's retry commits the event under the fence alone: {look_applied:?}"
            );
            assert_eq!(fx.rig.wait(correlation).state, WaitState::TimedOut, "{key}");
            let [(id, _)] = taken.lock().unwrap()[..] else {
                panic!("{key}: the hook stored one completion")
            };
            let event = fx.rig.event(id);
            let handled = (EventStatus::Handled, Some(lease.task));
            assert_eq!((event.status, event.task), handled, "{key}: the completion");
            let timed = shot.lock().unwrap().take();
            let timed = timed.unwrap_or_else(|| panic!("{key}: the timeout hook ran"));
            assert_eq!(
                without_event(snapshot(fx.observer()), id),
                without_event(timed, id),
                "{key}: the look's retry writes the completion's row alone"
            );
            let (row, _) = fx.rig.task(lease.task);
            assert_eq!(row.fencing_token, lease.token, "{key}: the lease's token");
            let applied = timed_guards.lock().unwrap().clone();
            assert!(
                one_unfenced(&applied),
                "{key}: the peer's timeout is one commit with no fence: {applied:?}"
            );
        }

        fn one_unfenced(applied: &[Vec<Guard>]) -> bool {
            let fenced = |guard: &Guard| matches!(guard, Guard::Fence(..));
            matches!(applied, [one] if !one.iter().any(fenced))
        }

        /// The peer times out the wait after the registration commits and before the look's first read.
        /// The task retains the lease token and expiry, and the store clock reads at or before `lease.expires_at`.
        /// The look finds the completion beside the `TimedOut` wait, so its first plan commits the event alone.
        /// The look's first attempt succeeds under the lease fence alone, and `register_wait` returns
        /// `Ok(WaitState::TimedOut)`.
        fn timed_out_ahead_of_a_look(n: u64) {
            let fx = Fx::new(n);
            let lease = fx.task(Serves::Goal);
            let (kernel, hooked) = fx.hooked();
            let correlation = fx.rig.correlation();
            let taken = Arc::new(Mutex::new(vec![]));
            completions_in_between(&fx, &hooked, &[correlation], "timed-out-ahead", &taken);
            let ((peer, _), clock) = (fx.worker(), fx.rig.worker_store());
            let shot = Arc::new(Mutex::new(None));
            let after = shot.clone();
            // Read hooks run last first: the empty hook runs at the verb's own read, the timeout at the look's.
            hooked.before_read(move || {
                clock.set(Timestamp::from_millis(DEADLINE));
                let timed = peer.settle_wait(correlation, Settlement::Timeout);
                assert_eq!(timed, Ok(SettleOutcome::Settled), "the peer's timeout");
                *after.lock().unwrap() = Some(snapshot(&clock));
            });
            hooked.before_read(|| {});
            let (mut watch, _, _) = commit_watch(&fx, &taken);
            let look_guards = Arc::new(Mutex::new(vec![]));
            let kept = look_guards.clone();
            hooked.record_commits(move |transaction| {
                watch(transaction);
                kept.lock().unwrap().push(transaction.guards().to_vec());
            });
            let got = kernel.register_wait(&lease, wait_on(correlation, DEADLINE));
            let ran = hooked.ran();
            assert_eq!(
                (ran.before_read, ran.before_commit),
                (2, 1),
                "every hook ran"
            );
            let timed = shot.lock().unwrap().take().expect("the timeout ran");
            assert_eq!(got, Ok(WaitState::TimedOut), "the registration's answer");
            assert_eq!(
                hooked.commit_attempts(),
                vec![Ok(()), Ok(())],
                "the verb's commit, then the look's one attempt"
            );
            let look_applied = look_guards.lock().unwrap().clone();
            let fence = vec![Guard::Fence(lease.task, lease.token)];
            assert!(
                matches!(&look_applied[..], [_, look] if *look == fence),
                "the look's first plan commits the event under the fence alone: {look_applied:?}"
            );
            assert_eq!(fx.rig.wait(correlation).state, WaitState::TimedOut);
            let [(id, _)] = taken.lock().unwrap()[..] else {
                panic!("the hook stored one completion")
            };
            let event = fx.rig.event(id);
            assert_eq!(
                (event.status, event.task),
                (EventStatus::Handled, Some(lease.task))
            );
            assert_eq!(
                without_event(snapshot(fx.observer()), id),
                without_event(timed, id),
                "the look writes the completion's row alone"
            );
            let (row, _) = fx.rig.task(lease.task);
            assert_eq!(
                (row.fencing_token, row.lease_expires_at),
                (lease.token, Some(lease.expires_at)),
                "the task row holds the lease's token and expiry"
            );
            assert!(
                fx.observer().now().unwrap() <= lease.expires_at,
                "the store clock reads at or before the lease's expiry"
            );
        }

        /// A peer renews `lease` at the look's commit, so the look conflicts on `Key::Task(lease.task)` under a
        /// current token.
        /// After the retry, the look settles the wait, and the fence of `lease` is the first guard of that commit.
        /// The task is `Running` with its bit clear, so the retry's one guard is the fence and its commit puts the
        /// renewal's row with the bit set under the renewal's version.
        fn look_meets_a_renewal(n: u64, registration: bool) {
            let fx = Fx::new(n);
            let lease = fx.task(Serves::Goal);
            let (kernel, hooked) = fx.hooked();
            let correlation = fx.rig.correlation();
            let key = if registration { "registration" } else { "step" };
            let ((peer, _), clock) = (fx.worker(), fx.rig.worker_store());
            let renewal = Arc::new(Mutex::new(None));
            let (grant, held) = (renewal.clone(), lease.clone());
            // Hooks run last first, so the renewal runs at the look's commit.
            hooked.before_commit(move || {
                clock.set(Timestamp::from_millis(START + 1));
                let renewed = peer.renew(&held);
                let row = clock.get(&Key::Task(held.task)).unwrap();
                *grant.lock().unwrap() = Some((renewed, row));
            });
            let guards = Arc::new(Mutex::new(vec![]));
            let kept = guards.clone();
            hooked.record_commits(move |transaction| {
                let tasks = transaction
                    .puts()
                    .iter()
                    .filter_map(|put| match put.record() {
                        Record::Task(task) => Some((task.clone(), put.expect())),
                        _ => None,
                    });
                let tasks: Vec<(Task, Expect)> = tasks.collect();
                kept.lock()
                    .unwrap()
                    .push((transaction.guards().to_vec(), tasks));
            });
            let taken = Arc::new(Mutex::new(vec![]));
            let label = format!("renewed-{key}");
            completions_in_between(&fx, &hooked, &[correlation], &label, &taken);
            let request = wait_on(correlation, DEADLINE);
            let answer = if registration {
                kernel.register_wait(&lease, request).map(Some)
            } else {
                let step = Step::new(vec![], vec![request], vec![], StepEnd::Continue);
                kernel.commit_step(&lease, step).map(|()| None)
            };
            assert_eq!(hooked.ran().before_commit, 2, "{key}: both hooks ran");
            let renewal = renewal.lock().unwrap().take();
            let (renewed, renewal_row) =
                renewal.unwrap_or_else(|| panic!("{key}: the renewal hook ran"));
            let renewed =
                renewed.unwrap_or_else(|error| panic!("{key}: the peer's renewal: {error:?}"));
            assert_eq!(renewed.token, lease.token, "{key}: the renewal's token");
            assert!(
                renewed.expires_at > lease.expires_at,
                "{key}: the renewal moved the expiry"
            );
            let completed = registration.then_some(WaitState::Completed);
            assert_eq!(answer, Ok(completed), "{key}: the verb's answer");
            let conflict = Err(CommitError::Conflict(Key::Task(lease.task)));
            let attempts = vec![Ok(()), conflict, Ok(())];
            assert_eq!(hooked.commit_attempts(), attempts, "{key}: the attempts");
            let applied = guards.lock().unwrap().clone();
            let fence = Guard::Fence(lease.task, lease.token);
            assert!(
                matches!(&applied[..], [_, (look, _)] if look.first() == Some(&fence)),
                "{key}: the look's applied commit starts with the fence: {applied:?}"
            );
            assert!(
                matches!(&applied[..], [_, (look, _)] if *look == [fence.clone()]),
                "{key}: the look's applied commit holds the fence alone: {applied:?}"
            );
            let (row, version) = fx.rig.task(lease.task);
            let renewed_row = Expect::Version(version - 1);
            assert!(
                matches!(&applied[..], [_, (_, puts)] if *puts == [(row.clone(), renewed_row)]),
                "{key}: the look's applied commit puts the task's row once, under the renewal's version: {applied:?}"
            );
            let [(id, _)] = taken.lock().unwrap()[..] else {
                panic!("{key}: the hook stored one completion")
            };
            completed_by(&fx, id, correlation, lease.task);
            assert_eq!(
                (row.fencing_token, row.lease_expires_at),
                (lease.token, Some(renewed.expires_at)),
                "{key}: the task row is the renewal's"
            );
            assert_eq!(
                (row.state, row.woken),
                (TaskState::Running, true),
                "{key}: the look set the bit of the running task"
            );
            let renewal_row = renewal_row.unwrap_or_else(|| panic!("{key}: the renewal's row"));
            let at_renewal = renewal_row.version();
            let Record::Task(as_renewed) = renewal_row.into_record() else {
                panic!("{key}: a task under the task's key")
            };
            assert_eq!(
                (as_renewed.lease_expires_at, as_renewed.woken),
                (Some(renewed.expires_at), false),
                "{key}: the renewal's own row holds the moved expiry and a clear bit"
            );
            let set = Task {
                woken: true,
                ..as_renewed
            };
            let put = (set.clone(), Expect::Version(at_renewal));
            assert!(
                matches!(&applied[..], [_, (_, puts)] if *puts == [put.clone()]),
                "{key}: the look puts the renewal's own row with the bit set, under the renewal's version: {applied:?}, want {put:?}"
            );
            assert_eq!(
                (row, version),
                (set, at_renewal + 1),
                "{key}: the stored task is the renewal's own row with the bit set"
            );
        }

        /// After the first completion settles the wait, a second completion arrives either bound to the wait's
        /// task or unbound; it ends `Handled` and bound, with the wait's row unchanged. The park behind the first
        /// completion stores the task `Pending`. With `parks_again` set, the holder's second park stores the task
        /// `Waiting` ahead of both late completions, and each offer leaves the task row at its version.
        fn late_after_completion(n: u64, parks_again: bool) {
            let fx = Fx::new(n);
            let lease = fx.task(Serves::Goal);
            let correlation = fx.rig.correlation();
            let registered = fx
                .kernel()
                .register_wait(&lease, wait_on(correlation, DEADLINE));
            assert_eq!(registered, Ok(WaitState::Open));
            let offer = |event| {
                fx.kernel()
                    .settle_wait(correlation, Settlement::Completion(event))
            };
            let first = fx.event("first", None, Some(correlation));
            assert_eq!(offer(first), Ok(SettleOutcome::Settled));
            let wait = fx.rig.row(&Key::Wait(correlation));
            let parked = fx.rig.correlation();
            let waits = vec![wait_on(parked, DEADLINE + 50)];
            let park = Step::new(vec![], waits, vec![], StepEnd::Park);
            assert_eq!(fx.kernel().commit_step(&lease, park), Ok(()));
            assert_eq!(fx.rig.wait(parked).state, WaitState::Open);
            // The first completion settled a wait of the running task, so the park stores the task `Pending`.
            assert_eq!(fx.rig.task(lease.task).0.state, TaskState::Pending);
            if parks_again {
                park_again(&fx, lease.task);
            }
            let parked = fx.rig.task(lease.task);
            for (key, bound) in [("bound", Some(lease.task)), ("unbound", None)] {
                let late = fx.event(key, bound, Some(correlation));
                let event = fx.rig.event(late);
                assert_eq!(
                    (event.status, event.task),
                    (EventStatus::Pending, bound),
                    "{key}"
                );
                let before = without(snapshot(fx.observer()), &Key::Event(late));
                let completed = SettleOutcome::AlreadySettled(WaitState::Completed);
                assert_eq!(offer(late), Ok(completed), "{key}");
                let event = fx.rig.event(late);
                let handled = (EventStatus::Handled, Some(lease.task));
                assert_eq!((event.status, event.task), handled, "{key}");
                let after = without(snapshot(fx.observer()), &Key::Event(late));
                assert_eq!(
                    after, before,
                    "{key}: the offer writes the late event alone"
                );
                assert_eq!(
                    fx.rig.row(&Key::Wait(correlation)),
                    wait,
                    "{key}: the wait's row"
                );
                assert_eq!(
                    fx.rig.task(lease.task),
                    parked,
                    "{key}: a late completion of a completed wait leaves the parked task's row"
                );
            }
        }

        /// A `Continue` step handles a pending completion for an already `Completed` wait and preserves the
        /// wait row. A `Continue` step that creates a wait `Completed` from an earlier completion handles a
        /// later completion with the same correlation id. A `Continue` step that names a new correlation id
        /// twice and lists the unbound completion that its wait takes stores the wait `Completed` once and the
        /// completion `Handled` and bound. A `Park` step handles a pending completion for a timed-out wait and
        /// stores the task `Pending`, since waits of the running task settled before it.
        fn steps_beside_settled(n: u64) {
            let fx = Fx::new(n);
            let lease = fx.task(Serves::Goal);
            let stored = fx.rig.correlation();
            let request = wait_on(stored, DEADLINE);
            let registered = fx.kernel().register_wait(&lease, request.clone());
            assert_eq!(registered, Ok(WaitState::Open));
            let first = fx.event("first", None, Some(stored));
            let offered = fx
                .kernel()
                .settle_wait(stored, Settlement::Completion(first));
            assert_eq!(offered, Ok(SettleOutcome::Settled));
            let wait = fx.rig.row(&Key::Wait(stored));
            let second = fx.event("second", Some(lease.task), Some(stored));
            let step = Step::new(vec![second], vec![request], vec![], StepEnd::Continue);
            let (kernel, probe, _) = fx.probed(false);
            assert_eq!(kernel.commit_step(&lease, step), Ok(()));
            let reads = probe.gets_of(&Key::Wait(stored));
            assert_eq!(reads, 1, "a wait the step read settled is read once");
            assert_eq!(fx.rig.event_status(second), EventStatus::Handled);
            assert_eq!(
                fx.rig.row(&Key::Wait(stored)),
                wait,
                "the wait keeps its row"
            );
            let born = fx.rig.correlation();
            let earlier = fx.event("earlier", Some(lease.task), Some(born));
            let listed = fx.event("listed", Some(lease.task), Some(born));
            assert!(earlier < listed, "the wait takes the earlier completion");
            let waits = vec![wait_on(born, DEADLINE)];
            let step = Step::new(vec![listed], waits, vec![], StepEnd::Continue);
            assert_eq!(fx.kernel().commit_step(&lease, step), Ok(()));
            assert_eq!(fx.rig.wait(born).state, WaitState::Completed);
            for event in [earlier, listed] {
                assert_eq!(fx.rig.event_status(event), EventStatus::Handled);
            }
            let taken = fx.rig.correlation();
            let only = fx.event("only", None, Some(taken));
            let twice = vec![wait_on(taken, DEADLINE), wait_on(taken, DEADLINE)];
            let step = Step::new(vec![only], twice, vec![], StepEnd::Continue);
            assert_eq!(fx.kernel().commit_step(&lease, step), Ok(()));
            completed_by(&fx, only, taken, lease.task);
            let timed = fx.rig.correlation();
            let registered = fx.kernel().register_wait(&lease, wait_on(timed, DEADLINE));
            assert_eq!(registered, Ok(WaitState::Open));
            let pending = fx.event("timed", Some(lease.task), Some(timed));
            fx.time_out(timed);
            let witness = fx.rig.correlation();
            let waits = vec![wait_on(witness, DEADLINE + 50)];
            let park = Step::new(vec![pending], waits, vec![], StepEnd::Park);
            assert_eq!(fx.kernel().commit_step(&lease, park), Ok(()));
            assert_eq!(fx.rig.event_status(pending), EventStatus::Handled);
            assert_eq!(fx.rig.wait(timed).state, WaitState::TimedOut);
            assert_eq!(fx.rig.wait(witness).state, WaitState::Open);
            // The settlements of `stored` and `timed` landed while the task ran, so the park stores it `Pending`.
            assert_eq!(fx.rig.task(lease.task).0.state, TaskState::Pending);
        }

        /// Repeat registration of an `Open` wait is read-only even when a completion is pending, and a step that
        /// names that stored wait reads no pending completion and leaves the wait's row as stored.
        fn repeat_takes_no_look(n: u64) {
            let fx = Fx::new(n);
            let lease = fx.task(Serves::Goal);
            let correlation = fx.rig.correlation();
            let request = wait_on(correlation, DEADLINE);
            let registered = fx.kernel().register_wait(&lease, request.clone());
            assert_eq!(registered, Ok(WaitState::Open));
            let completion = fx.event("after", None, Some(correlation));
            let (kernel, probe, hooked) = fx.probed(false);
            let (before, commits) = (snapshot(fx.observer()), hooked.records().commits());
            let repeated = kernel.register_wait(&lease, request.clone());
            assert_eq!(repeated, Ok(WaitState::Open));
            assert_eq!(snapshot(fx.observer()), before, "the repeat writes nothing");
            assert_eq!(hooked.records().commits(), commits);
            assert_eq!(probe.log().correlation_reads, 0, "the repeat takes no look");
            assert_eq!(fx.rig.event_status(completion), EventStatus::Pending);
            let wait = fx.rig.row(&Key::Wait(correlation));
            let naming = Step::new(vec![], vec![request], vec![], StepEnd::Continue);
            assert_eq!(kernel.commit_step(&lease, naming), Ok(()));
            let reads = probe.log().correlation_reads;
            assert_eq!(reads, 0, "a step that finds its wait stored takes no look");
            assert_eq!(fx.rig.row(&Key::Wait(correlation)), wait);
            assert_eq!(fx.rig.event_status(completion), EventStatus::Pending);
        }

        /// `commit_step` returns `KernelError::IllegalTransition` for a finish that lists a completion bound to
        /// the finisher while another task holds the correlated wait `Open`; once a timeout settles that wait,
        /// or with `cancel` a cancel of its task, the same finish commits and marks the completion handled.
        fn finish_beside_other_tasks_wait(n: u64, cancel: bool) {
            let fx = Fx::new(n);
            let (finisher, owner) = (fx.task(Serves::Goal), fx.task(Serves::Goal));
            let correlation = fx.rig.correlation();
            let registered = fx
                .kernel()
                .register_wait(&owner, wait_on(correlation, DEADLINE));
            assert_eq!(registered, Ok(WaitState::Open));
            let event = fx.event("theirs", Some(finisher.task), Some(correlation));
            let commit = || {
                fx.kernel()
                    .commit_step(&finisher, finish(vec![event], vec![]))
            };
            fx.refused(KernelError::IllegalTransition, commit);
            if cancel {
                assert_eq!(fx.kernel().cancel_task(owner.task), Ok(()));
                assert_eq!(fx.rig.wait(correlation).state, WaitState::Cancelled);
            } else {
                fx.time_out(correlation);
            }
            assert_eq!(fx.rig.event_status(event), EventStatus::Pending);
            assert_eq!(commit(), Ok(()));
            assert_eq!(fx.rig.task(finisher.task).0.state, TaskState::Done);
            assert_eq!(fx.rig.event_status(event), EventStatus::Handled);
        }

        /// A peer times out the named wait after `commit_step` reads it as `Open`; the same call marks the
        /// bound completion handled.
        fn stale_named_wait(n: u64) {
            let fx = Fx::new(n);
            let lease = fx.task(Serves::Goal);
            let correlation = fx.rig.correlation();
            let request = wait_on(correlation, DEADLINE);
            let registered = fx.kernel().register_wait(&lease, request.clone());
            assert_eq!(registered, Ok(WaitState::Open));
            let event = fx.event("stale", Some(lease.task), Some(correlation));
            fx.observer().set(Timestamp::from_millis(DEADLINE));
            let (kernel, hooked) = fx.hooked();
            let (peer, _) = fx.worker();
            hooked.after_get(Key::Wait(correlation), move || {
                let settled = peer.settle_wait(correlation, Settlement::Timeout);
                assert_eq!(settled, Ok(SettleOutcome::Settled));
            });
            let step = Step::new(vec![event], vec![request], vec![], StepEnd::Continue);
            assert_eq!(kernel.commit_step(&lease, step), Ok(()));
            assert_eq!(
                hooked.ran().after_get,
                1,
                "the timeout landed inside the step"
            );
            assert_eq!(fx.rig.event_status(event), EventStatus::Handled);
            assert_eq!(fx.rig.wait(correlation).state, WaitState::TimedOut);
        }

        /// A completion becomes `Handled` only after its correlated wait settles. The settled wait accepts a
        /// late completion with the same correlation.
        #[test]
        fn completion_leaves_pending_only_beside_its_settled_wait() {
            let (n, mut stream) = seeded(ONCE);
            refused_beside_no_settled_wait(&mut stream, n);
            completion_beside_planned_wait(n);
            born_completed(n);
            for stored in [false, true] {
                park_beside_born_completed(n, stored);
            }
            bound_at_the_limit(n);
            let legacy = DeliveredBy::Connection(ConnectionId::new("legacy").unwrap());
            for origin in [DeliveredBy::Unrecorded, legacy] {
                binders_keep_the_origin(n, &origin);
            }
            for cancel in [false, true] {
                finish_beside_other_tasks_wait(n, cancel);
            }
            stale_named_wait(n);
            let cancel_first = stream.chance();
            for cancel in [cancel_first, !cancel_first] {
                late_completion(n, cancel, false);
            }
            late_completion(n, false, true);
            for parks_again in [false, true] {
                late_after_completion(n, parks_again);
            }
            steps_beside_settled(n);
            foreign_offers(n);
            repeat_takes_no_look(n);
            further_look(n);
            failed_look(n);
            failed_read(n);
            look_meets_a_cancel(n);
            for registration in [true, false] {
                look_meets_a_timeout(n, registration);
                look_meets_a_renewal(n, registration);
            }
            timed_out_ahead_of_a_look(n);
            for during in [true, false] {
                look_past_a_page(n, during);
            }
        }

        const STALE_WOKEN: &str =
            "acceptance::p3::a_step_reloads_a_named_wait_that_times_out_beside_a_set_bit";

        /// A peer times out the wait a continuing step names, in the hook after the step's first read of that
        /// wait, with `woken` already true. The timeout checks the task's version and preserves the task row, and
        /// the step reloads the named wait and finds it `TimedOut`.
        #[test]
        fn a_step_reloads_a_named_wait_that_times_out_beside_a_set_bit() {
            let seed = tod_seed();
            let n = Stream::new(seed, STALE_WOKEN).between(0, u64::from(u32::MAX));
            let run = format!("{STALE_WOKEN} at TOD_SEED={seed}");
            let fx = Fx::new(n);
            let lease = fx.task(Serves::Goal);
            let (earlier, correlation) = (fx.rig.correlation(), fx.rig.correlation());
            for registered in [earlier, correlation] {
                let request = wait_on(registered, DEADLINE);
                let state = fx.kernel().register_wait(&lease, request);
                assert_eq!(state, Ok(WaitState::Open), "{run}");
            }
            fx.time_out(earlier);
            let set = fx.rig.task(lease.task);
            assert!(set.0.woken, "{run}: the bit is set at the step's read");
            let event = fx.event("stale-woken", Some(lease.task), Some(correlation));
            let (kernel, hooked) = fx.hooked();
            let (peer, _) = fx.worker();
            hooked.after_get(Key::Wait(correlation), move || {
                let settled = peer.settle_wait(correlation, Settlement::Timeout);
                assert_eq!(settled, Ok(SettleOutcome::Settled), "the peer's timeout");
            });
            let request = wait_on(correlation, DEADLINE);
            let step = Step::new(vec![event], vec![request], vec![], StepEnd::Continue);
            assert_eq!(kernel.commit_step(&lease, step), Ok(()), "{run}: the step");
            assert_eq!(
                hooked.ran().after_get,
                1,
                "{run}: the timeout landed inside the step"
            );
            assert_eq!(
                hooked.commit_attempts(),
                [Ok(())],
                "{run}: the timeout beside the set bit moves no task row, so the step's one plan reloads the wait"
            );
            let (task, wait) = (Key::Task(lease.task), Key::Wait(correlation));
            assert_eq!(
                hooked.reads(&task),
                1,
                "{run}: each plan of the step starts with one read of the task's row, and the step ran one plan"
            );
            assert_eq!(
                hooked.gets(),
                [task, wait.clone(), Key::Event(event), wait],
                "{run}: the one plan reads the named wait, then the event, then the wait again"
            );
            assert_eq!(fx.rig.event_status(event), EventStatus::Handled, "{run}");
            assert_eq!(fx.rig.wait(correlation).state, WaitState::TimedOut, "{run}");
            let stepped = fx.rig.task(lease.task).0;
            assert_eq!(
                (stepped.state, stepped.woken),
                (TaskState::Running, true),
                "{run}"
            );
        }

        /// `ClaimAt` selects when the successor claims the task during `register_wait` or `commit_step`.
        #[derive(Debug, Clone, Copy)]
        enum ClaimAt {
            /// The successor claims the task after the further look's reads and before its commit attempt.
            LookCommit,
            /// The successor claims the task after the verb's own commit and before the further look's reads.
            AheadOfReads,
        }

        /// `Stale` selects the call whose further look attempts to commit after the claim.
        #[derive(Debug, Clone, Copy)]
        enum Stale {
            Registration,
            Step,
            /// The `Park` step names two new waits, and the claiming worker parks the task again after its claim.
            Park,
        }

        /// `Claimant` determines whether the stale kernel shares the claimer's `WorkerId`.
        #[derive(Debug, Clone, Copy)]
        enum Claimant {
            Successor,
            /// The lease's holder claims again, and the stale kernel runs under the holder's worker id.
            Holder,
        }

        /// The verb answers from its own commit, and the store keeps the claim's snapshot after each refused look.
        fn look_under_lost_lease(n: u64, verb: Stale, at: ClaimAt, who: Claimant) {
            let fx = Fx::new(n);
            let key = format!("{verb:?}-{at:?}-{who:?}");
            let worker = WorkerId::mint(fx.rig.at(), fx.rig.draw()).unwrap();
            let (ports, _) = fx.rig.worker_ports();
            let claimer = Kernel::new(ports, worker);
            let (lease, kernel, hooked) = match who {
                Claimant::Successor => {
                    let lease = fx.task(Serves::Goal);
                    let (kernel, hooked) = fx.hooked();
                    (lease, kernel, hooked)
                }
                Claimant::Holder => {
                    let id = TaskId::mint(fx.rig.at(), fx.rig.draw()).unwrap();
                    let row = Task::new(id, Serves::Goal, fx.rig.scope, fx.home(), fx.rig.at());
                    fx.rig.put(Record::Task(row));
                    let lease = claimer.claim(id).expect("the holder's first claim");
                    let hooked = Hooked::over(fx.rig.worker_store());
                    let (mut ports, _) = fx.rig.worker_ports();
                    ports.record_store = hooked.clone();
                    (lease, Kernel::new(ports, worker), hooked)
                }
            };
            let (then, waits) = match verb {
                Stale::Registration => (None, 1),
                Stale::Step => (Some(StepEnd::Continue), 1),
                Stale::Park => (Some(StepEnd::Park), 2),
            };
            let parks = then == Some(StepEnd::Park);
            let correlations: Vec<CorrelationId> =
                (0..waits).map(|_| fx.rig.correlation()).collect();
            let claimed = Arc::new(Mutex::new(None));
            let (grant, store, task) = (claimed.clone(), fx.rig.worker_store(), lease.task);
            let past = Timestamp::from_millis(lease.expires_at.as_millis() + 1);
            let claim = move || {
                store.set(past);
                let granted = claimer
                    .claim(task)
                    .expect("the claiming worker claims the task");
                if parks {
                    let park = Step::new(vec![], vec![], vec![], StepEnd::Park);
                    let parked = claimer.commit_step(&granted, park);
                    assert_eq!(parked, Ok(()), "the claiming worker parks the task");
                }
                *grant.lock().unwrap() = Some((granted, snapshot(&store)));
            };
            let mut ahead = match at {
                // `Hooked::commit` pops the last-queued hook first: this claim runs at the look's commit.
                ClaimAt::LookCommit => {
                    hooked.before_commit(claim);
                    None
                }
                ClaimAt::AheadOfReads => Some(claim),
            };
            let guards = Arc::new(Mutex::new(vec![]));
            let kept = guards.clone();
            hooked.record_commits(move |transaction| {
                kept.lock().unwrap().push(transaction.guards().to_vec());
                if let Some(claim) = ahead.take() {
                    claim();
                }
            });
            let taken = Arc::new(Mutex::new(vec![]));
            completions_in_between(&fx, &hooked, &correlations, &key, &taken);
            let mut requests = correlations
                .iter()
                .map(|&correlation| wait_on(correlation, past.as_millis() + 50));
            let answer = match then {
                Some(then) => {
                    let step = Step::new(vec![], requests.collect(), vec![], then);
                    kernel.commit_step(&lease, step).map(|()| None)
                }
                None => {
                    let request = requests.next().expect("a registration names one wait");
                    kernel.register_wait(&lease, request).map(Some)
                }
            };
            let hooks = match at {
                ClaimAt::LookCommit => 2,
                ClaimAt::AheadOfReads => 1,
            };
            assert_eq!(hooked.ran().before_commit, hooks, "{key}: every hook ran");
            let claimed = claimed.lock().unwrap().take();
            let (granted, handed) = claimed.unwrap_or_else(|| panic!("{key}: the claim ran"));
            assert_ne!(
                granted.token, lease.token,
                "{key}: the claim raised the token"
            );
            let open = then.is_none().then_some(WaitState::Open);
            assert_eq!(
                answer,
                Ok(open),
                "{key}: the verb answers from its own commit"
            );
            let mut attempts = vec![Ok(())];
            attempts.extend((0..waits).map(|_| Err(CommitError::Fenced(task))));
            assert_eq!(hooked.commit_attempts(), attempts, "{key}: the attempts");
            let applied = guards.lock().unwrap().clone();
            let fence = Guard::Fence(task, lease.token);
            assert!(
                matches!(&applied[..], [own] if own.contains(&fence)),
                "{key}: one applied commit, the verb's own, which holds the fence: {applied:?}"
            );
            assert_eq!(
                snapshot(fx.observer()),
                handed,
                "{key}: the look writes nothing"
            );
            let taken = taken.lock().unwrap().clone();
            assert_eq!(taken.len(), waits, "{key}: one completion of each wait");
            assert_eq!(
                hooked.reads(&Key::Task(task)),
                1 + waits,
                "{key}: the task reads of the verb and each look"
            );
            for &(id, correlation) in &taken {
                assert_eq!(fx.rig.wait(correlation).state, WaitState::Open, "{key}");
                assert_eq!(
                    hooked.reads(&Key::Event(id)),
                    1,
                    "{key}: the look's read of its completion"
                );
                let event = fx.rig.event(id);
                let unbound = (EventStatus::Pending, None);
                assert_eq!((event.status, event.task), unbound, "{key}: the completion");
            }
            let (row, _) = fx.rig.task(task);
            assert_eq!(
                (row.lease_holder, row.fencing_token, row.lease_expires_at),
                (Some(worker), granted.token, Some(granted.expires_at)),
                "{key}: the task row is the claim's"
            );
            for &(id, correlation) in &taken {
                host_settles_unfenced(&fx, correlation, id, SettleOutcome::Settled, &key);
                completed_by(&fx, id, correlation, task);
            }
            let woken = if parks {
                TaskState::Pending
            } else {
                TaskState::Running
            };
            let (row, _) = fx.rig.task(task);
            assert_eq!(row.state, woken, "{key}: the task after the host settles");
        }

        /// The host's `settle_wait` returns `want` after one unfenced commit.
        fn host_settles_unfenced(
            fx: &Fx,
            correlation: CorrelationId,
            id: EventId,
            want: SettleOutcome,
            key: &str,
        ) {
            let (host, watched) = fx.hooked();
            let settling = Arc::new(Mutex::new(vec![]));
            let log = settling.clone();
            watched.record_commits(move |transaction| {
                log.lock().unwrap().push(transaction.guards().to_vec());
            });
            let offered = host.settle_wait(correlation, Settlement::Completion(id));
            assert_eq!(offered, Ok(want), "{key}: the host's settlement");
            let applied = settling.lock().unwrap().clone();
            assert!(
                one_unfenced(&applied),
                "{key}: the host's settlement is one commit with no fence: {applied:?}"
            );
        }

        /// After the look reads pending events, the peer settles the wait with the completion captured by
        /// `completions_in_between` and claims `lease.task`.
        /// After the peer claims `lease.task`, the look returns the stored `WaitState::Completed`; the verb makes the sole commit attempt.
        fn settled_ahead_of_a_stale_look(n: u64) {
            let fx = Fx::new(n);
            let lease = fx.task(Serves::Goal);
            let (kernel, hooked) = fx.hooked();
            let correlation = fx.rig.correlation();
            let taken = Arc::new(Mutex::new(vec![]));
            completions_in_between(&fx, &hooked, &[correlation], "settled-ahead", &taken);
            let ((peer, _), store) = (fx.worker(), fx.rig.worker_store());
            let (held, task) = (taken, lease.task);
            let past = Timestamp::from_millis(lease.expires_at.as_millis() + 1);
            let claimed = Arc::new(Mutex::new(None));
            let grant = claimed.clone();
            // Read hooks run last first: the empty hook runs at the verb's own read, this one at the look's.
            hooked.after_read(move || {
                let [(id, _)] = held.lock().unwrap()[..] else {
                    panic!("the hook stored one completion")
                };
                let settled = peer.settle_wait(correlation, Settlement::Completion(id));
                assert_eq!(settled, Ok(SettleOutcome::Settled), "the peer's settlement");
                store.set(past);
                let granted = peer.claim(task).expect("the peer claims the task");
                *grant.lock().unwrap() = Some((granted, snapshot(&store), id));
            });
            hooked.after_read(|| {});
            let request = wait_on(correlation, past.as_millis() + 50);
            let got = kernel.register_wait(&lease, request);
            assert_eq!(hooked.ran().after_read, 2, "both read hooks ran");
            let claimed = claimed.lock().unwrap().take();
            let (granted, handed, id) = claimed.expect("the claim ran");
            assert!(
                granted.token.get() > lease.token.get(),
                "the claim raised the token"
            );
            assert_eq!(
                got,
                Ok(WaitState::Completed),
                "the look answers the stored state"
            );
            assert_eq!(
                hooked.commit_attempts(),
                vec![Ok(())],
                "the verb's own commit alone"
            );
            assert_eq!(
                snapshot(fx.observer()),
                handed,
                "the look leaves the claim's rows"
            );
            completed_by(&fx, id, correlation, task);
        }

        /// Before the look's first read, a peer cancels `lease.task`, and the look finds the completion beside the
        /// `Cancelled` wait.
        /// The fence rejects the look's commit, and `register_wait` returns `Ok(WaitState::Open)`.
        /// The host's offer then returns `AlreadySettled(Cancelled)` after one unfenced commit.
        fn cancelled_ahead_of_a_stale_look(n: u64) {
            let fx = Fx::new(n);
            let lease = fx.task(Serves::Goal);
            let (kernel, hooked) = fx.hooked();
            let correlation = fx.rig.correlation();
            let key = "cancelled-ahead";
            let taken = Arc::new(Mutex::new(vec![]));
            completions_in_between(&fx, &hooked, &[correlation], key, &taken);
            let ((peer, _), store, task) = (fx.worker(), fx.rig.worker_store(), lease.task);
            let cancelled = Arc::new(Mutex::new(None));
            let shot = cancelled.clone();
            // Read hooks run last first: the empty hook runs at the verb's own read, the cancel at the look's.
            hooked.before_read(move || {
                assert_eq!(peer.cancel_task(task), Ok(()), "the peer's cancel");
                *shot.lock().unwrap() = Some(snapshot(&store));
            });
            hooked.before_read(|| {});
            let got = kernel.register_wait(&lease, wait_on(correlation, DEADLINE));
            let ran = hooked.ran();
            assert_eq!(
                (ran.before_read, ran.before_commit),
                (2, 1),
                "every hook ran"
            );
            let handed = cancelled.lock().unwrap().take().expect("the cancel ran");
            assert_eq!(got, Ok(WaitState::Open), "the registration's answer");
            let attempts = vec![Ok(()), Err(CommitError::Fenced(task))];
            assert_eq!(
                hooked.commit_attempts(),
                attempts,
                "the verb's commit, then the look's"
            );
            assert_eq!(snapshot(fx.observer()), handed, "the look writes nothing");
            assert_eq!(fx.rig.wait(correlation).state, WaitState::Cancelled);
            let [(id, _)] = taken.lock().unwrap()[..] else {
                panic!("the hook stored one completion")
            };
            let event = fx.rig.event(id);
            assert_eq!((event.status, event.task), (EventStatus::Pending, None));
            let settled = SettleOutcome::AlreadySettled(WaitState::Cancelled);
            host_settles_unfenced(&fx, correlation, id, settled, key);
            let event = fx.rig.event(id);
            assert_eq!(
                (event.status, event.task),
                (EventStatus::Handled, Some(task))
            );
            assert_eq!(
                without_event(snapshot(fx.observer()), id),
                without_event(handed, id),
                "the offer writes the completion's row alone"
            );
        }

        /// If another worker claims the task before the look's reads or at its commit, the look preserves the stored
        /// state for both steps and registrations.
        /// If the peer settles the wait and then claims the task after the registration look's read, the look preserves the peer's stored state.
        /// A second claim by the lease's holder also fences the registration look.
        /// The registration look preserves a cancellation that occurs before the look's first read.
        #[test]
        fn a_look_under_a_lost_lease_writes_nothing() {
            let n = Stream::new(tod_seed(), LOST).between(0, u64::from(u32::MAX));
            for at in [ClaimAt::LookCommit, ClaimAt::AheadOfReads] {
                for verb in [Stale::Step, Stale::Registration, Stale::Park] {
                    look_under_lost_lease(n, verb, at, Claimant::Successor);
                }
                look_under_lost_lease(n, Stale::Registration, at, Claimant::Holder);
            }
            settled_ahead_of_a_stale_look(n);
            cancelled_ahead_of_a_stale_look(n);
        }

        /// What a run called ahead of its step, named again in the step as that step's continuation.
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        enum Ahead {
            Wait,
            SettledWait,
            Effect,
        }

        /// The ahead call of `ahead` under `lease` through `kernel`, and the step on `event` that names it.
        fn ahead_then_step(
            fx: &Fx,
            kernel: &Kernel,
            lease: &Lease,
            ahead: Ahead,
            event: EventId,
            correlation: CorrelationId,
        ) -> Step {
            let effect = fx.effect("comment", "the work the event asks for");
            if ahead == Ahead::Effect {
                let operation = fx.operation_id(lease.task, Serves::Goal, "comment");
                assert_eq!(kernel.request_effect(lease, effect.clone()), Ok(operation));
                return proceed(vec![event], vec![effect]);
            }
            let request = wait_on(correlation, DEADLINE);
            assert_eq!(
                kernel.register_wait(lease, request.clone()),
                Ok(WaitState::Open)
            );
            if ahead == Ahead::SettledWait {
                fx.time_out(correlation);
            }
            Step::new(vec![event], vec![request], vec![], StepEnd::Continue)
        }

        /// A bare `Continue` mark is refused, before the ahead call and after it; after the ahead call, the same
        /// mark with that request named commits, also where the wait settled in between. A bare mark on an absent
        /// event is `NotFound` and one on another task's event is `WrongTask`. A continuing step with no mark
        /// needs no continuation and commits.
        fn named_ahead(n: u64, ahead: Ahead) {
            let fx = Fx::new(n);
            let lease = fx.task(Serves::Goal);
            let event = fx.event("mark", Some(lease.task), None);
            let bare = || {
                fx.kernel()
                    .commit_step(&lease, proceed(vec![event], vec![]))
            };
            fx.refused(KernelError::IllegalTransition, bare);
            let missing = EventId::mint(fx.rig.at(), fx.rig.draw()).unwrap();
            let marking = |event| {
                fx.kernel()
                    .commit_step(&lease, proceed(vec![event], vec![]))
            };
            let absent = KernelError::NotFound(Key::Event(missing));
            fx.refused(absent, || marking(missing));
            let other = fx.task(Serves::Goal);
            let theirs = fx.event("theirs", Some(other.task), None);
            fx.refused(KernelError::WrongTask, || marking(theirs));
            let unmarked = proceed(vec![], vec![]);
            assert_eq!(fx.kernel().commit_step(&lease, unmarked), Ok(()));
            let correlation = fx.rig.correlation();
            let step = ahead_then_step(&fx, fx.kernel(), &lease, ahead, event, correlation);
            // The stored wait or intent continues the event only where the step names it.
            fx.refused(KernelError::IllegalTransition, bare);
            assert_eq!(fx.kernel().commit_step(&lease, step), Ok(()), "{ahead:?}");
            assert_eq!(fx.rig.event_status(event), EventStatus::Handled);
            assert_eq!(
                fx.rig.event(event).delivered_by,
                stamp(),
                "the step keeps the stamp"
            );
        }

        /// A step that names another task's wait is refused, and so is a registration of that wait by it. The
        /// same step beside an intent commits, and the first applied commit that marks its event handled holds
        /// the `Intended` operation; the wait's own task commits the like step.
        fn another_tasks_wait(n: u64) {
            let fx = Fx::new(n);
            let (lease, owner) = (fx.task(Serves::Goal), fx.task(Serves::Goal));
            let correlation = fx.rig.correlation();
            let request = wait_on(correlation, DEADLINE);
            assert_eq!(
                fx.kernel().register_wait(&owner, request.clone()),
                Ok(WaitState::Open)
            );
            let step = |task: TaskId, key: &str| {
                let event = fx.event(key, Some(task), None);
                (
                    event,
                    Step::new(
                        vec![event],
                        vec![request.clone()],
                        vec![],
                        StepEnd::Continue,
                    ),
                )
            };
            let (theirs, borrowed) = step(lease.task, "borrowed");
            let commit = || fx.kernel().commit_step(&lease, borrowed.clone());
            fx.refused(KernelError::IllegalTransition, commit);
            let repeat = || fx.kernel().register_wait(&lease, request.clone());
            fx.refused(KernelError::WrongTask, repeat);
            assert_eq!(fx.rig.event_status(theirs), EventStatus::Pending);
            let wait = fx.rig.row(&Key::Wait(correlation));
            let operation = fx.operation_id(lease.task, Serves::Goal, "comment");
            let absent = fx.observer().get(&Key::Operation(operation));
            assert_eq!(
                absent,
                Ok(None),
                "the continuation is unstored before the step"
            );
            let effects = vec![fx.effect("comment", "the continuation")];
            let beside = Step::new(
                vec![theirs],
                vec![request.clone()],
                effects,
                StepEnd::Continue,
            );
            let (kernel, hooked) = fx.hooked();
            let commits = applied(&hooked);
            assert_eq!(kernel.commit_step(&lease, beside), Ok(()));
            let commits = commits.lock().unwrap();
            let marking = commits.iter().find(|commit| {
                commit.puts().iter().any(|put| {
                    matches!(put.record(), Record::Event(event)
                        if event.id == theirs && event.status == EventStatus::Handled)
                })
            });
            let Some(marking) = marking else {
                panic!("no applied commit marks the event handled")
            };
            let continued = marking.puts().iter().any(|put| {
                matches!(put.record(), Record::Operation(stored)
                    if stored.id == operation
                        && stored.state == OperationState::Intended
                        && stored.task == lease.task)
            });
            assert!(
                continued,
                "the commit that marks the event stores its continuation"
            );
            assert_eq!(fx.rig.event_status(theirs), EventStatus::Handled);
            let stored = fx.observer().get(&Key::Operation(operation)).unwrap();
            let Some(Record::Operation(stored)) = stored.map(Versioned::into_record) else {
                panic!("the step stores its continuation")
            };
            assert_eq!(
                (stored.state, stored.task),
                (OperationState::Intended, lease.task),
                "the step stores its continuation under the marking task"
            );
            let kept = fx.rig.row(&Key::Wait(correlation));
            assert_eq!(kept, wait, "the other task's wait keeps its row");
            let (own, step) = step(owner.task, "own");
            assert_eq!(fx.kernel().commit_step(&owner, step), Ok(()));
            assert_eq!(fx.rig.event_status(own), EventStatus::Handled);
        }

        /// The first worker's handle is killed after its ahead call commits, so its step stores nothing. After
        /// its lease expires a successor repeats the ahead call and the step, and the task holds one
        /// continuation.
        fn killed_between(n: u64, ahead: Ahead) {
            let fx = Fx::new(n);
            let task = TaskId::mint(fx.rig.at(), fx.rig.draw()).unwrap();
            let held = Task::new(task, Serves::Goal, fx.rig.scope, fx.home(), fx.rig.at());
            fx.rig.put(Record::Task(held));
            let event = fx.event("killed", Some(task), None);
            let correlation = fx.rig.correlation();
            let (first, first_store) = fx.worker();
            let lease = first.claim(task).unwrap();
            // The kill counts the handle's commits since it was made, its claim among them.
            let records = first_store.records();
            records.kill_after(records.commits() + 1);
            let step = ahead_then_step(&fx, &first, &lease, ahead, event, correlation);
            assert_eq!(
                first.commit_step(&lease, step),
                Err(KernelError::Unavailable)
            );
            assert!(
                first_store.records().killed(),
                "the kill fired at the step's commit"
            );
            assert_eq!(fx.rig.event_status(event), EventStatus::Pending);
            fx.observer()
                .set(Timestamp::from_millis(lease.expires_at.as_millis() + 1));
            let (next, _) = fx.worker();
            let taken = next.claim(task).unwrap();
            let request = wait_on(correlation, DEADLINE);
            let step = match ahead {
                Ahead::Effect => ahead_then_step(&fx, &next, &taken, ahead, event, correlation),
                Ahead::Wait | Ahead::SettledWait => {
                    let want = match ahead {
                        Ahead::Wait => WaitState::Open,
                        _ => WaitState::TimedOut,
                    };
                    let stored = next.register_wait(&taken, request.clone());
                    assert_eq!(stored, Ok(want), "the repeat answers the stored state");
                    Step::new(vec![event], vec![request], vec![], StepEnd::Continue)
                }
            };
            assert_eq!(next.commit_step(&taken, step), Ok(()), "{ahead:?}");
            assert_eq!(fx.rig.event_status(event), EventStatus::Handled);
            let waits = fx.holding(IndexEntry::WaitTask(task)).len();
            let operations = fx.holding(IndexEntry::OperationTask(task)).len();
            assert_eq!(waits + operations, 1, "{ahead:?}: one continuation");
        }

        /// A call whose refusal the task row read at its start justifies, made under a lease that is lost
        /// after that read.
        #[derive(Debug, Clone, Copy)]
        enum Refused {
            /// `register_wait` on a correlation id that another task registered: `WrongTask`.
            Registration,
            /// A bare `Continue` mark: `IllegalTransition`.
            BareMark,
            /// A step that marks an absent event: `NotFound`.
            AbsentEvent,
            /// A step that marks another task's event: `WrongTask`.
            ForeignEvent,
            /// A finish over an `Intended` operation: `Unproven(Evidence)`.
            Unevidenced,
        }

        /// If the peer cancels the caller's task after the initial task read, each call of `Refused` returns
        /// `LeaseLost` in place of its refusal. The call's first read of the task returns the row stored before
        /// the cancel.
        fn lost_lease(n: u64) {
            let rows = [
                Refused::Registration,
                Refused::BareMark,
                Refused::AbsentEvent,
                Refused::ForeignEvent,
                Refused::Unevidenced,
            ];
            for row in rows {
                let fx = Fx::new(n);
                let (lease, owner) = (fx.task(Serves::Goal), fx.task(Serves::Goal));
                let correlation = fx.rig.correlation();
                let event = fx.event("lost", Some(lease.task), None);
                let theirs = fx.event("theirs", Some(owner.task), None);
                let missing = EventId::mint(fx.rig.at(), fx.rig.draw()).unwrap();
                let next = fx.effect("comment", "next");
                if matches!(row, Refused::Unevidenced) {
                    let requested = fx.kernel().request_effect(&lease, next.clone());
                    assert!(requested.is_ok(), "the intent is stored ahead");
                }
                let (kernel, probe, hooked) = fx.probed(false);
                let (peer, _) = fx.worker();
                let (handoff, observer) = (Handoff::new(), fx.rig.worker_store());
                let (handed, task) = (handoff.clone(), lease.task);
                let leased = fx.rig.row(&Key::Task(task)).version();
                hooked.after_get(Key::Task(task), move || {
                    let request = wait_on(correlation, DEADLINE);
                    assert_eq!(peer.register_wait(&owner, request), Ok(WaitState::Open));
                    assert_eq!(peer.cancel_task(task), Ok(()));
                    handed.hand(&observer);
                });
                let marking = |event| kernel.commit_step(&lease, proceed(vec![event], vec![next]));
                let call = || match row {
                    Refused::Registration => {
                        let request = wait_on(correlation, DEADLINE);
                        kernel.register_wait(&lease, request).map(drop)
                    }
                    Refused::BareMark => kernel.commit_step(&lease, proceed(vec![event], vec![])),
                    Refused::AbsentEvent => marking(missing),
                    Refused::ForeignEvent => marking(theirs),
                    Refused::Unevidenced => kernel.commit_step(&lease, finish(vec![], vec![])),
                };
                let lost = KernelError::LeaseLost;
                fx.refused_after_hook(&hooked, &handoff, lost, call);
                assert_eq!(hooked.ran().after_get, 1, "{row:?}: the peer's commits ran");
                let first = probe.first_get(&Key::Task(task));
                assert_eq!(
                    first,
                    Some(leased),
                    "{row:?}: the cancel landed after the read"
                );
            }
        }

        /// A successor's claim after the caller's first task read makes a bare mark return `LeaseLost`; a peer
        /// put that moves the task row under the same token leaves the bare mark's `IllegalTransition`.
        fn takeover_and_same_token(n: u64) {
            for takeover in [true, false] {
                let fx = Fx::new(n);
                let lease = fx.task(Serves::Goal);
                let event = fx.event("moved", Some(lease.task), None);
                let (kernel, hooked) = fx.hooked();
                let (peer, _) = fx.worker();
                let (handoff, observer) = (Handoff::new(), fx.rig.worker_store());
                let (handed, task) = (handoff.clone(), lease.task);
                let clock = fx.rig.worker_store();
                let expiry = Timestamp::from_millis(lease.expires_at.as_millis() + 1);
                let same = peer_put(&fx.rig, Record::Task(fx.rig.task(task).0));
                hooked.after_get(Key::Task(task), move || {
                    if takeover {
                        clock.set(expiry);
                        assert!(peer.claim(task).is_ok(), "the successor claims the task");
                    } else {
                        same();
                    }
                    handed.hand(&observer);
                });
                let want = if takeover {
                    KernelError::LeaseLost
                } else {
                    KernelError::IllegalTransition
                };
                let call = || kernel.commit_step(&lease, proceed(vec![event], vec![]));
                fx.refused_after_hook(&hooked, &handoff, want, call);
                assert_eq!(
                    hooked.ran().after_get,
                    1,
                    "takeover {takeover}: the hook ran"
                );
            }
        }

        /// If a wait read fails, `commit_step` returns `Unavailable` after one task-row read and writes nothing.
        /// If a peer cancels the task in the `after_get` hook, `commit_step` still returns `Unavailable`.
        fn failed_wait_read(n: u64) {
            for cancel in [false, true] {
                let fx = Fx::new(n);
                let lease = fx.task(Serves::Goal);
                let correlation = fx.rig.correlation();
                let event = fx.event("failed", Some(lease.task), None);
                let (kernel, probe, hooked) = fx.probed(false);
                let (peer, _) = fx.worker();
                let (handoff, observer) = (Handoff::new(), fx.rig.worker_store());
                let (handed, task) = (handoff.clone(), lease.task);
                let wait = Key::Wait(correlation);
                probe.fail_get(wait.clone());
                hooked.after_get(wait.clone(), move || {
                    if cancel {
                        assert_eq!(peer.cancel_task(task), Ok(()));
                    }
                    handed.hand(&observer);
                });
                let waits = vec![wait_on(correlation, DEADLINE)];
                let step = Step::new(vec![event], waits, vec![], StepEnd::Continue);
                let call = || kernel.commit_step(&lease, step);
                let failed = KernelError::Unavailable;
                fx.refused_after_hook(&hooked, &handoff, failed, call);
                assert_eq!(hooked.ran().after_get, 1, "cancel {cancel}: the hook ran");
                assert_eq!(probe.log().faults, 1, "cancel {cancel}: the fault fired");
                assert_eq!(probe.gets_of(&wait), 1, "cancel {cancel}: one wait read");
                let reads = probe.gets_of(&Key::Task(task));
                assert_eq!(reads, 1, "cancel {cancel}: one read of the task row");
            }
        }

        /// `commit_step` replaces an `Intended` operation's payload with the matching step effect's payload.
        /// For a sent operation, `commit_step` commits the step's mark and leaves the operation row and the
        /// blob store unchanged.
        /// `commit_step` keeps the event's `delivered_by` value when it marks the event `Handled`.
        fn reworded_ahead(n: u64) {
            let fx = Fx::new(n);
            let lease = fx.task(Serves::Goal);
            let operation = fx.operation_id(lease.task, Serves::Goal, "comment");
            let ahead = fx.effect("comment", "the wording stored ahead");
            let hash = |effect: &EffectRequest| ContentHash::of(&effect.payload);
            let requested = fx.kernel().request_effect(&lease, ahead.clone());
            assert_eq!(requested, Ok(operation));
            assert_eq!(fx.rig.operation(operation).payload_hash, hash(&ahead));
            let first = fx.event("first", Some(lease.task), None);
            let reworded = fx.effect("comment", "the step's wording");
            let step = proceed(vec![first], vec![reworded.clone()]);
            assert_eq!(fx.kernel().commit_step(&lease, step), Ok(()));
            let intended = fx.rig.operation(operation);
            assert_eq!(intended.state, OperationState::Intended);
            let rule = "the step's wording replaces the intent's payload";
            assert_eq!(intended.payload_hash, hash(&reworded), "{rule}");
            assert_eq!(fx.rig.event_status(first), EventStatus::Handled);
            let sent = fx.kernel().dispatch(&lease, operation);
            assert_eq!(sent, Ok(OperationState::Confirmed));
            let confirmed = fx.rig.row(&Key::Operation(operation));
            let second = fx.event("second", Some(lease.task), None);
            let mut unrecorded = fx.rig.event(second);
            unrecorded.delivered_by = DeliveredBy::Unrecorded;
            fx.rig.put(Record::Event(unrecorded));
            let later = fx.effect("comment", "a wording after the send");
            let step = proceed(vec![second], vec![later.clone()]);
            assert_eq!(fx.kernel().commit_step(&lease, step), Ok(()));
            assert_eq!(fx.rig.event_status(second), EventStatus::Handled);
            let kept = fx.rig.event(second).delivered_by;
            assert_eq!(kept, DeliveredBy::Unrecorded, "the step keeps what it read");
            assert_eq!(
                fx.rig.row(&Key::Operation(operation)),
                confirmed,
                "a sent operation keeps its row"
            );
            let blobs = fx.rig.ports.ports().blob_store;
            let stored = blobs.get(fx.home(), &hash(&later));
            assert_eq!(stored, Ok(None), "a sent operation takes no new payload");
        }

        /// For a parked task and a fresh correlation id, `register_wait` returns `IllegalTransition` before the
        /// pending-completion lookup.
        fn parked_registration(n: u64) {
            let fx = Fx::new(n);
            let lease = fx.task(Serves::Goal);
            let parked = fx.rig.correlation();
            let park = Step::new(
                vec![],
                vec![wait_on(parked, DEADLINE)],
                vec![],
                StepEnd::Park,
            );
            assert_eq!(fx.kernel().commit_step(&lease, park), Ok(()));
            assert_eq!(fx.rig.task(lease.task).0.state, TaskState::Waiting);
            let (kernel, probe, hooked) = fx.probed(false);
            let fresh = wait_on(fx.rig.correlation(), DEADLINE);
            let call = || kernel.register_wait(&lease, fresh);
            let destination = &fx.rig.destination;
            let refused = KernelError::IllegalTransition;
            assert_refused(fx.observer(), hooked.records(), destination, refused, call);
            assert_eq!(
                probe.log().correlation_reads,
                0,
                "no pending completion is read"
            );
        }

        /// A `Continue` step that marks an event handled commits only beside a wait of its own task or an
        /// effect that it names, put by its commit or stored ahead.
        #[test]
        fn handled_mark_names_its_continuation() {
            let (n, mut stream) = seeded(MARK);
            let mut aheads = [Ahead::Wait, Ahead::SettledWait, Ahead::Effect];
            stream.shuffle(&mut aheads);
            for ahead in aheads {
                named_ahead(n, ahead);
            }
            another_tasks_wait(n);
            reworded_ahead(n);
            lost_lease(n);
            failed_wait_read(n);
            takeover_and_same_token(n);
            parked_registration(n);
            for ahead in aheads {
                killed_between(n, ahead);
            }
        }
    }
}
