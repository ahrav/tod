//! `Kernel::identity` distinguishes workspaces by root id even when roots in the same store share names,
//! aliases and purposes. Organization A holds roots `a1` and `a2`; organization B holds root `b`.

use std::collections::BTreeSet;
use std::sync::Arc;

use tod_core::identity::Identity;
use tod_core::port_error::PortErrorKind;
use tod_core::ports::record_store::{
    Expect, InMemoryRecordStore, Record, RecordStore, Transaction,
};
use tod_core::records::{
    Alias, AliasSet, Authority, CompartmentId, ContentHash, DeliveryId, DeliveryKey, Event,
    EventId, EventKind, Key, Purpose, Scope, ScopeId, ScopeName, ScopeState, Serves, SourceId,
    Subject, SubjectId, SubjectKind, Task, TaskId, WorkerId,
};
use tod_kernel::{DenialKind, Kernel, KernelError};

mod support;
#[path = "support/uncalled.rs"]
mod uncalled;

use support::{Hooked, NoScan, Rig, assert_refused, peer_put, snapshot};

const READ: KernelError = KernelError::Denied(DenialKind::Read);
const GETS_ALONE: &str = "the identity read calls no port but the record store's two point reads";

/// The rig's kernel runs the gate's reads over `store`, and `reader` restricts the identity read to the record
/// store calls `get` and `task_row` on `handle`. `table` specifies each task's expected workspace root and principal scope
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

    fn identity(&self, task: TaskId) -> Identity {
        let held = || (snapshot(self.rig.observer()), self.handle.commits());
        let before = held();
        let identity = self.reader.identity(task).unwrap();
        assert_eq!(held(), before, "the read of {task:?} writes nothing");
        identity
    }

    fn pair(&self, task: TaskId) -> (ScopeId, ScopeId) {
        let identity = self.identity(task);
        (identity.workspace().scope(), identity.principal().scope())
    }

    fn hooked(&self) -> (Arc<Hooked>, Kernel) {
        let store = Hooked::over(self.rig.worker_store());
        let only = uncalled::GetOnly::over(GETS_ALONE, store.clone());
        let worker = WorkerId::mint(self.rig.at(), self.rig.draw()).unwrap();
        let kernel = Kernel::new(uncalled::ports(GETS_ALONE, only), worker);
        (store, kernel)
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
        let call = || self.reader.identity(task);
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
    let scopes = principals.map(|scope| world.scope(scope));
    for hidden in [&scopes[1], &scopes[2]] {
        let compartment = CompartmentId::of(hidden.id);
        assert_eq!(hidden.compartment, compartment);
        assert!(
            scopes
                .iter()
                .all(|scope| !scope.authority.can_read(compartment))
        );
    }
    world.rig.kernel.claim(t_a1g).unwrap();
    world.assert_table();
    let (mut held, _) = world.rig.task(t_a1g);
    assert!(held.lease_holder.is_some() && held.lease_expires_at.is_some());
    (held.exposed, held.read_private) = (true, true);
    world.plant(Record::Task(held));
    world.assert_table();
    let mut renamed = world.scope(world.roots[0]);
    renamed.name = ScopeName::new("renamed").unwrap();
    renamed.aliases = AliasSet::new([Alias::new("elsewhere").unwrap()]).unwrap();
    renamed.purpose = Some(Purpose::new("another purpose").unwrap());
    (renamed.state, renamed.paused_at) = (ScopeState::Archived, Some(world.rig.at()));
    world.plant(Record::Scope(renamed));
    world.assert_table();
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
    let [gone, orphan, x, y, bent, under_bent, under_store] =
        [0; 7].map(|_| ScopeId::mint(at, rig.draw()).unwrap());
    let child = |id, parent| rig.scope_record(id, Some(parent), &[a1]);
    let mut ill_formed = rig.scope_record(bent, None, &[a1]);
    ill_formed.scope = a1;
    let mut planted = vec![child(orphan, gone), child(x, y), child(y, x), ill_formed];
    planted.extend([child(under_bent, bent), Scope::store(at)]);
    planted.push(child(under_store, ScopeId::STORE));
    for row in planted {
        world.plant(Record::Scope(row));
    }
    let scopes = [gone, orphan, x, bent, under_bent, under_store];
    for scope in scopes.into_iter().chain([ScopeId::STORE]) {
        let task = task_at(scope);
        world.plant(Record::Task(task.clone()));
        world.denied_identity(READ, task.id);
    }
    world.assert_table();
    let mut paused = world.scope(ScopeId::STORE);
    paused.paused_at = Some(at);
    world.plant(Record::Scope(paused));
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
    let served = [
        (t_a1, Key::Subject(sa1)),
        (t_b, Key::Subject(sb)),
        (t_a1, Key::Event(ea1)),
        (t_b, Key::Event(eb)),
    ];
    for (task, key) in served {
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
    let stored = world.rig.row(&sa1).into_record();
    assert_eq!(kernel.read(t_a2, &sa1), Ok(stored.clone()));
    let mut narrowed = world.scope(world.roots[1]);
    narrowed.authority = Authority::empty();
    world.plant(Record::Scope(narrowed));
    world.denied_read(t_a2, sa1.clone());
    world.denied_read(t_a2, Key::Task(t_a2));
    assert_eq!((world.identity(t_a1), world.identity(t_a2)), before);
    assert_eq!(kernel.read(t_a1, &sa1), Ok(stored));
    world.assert_table();
}

#[test]
fn a_row_that_moves_inside_a_pass_is_read_again() {
    let world = World::new();
    let (rig, a1) = (&world.rig, world.roots[0]);
    let (at, home) = (rig.at(), CompartmentId::of(a1));
    let (store, reader) = world.hooked();
    let pair = |task: TaskId| {
        let answer = reader.identity(task)?;
        Ok::<_, KernelError>((answer.workspace().scope(), answer.principal().scope()))
    };
    let mint = || TaskId::mint(at, rig.draw()).unwrap();
    let task_at = |scope| Task::new(mint(), Serves::Goal, scope, home, at);
    let denied = |task: &Task| {
        world.plant(Record::Task(task.clone()));
        world.denied_identity(READ, task.id);
    };
    let [x, y, z] = [0; 3].map(|_| ScopeId::mint(at, rig.draw()).unwrap());
    let child = |id, parent| rig.scope_record(id, parent, &[a1]);
    let (mut bent_child, mut bent_root) = (child(x, Some(y)), child(y, None));
    (bent_child.scope, bent_root.scope) = (a1, a1);
    world.plant(Record::Scope(child(x, Some(y))));
    world.plant(Record::Scope(bent_root));
    let mixed = task_at(x);
    denied(&mixed);
    let version = |scope| Expect::Version(rig.row(&Key::Scope(scope)).version());
    let swap = Transaction::new()
        .put(Record::Scope(bent_child), version(x))
        .put(Record::Scope(child(y, None)), version(y));
    let peer = rig.worker_store();
    store.after_get(Key::Scope(x), move || assert_eq!(peer.commit(swap), Ok(())));
    let answer = reader.identity(mixed.id);
    assert_eq!(answer, Err(READ), "no instant of the store holds (y, x)");
    world.denied_identity(READ, mixed.id);
    let mut late = task_at(a1);
    late.lease_holder = Some(WorkerId::mint(at, rig.draw()).unwrap());
    denied(&late);
    late.lease_holder = None;
    let lease_cleared = peer_put(rig, Record::Task(late.clone()));
    store.after_get(Key::Task(late.id), lease_cleared);
    assert_eq!(pair(late.id), Ok((a1, a1)), "a task row that moved");
    let orphan = task_at(z);
    denied(&orphan);
    let appears = peer_put(rig, Record::Scope(child(z, Some(a1))));
    store.after_get(Key::Scope(z), appears);
    assert_eq!(pair(orphan.id), Ok((a1, z)), "a scope key that was absent");
    assert_eq!(store.ran().after_get, 3, "each commit ran inside a pass");
    world.assert_table();
}

#[test]
fn a_failed_read_answers_unavailable() {
    let world = World::new();
    let (store, reader) = world.hooked();
    let (t_a1c, a1) = (world.table[1].0, Key::Scope(world.roots[0]));
    let (failed, down) = (Err(KernelError::Unavailable), PortErrorKind::Unavailable);
    store.fail_get_of(Key::Task(t_a1c), down);
    assert_eq!(reader.identity(t_a1c), failed, "the load of the task row");
    store.fail_get_of(a1.clone(), down);
    assert_eq!(reader.identity(t_a1c), failed, "the load of a chain row");
    let arm = store.clone();
    store.after_get(a1.clone(), move || arm.fail_get_of(a1, down));
    assert_eq!(reader.identity(t_a1c), failed, "the comparison's read");
    assert_eq!((store.ran().read_faults, store.ran().after_get), (3, 1));
    world.assert_table();
}
