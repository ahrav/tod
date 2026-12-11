//! The graded cases of the finish and the two wait rules of the tasks, leases and waits package: a finish names
//! the first check it fails (W-5), a completion leaves `Pending` only beside its settled wait (W-6), and a
//! `Continue` step that marks an event handled names the wait or the effect that continues it (W-7). Every
//! kernel handle runs over a store whose `scan` panics; stored state is read through the observer handle.

mod support;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use tod_core::port_error::PortErrorKind;
use tod_core::ports::record_store::{
    InMemoryRecordStore, IndexEntry, PageLimit, Record, RecordStore, Versioned,
};
use tod_core::records::{
    Claim, ClaimId, ClaimState, CompartmentId, ContentHash, CorrelationId, EffectKind, EventId,
    EventStatus, EvidenceRef, Key, Link, LinkId, LinkKind, OperationId, OperationState, Origin,
    RunId, ScopeId, Serves, Statement, Subject, SubjectId, SubjectKind, Task, TaskId, TaskState,
    Timestamp, WaitState, WorkerId,
};
use tod_core::verbs::{
    EffectRequest, HealthState, Lease, SettleOutcome, Settlement, Step, StepEnd,
};
use tod_kernel::{CheckStage, Kernel, KernelError};

use support::{
    Handoff, Hooked, NoScan, Rig, START, Stream, arrival, assert_refused,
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

    /// A kernel of a further worker over a fresh wrapper whose `scan` panics, and that wrapper.
    fn worker(&self) -> (Kernel, Arc<NoScan>) {
        let store = NoScan::over(self.rig.worker_store());
        let kernel = kernel_of(&self.rig, store.clone(), self.rig.destination.clone());
        (kernel, store)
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
        let id = LinkId::mint(self.rig.at(), self.rig.draw()).unwrap();
        let (from, kind) = (self.subject("check"), LinkKind::new(kind).unwrap());
        let scope = self.rig.scope;
        let mut link = Link::new(id, from, finding, kind, origin, scope, at, self.rig.at());
        link.evidence = evidence;
        self.rig.put(Record::Link(link.clone()));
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

fn finish(handled: Vec<EventId>, effects: Vec<EffectRequest>) -> Step {
    Step::new(handled, vec![], effects, StepEnd::Finish)
}

fn proceed(handled: Vec<EventId>, effects: Vec<EffectRequest>) -> Step {
    Step::new(handled, vec![], effects, StepEnd::Continue)
}

const UNPROVEN: KernelError = KernelError::Unproven(CheckStage::ProtectedCheck);
const UNEVIDENCED: KernelError = KernelError::Unproven(CheckStage::Evidence);

mod acceptance {
    mod p3 {
        use super::super::*;

        const STAGES: &str = "acceptance::p3::finish_names_first_failing_stage";
        const ONCE: &str = "acceptance::p3::completion_leaves_pending_only_beside_its_settled_wait";
        const MARK: &str = "acceptance::p3::handled_mark_names_its_continuation";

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
            let sent = match state {
                OperationState::Intended => None,
                OperationState::Dispatched => {
                    fx.rig.destination.fail_next(PortErrorKind::Unavailable);
                    Some(Err(KernelError::Unavailable))
                }
                OperationState::Unknown => {
                    fx.rig.ports.destination().drop_next_request();
                    Some(Ok(OperationState::Unknown))
                }
                OperationState::Failed => {
                    fx.rig.destination.fail_next(PortErrorKind::Refused);
                    Some(Ok(OperationState::Failed))
                }
                OperationState::Confirmed => unreachable!("a confirmed operation passes"),
            };
            if let Some(want) = sent {
                assert_eq!(fx.kernel().dispatch(&lease, operation), want, "{state:?}");
            }
            assert_eq!(fx.rig.operation(operation).state, state);
            let held = fx.rig.ports.destination().writes(&tracker());
            assert!(held.is_empty(), "{state:?}: the destination holds no write");
            let commit = || fx.kernel().commit_step(&lease, finish(vec![], vec![]));
            fx.refused(UNEVIDENCED, commit);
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
            assert_eq!(commit(fx.effect("comment", "reworded")), Ok(()));
            assert_eq!(fx.rig.task(lease.task).0.state, TaskState::Done);
            let operations = fx.holding(IndexEntry::OperationTask(lease.task));
            assert_eq!(operations.len(), 1, "the repeat made no new operation");
        }

        /// The decoys that count for nothing, committed in the seed's order around the owner link, whose
        /// evidence holds an event beside its one blob: an agent link with a passing result on its own copy, an
        /// agent link with no result, an owner link of another kind with no result, a `Claimed` claim on the
        /// owner link's copy, a passing result on another copy, and an owner link outside the task's read set
        /// with no result. The finish fails `ProtectedCheck`, fails it again with a `Disputed` result alone on
        /// the copy and then beside a `Verified` one, and commits once the disputed result is verified.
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
            fx.result(finding, verifier, ClaimState::Verified, &[&copy]);
            fx.refused(UNPROVEN, commit);
            disputed.state = ClaimState::Verified;
            fx.rig.put(Record::Claim(disputed));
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
            let commit = || fx.kernel().commit_step(&lease, finish(vec![event], vec![]));
            fx.refused(UNPROVEN, commit);
        }

        /// A finishing step whose own new wait is planned `Open` fails the wait check; one whose new wait is
        /// born `Completed` beside its pending completion commits.
        fn own_waits(n: u64) {
            let fx = Fx::new(n);
            let lease = fx.task(Serves::Goal);
            let (fresh, answered) = (fx.rig.correlation(), fx.rig.correlation());
            let waiting = |correlation| {
                let wait = wait_on(correlation, DEADLINE);
                Step::new(vec![], vec![wait], vec![], StepEnd::Finish)
            };
            let commit = |correlation| fx.kernel().commit_step(&lease, waiting(correlation));
            fx.refused(KernelError::IllegalTransition, || commit(fresh));
            let completion = fx.event("answer", None, Some(answered));
            assert_eq!(commit(answered), Ok(()));
            assert_eq!(fx.rig.wait(answered).state, WaitState::Completed);
            assert_eq!(fx.rig.event_status(completion), EventStatus::Handled);
            assert_eq!(fx.rig.task(lease.task).0.state, TaskState::Done);
        }

        /// A task that serves a finding in a scope whose parent is absent fails `ProtectedCheck`; once the
        /// parent is stored, the finish commits beside an owner link that the child scope can read and the
        /// parent cannot.
        fn unresolved_chain(n: u64) {
            let fx = Fx::new(n);
            let finding = fx.subject("finding");
            let [child, parent] =
                [(); 2].map(|()| ScopeId::mint(fx.rig.at(), fx.rig.draw()).unwrap());
            // The child reads the verifier's compartment and its parent does not, so a link there stays
            // outside the chain's read set.
            let verifier = fx.verifier();
            let reads = [fx.rig.scope, verifier];
            let scope = fx.rig.scope_record(child, Some(parent), &reads);
            fx.rig.put(Record::Scope(scope));
            let unseen = fx.bytes("a copy the parent cannot read");
            fx.link(finding, Origin::Owner, &unseen, CompartmentId::of(verifier));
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
            let root = fx.rig.scope_record(parent, None, &[fx.rig.scope]);
            fx.rig.put(Record::Scope(root));
            assert_eq!(commit(), Ok(()));
        }

        /// A passing result that a peer moves to `Disputed` between the finish's reads and its commit fails the
        /// finish's guard; the fresh judgment fails `ProtectedCheck`.
        fn moved_result(n: u64) {
            let fx = Fx::new(n);
            let finding = fx.subject("finding");
            let lease = fx.task(Serves::Finding(finding));
            let verifier = fx.verifier();
            let copy = fx.bytes("the protected copy");
            fx.link(finding, Origin::Owner, &copy, fx.home());
            let mut moved = fx.result(finding, verifier, ClaimState::Verified, &[&copy]);
            moved.state = ClaimState::Disputed;
            let hooked = Hooked::over(fx.rig.worker_store());
            let kernel = kernel_of(&fx.rig, hooked.clone(), fx.rig.destination.clone());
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

        /// A verdict over `links` owner links, each with a passing result, puts more guards in the finish's
        /// commit than the transaction bound holds.
        fn too_large(n: u64, links: usize) {
            let fx = Fx::new(n);
            let finding = fx.subject("finding");
            let lease = fx.task(Serves::Finding(finding));
            let verifier = fx.verifier();
            for index in 0..links {
                let copy = fx.bytes(&format!("the protected copy of check {index}"));
                fx.link(finding, Origin::Owner, &copy, fx.home());
                fx.result(finding, verifier, ClaimState::Verified, &[&copy]);
            }
            let commit = || fx.kernel().commit_step(&lease, finish(vec![], vec![]));
            fx.refused(KernelError::TooLarge, commit);
        }

        /// A finish passes the wait check and the stages `Evidence` and `ProtectedCheck` in that order, names
        /// the first that fails and commits nothing then, and guards what its verdict counted.
        #[test]
        fn finish_names_first_failing_stage() {
            let seed = tod_seed();
            let mut stream = Stream::new(seed, STAGES);
            let n = stream.between(0, u64::from(u32::MAX));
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
            intent_refuses(n);
            own_waits(n);
            what_counts(&mut stream, n);
            for blobs in [0, 2] {
                blob_count(n, blobs);
            }
            unresolved_chain(n);
            moved_result(n);
            // A chain of one scope spends 3 of the bound of 64 and each link 2, so 31 links pass it.
            let links = stream.between(31, 40) as usize;
            too_large(n, links);
        }

        /// A completion with no wait is refused in a `Continue` and in a `Finish` step, each beside an intent so
        /// that the completion rule alone refuses it; then a completion beside its `Open` wait is refused in a
        /// `Continue` step that names no wait, in one that names that wait, and in a `Finish` step, where the wait
        /// check refuses as well. Each group runs in the seed's order. A timeout lets the step that names the
        /// wait commit, and a registration that completes the first completion lets the finish commit.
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
                    (open_wait, StepEnd::Finish, None),
                ],
                stream,
            );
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
        /// `Quiet` after. A second offer writes nothing, and a timeout offered to the cancelled wait before its
        /// deadline answers `AlreadySettled`.
        fn late_completion(n: u64, cancel: bool) {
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
                WaitState::TimedOut
            };
            let wait = fx.rig.row(&Key::Wait(correlation));
            let late = fx.event("late", None, Some(correlation));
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
            assert_eq!(health(), HealthState::Quiet);
            let (before, commits) = (snapshot(fx.observer()), fx.store.records().commits());
            assert_eq!(offer(), Ok(SettleOutcome::AlreadySettled(settled)));
            assert_eq!(
                snapshot(fx.observer()),
                before,
                "a second offer writes nothing"
            );
            assert_eq!(fx.store.records().commits(), commits);
        }

        /// Against a timed-out wait, an event of another correlation id is `NotCorrelated`, one bound to another
        /// task is `WrongTask` and an absent one is `NotFound`, each left as stored; an event already handled and
        /// unbound stays as stored, and the home completion ends `Handled`.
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
            fx.refused(KernelError::NotCorrelated, || offer(uncorrelated));
            fx.refused(KernelError::WrongTask, || offer(foreign));
            let missing = EventId::mint(fx.rig.at(), fx.rig.draw()).unwrap();
            fx.refused(KernelError::NotFound(Key::Event(missing)), || {
                offer(missing)
            });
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
            assert_eq!(offer(home), Ok(settled));
            let event = fx.rig.event(home);
            assert_eq!(
                (event.status, event.task),
                (EventStatus::Handled, Some(lease.task))
            );
            for left in [uncorrelated, foreign] {
                assert_eq!(fx.rig.event_status(left), EventStatus::Pending);
            }
        }

        /// A hook that takes a completion of `correlation` in through a further worker's intake inside the next
        /// commit of `hooked`, and the flag it sets.
        fn completion_in_between(
            fx: &Fx,
            hooked: &Hooked,
            correlation: CorrelationId,
            key: &str,
        ) -> Arc<AtomicBool> {
            let before =
                fx.observer()
                    .pending_events_by_correlation(correlation, None, PageLimit::MAX);
            assert_eq!(
                before.unwrap(),
                vec![],
                "no pending event of the id stands before the call"
            );
            let completion = arrival(&format!("{key}-{}", fx.n)).with_correlation_id(correlation);
            fx.rig.ports.intake().push(&fx.rig.source, completion);
            let (taker, _) = fx.worker();
            let (ran, flag) = (Arc::new(AtomicBool::new(false)), fx.rig.source.clone());
            let fired = ran.clone();
            hooked.before_commit(move || {
                let taken = taker.intake(&flag, 8).unwrap();
                assert_eq!(taken.stored.len(), 1, "the hook takes the completion in");
                fired.store(true, Ordering::SeqCst);
            });
            ran
        }

        /// A completion taken in between a registration's read and its commit completes the wait in that call,
        /// and so does one taken in during a step that creates the wait; a parking step leaves its task
        /// `Pending`.
        fn further_look(n: u64) {
            let fx = Fx::new(n);
            let lease = fx.task(Serves::Goal);
            let hooked = Hooked::over(fx.rig.worker_store());
            let kernel = kernel_of(&fx.rig, hooked.clone(), fx.rig.destination.clone());
            let completed = |correlation: CorrelationId| {
                let wait = fx.rig.wait(correlation);
                assert_eq!(
                    wait.state,
                    WaitState::Completed,
                    "the call completes its own wait"
                );
                let found =
                    fx.observer()
                        .pending_events_by_correlation(correlation, None, PageLimit::MAX);
                assert_eq!(found.unwrap(), vec![], "the completion is handled");
            };
            let registered = fx.rig.correlation();
            let fired = completion_in_between(&fx, &hooked, registered, "registered");
            let got = kernel.register_wait(&lease, wait_on(registered, DEADLINE));
            assert_eq!(got, Ok(WaitState::Completed));
            assert!(
                fired.load(Ordering::SeqCst),
                "the hook ran inside the registration"
            );
            completed(registered);
            for then in [StepEnd::Continue, StepEnd::Park] {
                let correlation = fx.rig.correlation();
                let fired = completion_in_between(&fx, &hooked, correlation, &format!("{then:?}"));
                let step = Step::new(vec![], vec![wait_on(correlation, DEADLINE)], vec![], then);
                assert_eq!(kernel.commit_step(&lease, step), Ok(()), "{then:?}");
                assert!(
                    fired.load(Ordering::SeqCst),
                    "{then:?}: the hook ran inside the step"
                );
                completed(correlation);
            }
            assert_eq!(hooked.ran().before_commit, 3);
            assert_eq!(fx.rig.task(lease.task).0.state, TaskState::Pending);
        }

        /// A full page of pending events of the id bound to another task stands ahead of the completion that
        /// arrives during the registration, so the further look finds it only by reading past the first page.
        fn look_past_a_page(n: u64) {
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
            let hooked = Hooked::over(fx.rig.worker_store());
            let kernel = kernel_of(&fx.rig, hooked.clone(), fx.rig.destination.clone());
            let ahead =
                fx.observer()
                    .pending_events_by_correlation(correlation, None, PageLimit::MAX);
            assert_eq!(
                ahead.unwrap().len(),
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
            hooked.before_commit(move || {
                assert_eq!(taker.intake(&source, 8).unwrap().stored.len(), 1);
            });
            let got = kernel.register_wait(&lease, wait_on(correlation, DEADLINE));
            assert_eq!(got, Ok(WaitState::Completed));
            assert_eq!(
                hooked.ran().before_commit,
                1,
                "the hook ran inside the registration"
            );
            let key = |row: Versioned| row.record().key();
            let left =
                fx.observer()
                    .pending_events_by_correlation(correlation, None, PageLimit::MAX);
            let left: Vec<Key> = left.unwrap().into_iter().map(key).collect();
            let bound = fx.holding(IndexEntry::PendingEventTask(other.task));
            let bound: Vec<Key> = bound.into_iter().map(key).collect();
            assert_eq!(
                left, bound,
                "the completion was the event past the first page"
            );
        }

        /// Where the further look's settling commit fails, the wait stays stored `Open`: `register_wait`
        /// returns `Open`, a step returns `Ok`, and the host's settlement completes each wait later.
        fn failed_look(n: u64) {
            let fx = Fx::new(n);
            let lease = fx.task(Serves::Goal);
            for registration in [true, false] {
                let hooked = Hooked::over(fx.rig.worker_store());
                let kernel = kernel_of(&fx.rig, hooked.clone(), fx.rig.destination.clone());
                let correlation = fx.rig.correlation();
                let key = if registration { "registration" } else { "step" };
                let fired = completion_in_between(&fx, &hooked, correlation, key);
                // The creating commit applies and the handle refuses every commit after it.
                let records = hooked.records();
                records.kill_after(records.commits() + 1);
                let request = wait_on(correlation, DEADLINE);
                if registration {
                    assert_eq!(kernel.register_wait(&lease, request), Ok(WaitState::Open));
                } else {
                    let step = Step::new(vec![], vec![request], vec![], StepEnd::Continue);
                    assert_eq!(kernel.commit_step(&lease, step), Ok(()));
                }
                assert!(fired.load(Ordering::SeqCst), "{key}: the hook ran");
                assert!(records.killed(), "{key}: the look's commit met the kill");
                assert_eq!(fx.rig.wait(correlation).state, WaitState::Open, "{key}");
                let pending =
                    fx.observer()
                        .pending_events_by_correlation(correlation, None, PageLimit::MAX);
                let [row] = &pending.unwrap()[..] else {
                    panic!("{key}: one pending completion")
                };
                let Record::Event(completion) = row.record() else {
                    panic!("{key}: an event")
                };
                let offered = Settlement::Completion(completion.id);
                let settled = fx.kernel().settle_wait(correlation, offered);
                assert_eq!(settled, Ok(SettleOutcome::Settled), "{key}");
            }
        }

        /// A completion ends `Handled` only beside its settled wait, a settled wait still takes its own late
        /// completion, and a wait that its call stored `Open` beside a completion is settled at once.
        #[test]
        fn completion_leaves_pending_only_beside_its_settled_wait() {
            let seed = tod_seed();
            let mut stream = Stream::new(seed, ONCE);
            let n = stream.between(0, u64::from(u32::MAX));
            refused_beside_no_settled_wait(&mut stream, n);
            let cancel_first = stream.chance();
            for cancel in [cancel_first, !cancel_first] {
                late_completion(n, cancel);
            }
            foreign_offers(n);
            further_look(n);
            failed_look(n);
            look_past_a_page(n);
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
        /// mark with that request named commits, also where the wait settled in between.
        fn named_ahead(n: u64, ahead: Ahead) {
            let fx = Fx::new(n);
            let lease = fx.task(Serves::Goal);
            let event = fx.event("mark", Some(lease.task), None);
            let bare = || {
                fx.kernel()
                    .commit_step(&lease, proceed(vec![event], vec![]))
            };
            fx.refused(KernelError::IllegalTransition, bare);
            let correlation = fx.rig.correlation();
            let step = ahead_then_step(&fx, fx.kernel(), &lease, ahead, event, correlation);
            // The stored wait or intent continues the event only where the step names it.
            fx.refused(KernelError::IllegalTransition, bare);
            assert_eq!(fx.kernel().commit_step(&lease, step), Ok(()), "{ahead:?}");
            assert_eq!(fx.rig.event_status(event), EventStatus::Handled);
        }

        /// A step that names another task's wait is refused, and so is a registration of that wait by it; the
        /// wait's own task commits the like step.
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

        /// A `Continue` step that marks an event handled commits only beside a wait of its own task or an
        /// effect that it names, put by its commit or stored ahead.
        #[test]
        fn handled_mark_names_its_continuation() {
            let seed = tod_seed();
            let mut stream = Stream::new(seed, MARK);
            let n = stream.between(0, u64::from(u32::MAX));
            let mut aheads = [Ahead::Wait, Ahead::SettledWait, Ahead::Effect];
            stream.shuffle(&mut aheads);
            for ahead in aheads {
                named_ahead(n, ahead);
            }
            another_tasks_wait(n);
            for ahead in aheads {
                killed_between(n, ahead);
            }
        }
    }
}
