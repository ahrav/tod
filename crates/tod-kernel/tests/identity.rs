//! `Kernel::identity` distinguishes workspaces by root id even when roots in the same store share names,
//! aliases and purposes. Organization A holds roots `a1` and `a2`; organization B holds root `b`.

use std::collections::BTreeSet;
use std::sync::Arc;

use tod_core::identity::Identity;
use tod_core::ports::record_store::{InMemoryRecordStore, Record};
use tod_core::records::{
    Alias, AliasSet, Authority, CompartmentId, ContentHash, DeliveryId, DeliveryKey, Event,
    EventId, EventKind, Key, Purpose, Scope, ScopeId, ScopeName, Serves, SourceId, Subject,
    SubjectId, SubjectKind, Task, TaskId, WorkerId,
};
use tod_kernel::{DenialKind, Kernel, KernelError};

mod support;
#[path = "support/uncalled.rs"]
mod uncalled;

use support::{NoScan, Rig, assert_refused, snapshot};

const READ: KernelError = KernelError::Denied(DenialKind::Read);
const GETS_ALONE: &str = "the identity read calls no port but the record store's get";

/// The rig's kernel runs the gate's reads over `store`, and `reader` restricts the identity read to record
/// store `get` calls on `handle`. `table` specifies each task's expected workspace root and principal scope
/// independently of `Kernel::identity`.
struct World {
    rig: Rig,
    store: Arc<NoScan>,
    reader: Kernel,
    handle: Arc<InMemoryRecordStore>,
    roots: [ScopeId; 3],
    table: [(TaskId, ScopeId, ScopeId); 7],
    subjects: [SubjectId; 2],
    events: [(EventId, ContentHash); 2],
}

impl World {
    fn new() -> Self {
        let (rig, store) = Rig::over(NoScan::over);
        let handle = Arc::new(rig.worker_store());
        let only = uncalled::GetOnly::over(GETS_ALONE, handle.clone());
        let worker = WorkerId::mint(rig.at(), rig.draw()).unwrap();
        let reader = Kernel::new(uncalled::ports(GETS_ALONE, only), worker);
        let (at, home) = (rig.at(), CompartmentId::of);
        let id = || ScopeId::mint(at, rig.draw()).unwrap();
        let (a1, a1c, a1g, a2, b, bc) = (rig.scope, id(), id(), id(), id(), id());
        let tree = [
            (a1, None, vec![a1]),
            (a1c, Some(a1), vec![a1]),
            (a1g, Some(a1c), vec![a1]),
            (a2, None, vec![a2, a1]),
            (b, None, vec![b]),
            (bc, Some(b), vec![b]),
        ];
        let aliases = ["payments", "/srv/app"].map(|alias| Alias::new(alias).unwrap());
        for (scope, parent, reads) in tree {
            let mut row = rig.scope_record(scope, parent, &reads);
            row.name = ScopeName::new(if parent.is_none() { "ops" } else { "dev" }).unwrap();
            if parent.is_none() {
                row.aliases = AliasSet::new(aliases.clone()).unwrap();
                row.purpose = Some(Purpose::new("runs the payments service").unwrap());
            }
            rig.put(Record::Scope(row));
        }
        let service = SubjectKind::new("service").unwrap();
        let subject = |root: ScopeId| {
            let id = SubjectId::mint(at, rig.draw()).unwrap();
            let mut row = Subject::new(id, service.clone(), root, home(root), at);
            row.aliases = vec![Alias::new("svc/render").unwrap()];
            rig.put(Record::Subject(row));
            id
        };
        let subjects = [subject(a1), subject(b)];
        // The distinct sources give the events distinct delivery ids despite their shared key `d-1`.
        let blobs = rig.ports.ports().blob_store;
        let key = DeliveryKey::new("d-1").unwrap();
        let event = |root: ScopeId, source: &str, payload: &[u8]| {
            let hash = blobs.put(home(root), payload).unwrap();
            let id = EventId::mint(at, rig.draw()).unwrap();
            let delivery = DeliveryId::new(SourceId::new(source).unwrap(), key.clone());
            let kind = EventKind::new("build").unwrap();
            let row = Event::new(id, delivery, kind, hash, root, home(root), at);
            rig.put(Record::Event(row));
            (id, hash)
        };
        let events = [event(a1, "ci", b"PA"), event(b, "ci-b", b"PB")];
        let task = |scope, compartment| {
            let id = TaskId::mint(at, rig.draw()).unwrap();
            let row = Task::new(id, Serves::Goal, scope, home(compartment), at);
            rig.put(Record::Task(row));
            id
        };
        let t_b = task(b, b);
        let t2 = TaskId::mint(at, rig.draw()).unwrap();
        let mut row = Task::new(t2, Serves::Finding(subjects[1]), a1g, home(a1g), at);
        row.parent_task = Some(t_b);
        rig.put(Record::Task(row));
        let (t_a1, t_a1c, t_a1g) = (task(a1, a1), task(a1c, a1), task(a1g, a1));
        let (t_a2, t_bc) = (task(a2, a2), task(bc, b));
        let table = [
            (t_a1, a1, a1),
            (t_a1c, a1, a1c),
            (t_a1g, a1, a1g),
            (t2, a1, a1g),
            (t_a2, a2, a2),
            (t_b, b, b),
            (t_bc, b, bc),
        ];
        let roots = [a1, a2, b];
        Self {
            rig,
            store,
            reader,
            handle,
            roots,
            table,
            subjects,
            events,
        }
    }

    /// `unchanged` returns the result of `call` after asserting that the store snapshot and both commit counts
    /// match their values before the call.
    fn unchanged<T>(&self, call: impl FnOnce() -> T) -> T {
        let commits = || (self.handle.commits(), self.store.records().commits());
        let before = (snapshot(self.rig.observer()), commits());
        let answer = call();
        assert_eq!((snapshot(self.rig.observer()), commits()), before);
        answer
    }

    fn identity(&self, task: TaskId) -> Identity {
        self.unchanged(|| self.reader.identity(task)).unwrap()
    }

    fn pair(&self, task: TaskId) -> (ScopeId, ScopeId) {
        let identity = self.identity(task);
        (identity.workspace().scope(), identity.principal().scope())
    }

    #[track_caller]
    fn assert_table(&self) {
        for (task, root, principal) in self.table {
            assert_eq!(self.pair(task), (root, principal), "{task:?}");
        }
    }

    fn plant(&self, record: Record) {
        self.rig.put(record.clone());
        assert_eq!(self.rig.row(&record.key()).into_record(), record);
    }

    fn scope(&self, id: ScopeId) -> Scope {
        match self.rig.row(&Key::Scope(id)).into_record() {
            Record::Scope(scope) => scope,
            other => panic!("{other:?} under a scope key"),
        }
    }

    #[track_caller]
    fn denied_identity(&self, want: KernelError, task: TaskId) {
        let (observer, destination) = (self.rig.observer(), &self.rig.destination);
        let call = || self.unchanged(|| self.reader.identity(task));
        assert_refused(observer, &self.handle, destination, want, call);
    }

    #[track_caller]
    fn denied_read(&self, task: TaskId, key: Key) {
        let (observer, destination) = (self.rig.observer(), &self.rig.destination);
        let call = || self.rig.kernel.read(task, &key);
        assert_refused(observer, self.store.records(), destination, READ, call);
    }
}

#[test]
fn every_task_names_one_execution_workspace() {
    let world = World::new();
    world.assert_table();
    let [t_a1, _, t_a1g, t2, t_a2, t_b, _] = world.table.map(|(task, ..)| task);
    let answers = world.table.map(|(task, ..)| world.identity(task));
    let workspaces = answers.map(|answer| answer.workspace().scope());
    let principals = answers.map(|answer| answer.principal().scope());
    assert_eq!(BTreeSet::from(workspaces), BTreeSet::from(world.roots));
    assert_eq!(BTreeSet::from(principals).len(), 6);
    assert_eq!(world.identity(t_a1g), world.identity(t2));
    for (workspace, principal) in [t_a1, t_a2, t_b].map(|task| world.pair(task)) {
        assert_eq!(workspace.to_bytes(), principal.to_bytes());
    }
    for hidden in [principals[1], principals[2]] {
        assert_eq!(world.scope(hidden).compartment, CompartmentId::of(hidden));
    }
}

#[test]
fn a_task_without_a_resolved_chain_is_denied() {
    let world = World::new();
    let (rig, a1) = (&world.rig, world.roots[0]);
    let (at, home) = (rig.at(), CompartmentId::of(a1));
    let task_at = |scope| {
        let id = TaskId::mint(at, rig.draw()).unwrap();
        Task::new(id, Serves::Goal, scope, home, at)
    };
    let absent = task_at(a1).id;
    world.denied_identity(KernelError::NotFound(Key::Task(absent)), absent);
    let mut ill = task_at(a1);
    ill.lease_holder = Some(WorkerId::mint(at, rig.draw()).unwrap());
    world.plant(Record::Task(ill.clone()));
    world.denied_identity(READ, ill.id);
    let [gone, x, y, bent, under_store] = [0; 5].map(|_| ScopeId::mint(at, rig.draw()).unwrap());
    let scope = |id, parent| rig.scope_record(id, Some(parent), &[a1]);
    let mut ill_formed = rig.scope_record(bent, None, &[a1]);
    ill_formed.scope = a1;
    let mut planted = vec![scope(x, y), scope(y, x), ill_formed, Scope::store(at)];
    planted.push(scope(under_store, ScopeId::STORE));
    for row in planted {
        world.plant(Record::Scope(row));
    }
    for scope in [gone, x, bent, under_store, ScopeId::STORE] {
        let task = task_at(scope);
        world.plant(Record::Task(task.clone()));
        world.denied_identity(READ, task.id);
    }
    world.assert_table();
}

#[test]
fn two_organizations_with_equal_names_read_nothing_of_each_other() {
    let world = World::new();
    let ([sa1, sb], [(ea1, pa), (eb, pb)]) = (world.subjects, world.events);
    let [t_a1, _, _, _, t_a2, t_b, _] = world.table.map(|(task, ..)| task);
    world.denied_read(t_a1, Key::Subject(sb));
    world.denied_read(t_b, Key::Subject(sa1));
    world.denied_read(t_a1, Key::Event(eb));
    world.denied_read(t_b, Key::Event(ea1));
    let [a1, _, b] = world.roots.map(CompartmentId::of);
    let blobs = world.rig.ports.ports().blob_store;
    assert_ne!(pa, pb);
    assert_eq!(blobs.get(a1, &pb), Ok(None));
    assert_eq!(blobs.get(b, &pa), Ok(None));
    assert_eq!(blobs.get(a1, &pa), Ok(Some(b"PA".to_vec())));
    assert_eq!(blobs.get(b, &pb), Ok(Some(b"PB".to_vec())));
    for (task, subject) in [(t_a1, sa1), (t_b, sb)] {
        let key = Key::Subject(subject);
        let stored = world.rig.row(&key).into_record();
        assert_eq!(world.rig.kernel.read(task, &key), Ok(stored));
    }
    let workspace = |task| world.identity(task).workspace();
    assert_ne!(workspace(t_a1), workspace(t_b));
    assert_ne!(workspace(t_a2), workspace(t_b));
}

#[test]
fn a_revoked_access_denies_the_next_read_and_keeps_the_identity() {
    let world = World::new();
    let [t_a1, _, _, _, t_a2, ..] = world.table.map(|(task, ..)| task);
    let (sa1, kernel) = (Key::Subject(world.subjects[0]), &world.rig.kernel);
    let before = (world.identity(t_a1), world.identity(t_a2));
    assert!(matches!(kernel.read(t_a2, &sa1), Ok(Record::Subject(_))));
    let mut narrowed = world.scope(world.roots[1]);
    narrowed.authority = Authority::empty();
    world.plant(Record::Scope(narrowed));
    world.denied_read(t_a2, sa1.clone());
    assert_eq!((world.identity(t_a1), world.identity(t_a2)), before);
    assert!(matches!(kernel.read(t_a1, &sa1), Ok(Record::Subject(_))));
    world.assert_table();
}
