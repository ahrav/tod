use std::collections::{BTreeMap, BTreeSet};

use tod_core::message::is_owner_bound;
use tod_core::ports::record_store::{Expect, Record, Transaction, Versioned};
use tod_core::records::{
    ClaimState, CompartmentId, ContentHash, CorrelationId, DestinationId, Key, Note, Operation,
    OperationId, Scope, ScopeId, Task, TaskId,
};
use tod_core::verbs::{ChangeRequest, Lease, NOTE_CHAIN_DEPTH};

use crate::{DenialKind, Kernel, KernelError, Plan};

const DENIED: KernelError = KernelError::Denied(DenialKind::Read);

/// `admitted` records the greatest citation depth at which the pass admitted each source. `rows` records the
/// key and store version of every row the pass read, `None` for a key it found absent. `exposed` and
/// `read_private` are the facts the closure owes the actor's task: an event or a flagged claim, and a row of a
/// compartment other than the task's own. A task row that `admit` takes in also owes the two facts that it holds.
#[derive(Default)]
struct Pass {
    admitted: BTreeMap<Key, usize>,
    rows: Vec<(Key, Option<u64>)>,
    exposed: bool,
    read_private: bool,
}

/// A judged read: the served record, and the actor's task row with its store version.
struct Served {
    record: Record,
    task: Task,
    version: u64,
    /// Each scope the pass judged, with the store version the pass read for it.
    chain: Vec<(Scope, u64)>,
}

/// A scope chain as the pause reads it: `paused` holds where the store's scope or a scope of the resolved chain
/// holds a pause time, and `chain` is `None` for a chain that cannot be resolved.
pub(crate) struct Judged {
    pub(crate) paused: bool,
    pub(crate) chain: Option<Vec<(Scope, u64)>>,
}

/// The expectation that a guard on a row read at `version` carries: that version, or `Absent`.
pub(crate) fn expect_of(version: Option<u64>) -> Expect {
    version.map_or(Expect::Absent, Expect::Version)
}

/// `Allow` carries the scope versions the dispatch mark must guard.
pub(crate) enum Admission {
    Allow(Vec<(Scope, u64)>),
    Block,
    Defer,
}

/// The admission of a send to `to` by `task`, whose scope chain is `chain`, `None` for a chain that cannot be
/// resolved. A block is judged first, so an answer that is both reads as a block.
/// The caller must pass `None` for a paused scope chain.
pub(crate) fn admission(
    chain: Option<Vec<(Scope, u64)>>,
    task: &Task,
    to: &DestinationId,
) -> Admission {
    let granted = chain.filter(|chain| {
        chain
            .iter()
            .all(|(scope, _)| scope.authority.can_publish(to))
    });
    match granted {
        None => Admission::Block,
        Some(_) if task.exposed && task.read_private => Admission::Defer,
        Some(chain) => Admission::Allow(chain),
    }
}

/// The chain's effective read set is the intersection of its scopes' read sets.
pub(crate) fn chain_reads(chain: &[(Scope, u64)], compartment: CompartmentId) -> bool {
    chain
        .iter()
        .all(|(scope, _)| scope.authority.can_read(compartment))
}

pub(crate) fn is_canonical_store(scope: &Scope) -> bool {
    let mut canonical = Scope::store(scope.created_at);
    canonical.paused_at = scope.paused_at;
    *scope == canonical
}

pub(crate) fn run_view(mut operation: Operation) -> Operation {
    if is_owner_bound(&operation.destination) {
        operation.payload_hash = ContentHash::of(&[]);
    }
    operation
}

/// `true` for a claim with `untrusted_origin` set that is not `Verified` and stands in a scope other than
/// `reader`, the scope of the actor's task.
fn flagged_elsewhere(record: &Record, reader: ScopeId) -> bool {
    match record {
        Record::Claim(claim) => {
            claim.untrusted_origin && claim.state != ClaimState::Verified && claim.scope != reader
        }
        Record::Scope(_)
        | Record::Event(_)
        | Record::Task(_)
        | Record::Wait(_)
        | Record::Operation(_)
        | Record::TraceEntry(_)
        | Record::Subject(_)
        | Record::Link(_)
        | Record::SourceCursor(_)
        | Record::Note(_)
        | Record::Spend(_)
        | Record::Connection(_) => false,
    }
}

fn untrusted(record: &Record) -> bool {
    match record {
        Record::Event(_) => true,
        Record::Claim(claim) => claim.untrusted_origin,
        Record::Scope(_)
        | Record::Task(_)
        | Record::Wait(_)
        | Record::Operation(_)
        | Record::TraceEntry(_)
        | Record::Subject(_)
        | Record::Link(_)
        | Record::SourceCursor(_)
        | Record::Note(_)
        | Record::Spend(_)
        | Record::Connection(_) => false,
    }
}

/// The compartment field that every record carries among its four common fields.
fn compartment(record: &Record) -> CompartmentId {
    match record {
        Record::Scope(record) => record.compartment,
        Record::Event(record) => record.compartment,
        Record::Task(record) => record.compartment,
        Record::Wait(record) => record.compartment,
        Record::Operation(record) => record.compartment,
        Record::TraceEntry(record) => record.compartment,
        Record::Subject(record) => record.compartment,
        Record::Link(record) => record.compartment,
        Record::Claim(record) => record.compartment,
        Record::SourceCursor(record) => record.compartment,
        Record::Note(record) => record.compartment,
        Record::Spend(record) => record.compartment,
        Record::Connection(record) => record.compartment,
    }
}

/// The actor of a read: its task, its task's scope chain, its task's scope and its task's compartment.
struct Reader<'a> {
    task: TaskId,
    chain: &'a [(Scope, u64)],
    scope: ScopeId,
    home: CompartmentId,
}

impl Reader<'_> {
    /// Takes `record` into the read's closure: a row outside the effective read set and a flagged claim of
    /// another scope deny the read, and every other row adds the facts it owes to `pass`.
    fn admit(&self, record: &Record, pass: &mut Pass) -> Result<(), KernelError> {
        let at = compartment(record);
        if !chain_reads(self.chain, at) || flagged_elsewhere(record, self.scope) {
            return Err(DENIED);
        }
        pass.exposed |= untrusted(record);
        pass.read_private |= at != self.home;
        if let Record::Task(task) = record {
            pass.exposed |= task.exposed;
            pass.read_private |= task.read_private;
        }
        Ok(())
    }
}

impl Kernel {
    /// The effective read set is the intersection of the read sets of the scope chain from the task's scope
    /// to the root. Admission requires that set to include the requested record's compartment and, for a
    /// note, every cited record's compartment, with every citation path within `NOTE_CHAIN_DEPTH` citations.
    /// A claim with `untrusted_origin` set that is not `Verified` and stands in a scope other than the task's
    /// denies the read, as the requested row and as a cited one. A missing task, scope chain, requested row or
    /// cited row denies the read. `read` returns `DENIED` if the task row fails `Task::is_well_formed`, before
    /// it loads any other row. After a pass that admits or denies, `read` compares each recorded version
    /// with the store's current one, so the answer rests on rows that held their values at one instant; a
    /// mismatch starts a fresh pass.
    ///
    /// The closure of a served record is the record and every row its citation walk loads. Where the closure
    /// holds an event or a claim with `untrusted_origin` set, the task row owes `exposed`; where a closure row's
    /// compartment differs from the task's, it owes `read_private`. A fact the row lacks is committed in one
    /// unfenced put of the task row under the version the pass read, before the record is returned, so a lost
    /// lease stops no fact commit. A conflict of that put starts a fresh pass, and after `ATTEMPTS` passes that
    /// meet a moved row or a conflict `read` returns `Contended`; any other failure of the put returns
    /// `Unavailable` and serves nothing.
    /// The fact commit conflicts if any judged scope's version differs from the version the pass read.
    ///
    /// A wait, an operation or a trace entry of another task also takes that task's row into the closure, and an
    /// absent one denies the read. The task row of `actor` owes each of `exposed` and `read_private` that a task row
    /// of the closure holds. An event's `task` is the task it is bound to, and its row stays outside the closure.
    ///
    /// For an operation to `owner`, the returned row's `payload_hash` is `ContentHash::of(&[])`, and the stored
    /// row keeps its own.
    pub fn read(&self, actor: TaskId, key: &Key) -> Result<Record, KernelError> {
        self.gate(actor, key, &[]).map(|(record, ..)| record)
    }

    /// `gate` is `read` behind a plan that read each row of `first` at the version beside it. Once one of them has
    /// moved it answers `Contended` and stores no fact. It also gives the actor's row as the read leaves it.
    fn gate(
        &self,
        actor: TaskId,
        key: &Key,
        first: &[(Key, Expect)],
    ) -> Result<(Record, Task, u64), KernelError> {
        let served = self.attempt(|| {
            let mut pass = Pass::default();
            let judged = self.read_pass(actor, key, &mut pass);
            let decided = judged.is_ok() || judged.as_ref().err() == Some(&DENIED);
            if decided && !self.hold(first.iter().map(|(key, at)| (key, *at)))? {
                return Err(KernelError::Contended);
            }
            if decided && !self.unchanged(&pass.rows)? {
                return Ok(Plan::Retry);
            }
            let Served {
                record,
                mut task,
                version,
                chain,
            } = judged?;
            let record = match record {
                Record::Operation(operation) => Record::Operation(run_view(operation)),
                record => record,
            };
            let facts = (
                task.exposed || pass.exposed,
                task.read_private || pass.read_private,
            );
            if facts == (task.exposed, task.read_private) {
                return Ok(Plan::Done((record, task, version)));
            }
            (task.exposed, task.read_private) = facts;
            let mut commit = Transaction::new();
            for (scope, scope_version) in chain {
                commit = commit.check(Key::Scope(scope.id), Expect::Version(scope_version));
            }
            let put = commit.put(Record::Task(task.clone()), Expect::Version(version));
            Ok(Plan::Commit(put, (record, task, version.saturating_add(1))))
        });
        match served {
            Err(KernelError::TooLarge) => Err(KernelError::Unavailable),
            other => other,
        }
    }

    /// Gives a plan's `answer` once `task`, which the plan read at `version`, was served the operation `id` of another
    /// task, which it read at `at`. The put of a fact changes `task` and raises `version`. Where either row has moved,
    /// the plan runs again.
    pub(crate) fn inherit<T>(
        &self,
        (task, version): (&mut Task, &mut u64),
        (id, at): (OperationId, Expect),
        answer: Result<T, KernelError>,
    ) -> Result<Plan<T>, KernelError> {
        let (own, key) = (Key::Task(task.id), Key::Operation(id));
        let first = [(own, Expect::Version(*version)), (key.clone(), at)];
        match self.gate(task.id, &key, &first) {
            Ok((_, row, now)) => (*task, *version) = (row, now),
            Err(KernelError::Contended) => return Ok(Plan::Retry),
            Err(error) => return Err(error),
        }
        answer.map(Plan::Done)
    }

    fn read_pass(&self, actor: TaskId, key: &Key, pass: &mut Pass) -> Result<Served, KernelError> {
        let task_key = Key::Task(actor);
        let task = self.load::<Task>(&task_key)?;
        pass.rows
            .push((task_key, task.as_ref().map(|(_, version)| *version)));
        let (task, version) = task
            .filter(|(task, _)| task.is_well_formed())
            .ok_or(DENIED)?;
        let chain = self
            .scope_chain(task.scope, &mut pass.rows)?
            .ok_or(DENIED)?;
        let reader = Reader {
            task: actor,
            chain: &chain,
            scope: task.scope,
            home: task.compartment,
        };
        let record = self.read_closure_row(key, &reader, pass)?;
        if let Record::Note(note) = &record {
            self.check_cited(note, 1, &reader, pass)?;
        }
        Ok(Served {
            record,
            task,
            version,
            chain,
        })
    }

    /// `pass.rows` retains the observed version (`None` for an absent `key`) even when the read returns
    /// `DENIED`.
    fn read_closure_row(
        &self,
        key: &Key,
        reader: &Reader<'_>,
        pass: &mut Pass,
    ) -> Result<Record, KernelError> {
        let row = self.get(key)?;
        pass.rows
            .push((key.clone(), row.as_ref().map(Versioned::version)));
        let record = row.ok_or(DENIED)?.into_record();
        reader.admit(&record, pass)?;
        let named = match &record {
            Record::Wait(wait) => wait.task,
            Record::Operation(operation) => operation.task,
            Record::TraceEntry(entry) => entry.task,
            Record::Scope(_)
            | Record::Event(_)
            | Record::Task(_)
            | Record::Subject(_)
            | Record::Link(_)
            | Record::Claim(_)
            | Record::SourceCursor(_)
            | Record::Note(_)
            | Record::Spend(_)
            | Record::Connection(_) => return Ok(record),
        };
        if named != reader.task {
            let key = Key::Task(named);
            let row = self.load::<Task>(&key)?;
            let version = row.as_ref().map(|(_, version)| *version);
            pass.rows.push((key, version));
            reader.admit(&Record::Task(row.ok_or(DENIED)?.0), pass)?;
        }
        Ok(record)
    }

    /// The sources of `note` sit `depth` citations from the note the read names. A source admitted at a depth
    /// of `depth` or more fits the bound from here too, so the pass skips it; a source reached deeper is
    /// checked again, so each cited key is read at most once for each depth.
    fn check_cited(
        &self,
        note: &Note,
        depth: usize,
        reader: &Reader<'_>,
        pass: &mut Pass,
    ) -> Result<(), KernelError> {
        for source in &note.sources {
            if depth > NOTE_CHAIN_DEPTH {
                return Err(DENIED);
            }
            if pass
                .admitted
                .get(source)
                .is_some_and(|&reached| reached >= depth)
            {
                continue;
            }
            let cited = self.read_closure_row(source, reader, pass)?;
            if let Record::Note(next) = &cited {
                self.check_cited(next, depth + 1, reader, pass)?;
            }
            pass.admitted.insert(source.clone(), depth);
        }
        Ok(())
    }

    /// The scope records from `scope` to the root with their store versions, or `None` when a scope of the
    /// chain is absent or ill-formed, the chain returns to a scope it holds, or the walk reaches the store's own
    /// scope [`ScopeId::STORE`]. `rows` gains the key and version of each scope the walk loaded, `None` for an
    /// absent one; the walk stops at the store's id before it loads that row.
    pub(crate) fn scope_chain(
        &self,
        scope: ScopeId,
        rows: &mut Vec<(Key, Option<u64>)>,
    ) -> Result<Option<Vec<(Scope, u64)>>, KernelError> {
        let (mut chain, mut seen, mut next) = (Vec::new(), BTreeSet::new(), Some(scope));
        while let Some(id) = next {
            if id == ScopeId::STORE || !seen.insert(id) {
                return Ok(None);
            }
            let key = Key::Scope(id);
            let loaded = self.load::<Scope>(&key)?;
            rows.push((key, loaded.as_ref().map(|(_, version)| *version)));
            let Some((record, version)) = loaded.filter(|(record, _)| record.is_well_formed())
            else {
                return Ok(None);
            };
            next = record.parent;
            chain.push((record, version));
        }
        Ok(Some(chain))
    }

    /// The store's scope with its store version, `None` where no pause was ever written. A row at the key
    /// whose fields other than `created_at` and `paused_at` differ from [`Scope::store`]'s is `Unavailable`,
    /// so `claim`, bind, the mark and `publish_denial` judge the pause from the store's own record shape alone.
    pub(crate) fn load_store_scope(&self) -> Result<Option<(Scope, u64)>, KernelError> {
        let loaded = self.load::<Scope>(&Key::Scope(ScopeId::STORE))?;
        if let Some((scope, _)) = &loaded
            && !is_canonical_store(scope)
        {
            return Err(KernelError::Unavailable);
        }
        Ok(loaded)
    }

    /// After a successful store scope read, `unpaused_store` returns `KernelError::Paused` if the row has `paused_at`
    /// set. Otherwise `unpaused_store` returns `Ok(expect_of(Some(version)))` for an existing row or
    /// `Ok(expect_of(None))` for a missing row.
    pub(crate) fn unpaused_store(&self) -> Result<Expect, KernelError> {
        match self.load_store_scope()? {
            Some((scope, _)) if scope.paused_at.is_some() => Err(KernelError::Paused),
            store => Ok(expect_of(store.map(|(_, version)| version))),
        }
    }

    pub(crate) fn last_conflict(&self, key: Key) -> KernelError {
        if key != Key::Scope(ScopeId::STORE) {
            return KernelError::Contended;
        }
        self.unpaused_store()
            .err()
            .unwrap_or(KernelError::Contended)
    }

    /// Judges the pause of `scope`'s chain from `store`, the store's scope as the caller read it, and the chain
    /// walk that follows that read. `rows` gains the store's scope and then each scope the walk loaded, each with
    /// its version or as absent, so the caller guards every row the judgment rests on. For a chain the walk
    /// cannot resolve only the store's pause counts: a time on a scope loaded before the walk stopped pauses
    /// nothing.
    pub(crate) fn judged_chain(
        &self,
        store: Option<&(Scope, u64)>,
        scope: ScopeId,
        rows: &mut Vec<(Key, Option<u64>)>,
    ) -> Result<Judged, KernelError> {
        rows.push((
            Key::Scope(ScopeId::STORE),
            store.map(|(_, version)| *version),
        ));
        let chain = self.scope_chain(scope, rows)?;
        let held = |(scope, _): &(Scope, u64)| scope.paused_at.is_some();
        let paused = store.is_some_and(held) || chain.iter().flatten().any(held);
        Ok(Judged { paused, chain })
    }
}

impl Kernel {
    /// A run's one path to ask for a change to a scope or a judge record. It refuses an absent task with
    /// `NotFound`, a cancelled task with `TaskCancelled`, a lease the fence refuses with `NotLeased` or
    /// `LeaseLost`, a task that is not `Running` with `IllegalTransition`, and every other request with
    /// `Denied(Oversight)`, whatever its target and payload. It reads neither and writes nothing.
    pub fn propose_change(
        &self,
        lease: &Lease,
        request: ChangeRequest,
    ) -> Result<CorrelationId, KernelError> {
        drop(request);
        self.running(lease)?;
        Err(KernelError::Denied(DenialKind::Oversight))
    }
}

use tod_core::verbs::Denial;

impl Kernel {
    /// The read returns the first hold, pause, chain or publish denial for a send of `task` to `to`. If the task
    /// row holds both `exposed` and `read_private`, the read returns `Denial::Hold` before reading any scope.
    /// A failed chain-row `get` returns `Unavailable` even when the store is paused.
    /// If the store's scope row has the store's record shape and a `paused_at` time, the read returns
    /// `Denial::Paused` with `ScopeId::STORE`. If the chain does not resolve, it returns `Denial::Chain`. If a
    /// scope of the resolved chain has a `paused_at` time, it returns `Denial::Paused` with the first such scope
    /// from the task's own. If a scope of the resolved, unpaused chain lacks `to`, it returns `Denial::Publish`
    /// with the first such scope from the task's own and the chain's effective publish set. A task with no
    /// stored row answers `NotFound` with the task's key. The hold reads the same two facts as the gate's defer
    /// of a held task.
    ///
    /// The host confirms row versions through the record store's `get` and retries the pass if a version
    /// changes. If a version changes on every one of the `ATTEMPTS` passes, the read returns `Contended`.
    ///
    /// `Ok(None)` means the chain resolved, the store's scope and each scope of the chain held no `paused_at`
    /// time, every scope of the chain granted `to`, and the task row held at most one of `exposed` and
    /// `read_private` on the versions the pass confirmed. `dispatch` also judges the task's state, its lease and
    /// the operation, such as the header of a send to `owner`, and a later write can change the gate's decision
    /// before dispatch.
    pub fn publish_denial(
        &self,
        task: TaskId,
        to: &DestinationId,
    ) -> Result<Option<Denial>, KernelError> {
        self.attempt(|| {
            let key = Key::Task(task);
            let (row, version) = self.fetch::<Task>(key.clone())?;
            let mut rows = vec![(key, Some(version))];
            let answer = if row.exposed && row.read_private {
                Some(Denial::Hold)
            } else {
                let store = self.load_store_scope()?;
                let judged = self.judged_chain(store.as_ref(), row.scope, &mut rows)?;
                let paused = store
                    .iter()
                    .chain(judged.chain.iter().flatten())
                    .find(|(scope, _)| scope.paused_at.is_some())
                    .map(|(scope, _)| scope.id);
                debug_assert_eq!(
                    paused.is_some(),
                    judged.paused,
                    "the read's paused scope {paused:?} against judged_chain's flag, for the chain of {:?}",
                    row.scope
                );
                match (paused, judged.chain) {
                    (Some(scope), _) => Some(Denial::Paused { scope }),
                    (None, None) => Some(Denial::Chain),
                    (None, Some(chain)) => publish_rule(&chain, to),
                }
            };
            if !self.unchanged(&rows)? {
                return Ok(Plan::Retry);
            }
            Ok(Plan::Done(answer))
        })
    }
}

/// The publish rule's answer over a resolved `chain`: the first scope that lacks `to`, with the destinations
/// that every scope of the chain grants, or `None` where every scope grants `to`.
fn publish_rule(chain: &[(Scope, u64)], to: &DestinationId) -> Option<Denial> {
    let grants = |candidate: &DestinationId| {
        chain
            .iter()
            .all(|(scope, _)| scope.authority.can_publish(candidate))
    };
    let (lacking, _) = chain
        .iter()
        .find(|(scope, _)| !scope.authority.can_publish(to))?;
    let allowed = lacking
        .authority
        .publish_set()
        .filter(|&candidate| grants(candidate));
    Some(Denial::Publish {
        scope: lacking.id,
        allowed: allowed.cloned().collect(),
    })
}

#[cfg(test)]
mod tests {
    use tod_core::records::{
        Authority, Budget, CompartmentId, Cost, DestinationId, Scope, ScopeId, Serves, Task,
        TaskId, Timestamp,
    };

    use super::{Admission, admission};

    type Judge = fn(Option<Vec<(Scope, u64)>>, &Task, &DestinationId) -> Admission;

    #[test]
    fn admission_judges_the_chain_it_is_handed() {
        let judge: Judge = admission;
        let at = Timestamp::from_millis(1);
        let to = DestinationId::new("tracker").unwrap();
        let id = ScopeId::mint(at, 3).unwrap();
        let budget = Budget::capped_at(Cost::from_billionths(1));
        let granted = Authority::empty().with_publish(to.clone());
        let open = Scope::new(id, granted, budget, CompartmentId::of(id), at);
        let closed = Scope::new(id, Authority::empty(), budget, CompartmentId::of(id), at);
        let chain = |scope: &Scope| Some(vec![(scope.clone(), 4)]);
        let mut task = Task::new(
            TaskId::mint(at, 2).unwrap(),
            Serves::Goal,
            id,
            CompartmentId::of(id),
            at,
        );
        for both in [false, true] {
            (task.exposed, task.read_private) = (both, both);
            assert!(
                matches!(judge(None, &task, &to), Admission::Block),
                "{both}"
            );
            assert!(
                matches!(judge(chain(&closed), &task, &to), Admission::Block),
                "{both}"
            );
            let answer = judge(chain(&open), &task, &to);
            match answer {
                Admission::Allow(held) if !both => assert_eq!(held, vec![(open.clone(), 4)]),
                Admission::Defer if both => {}
                Admission::Allow(_) | Admission::Block | Admission::Defer => {
                    panic!(
                        "both facts {both}: a granted chain answers Allow without both facts and Defer with them"
                    )
                }
            }
        }
    }
}
