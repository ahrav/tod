use std::collections::BTreeSet;

use tod_core::ports::record_store::Record;
use tod_core::ports::retrieval::{Fault, Hit, Logged, MemoryKey, Refusal, Revision};
use tod_core::records::{Cause, Key};
use tod_kernel::{Gap, GapKind, GatherQuery, Gathered, Item, KernelError, Reason, Retention};

#[path = "support/retrieval.rs"]
mod retrieval;
mod support;

use retrieval::{TOKEN, Twist, World, name};

const ABSENT: GapKind = GapKind::Unavailable(Reason::Absent);
const OFF: GapKind = GapKind::Unavailable(Reason::SwitchedOff);
const OUT: GapKind = GapKind::Unavailable(Reason::Unavailable);
const DROPPED: GapKind = GapKind::Unavailable(Reason::Dropped);
const ENDED: GapKind = GapKind::Unavailable(Reason::Ended);

fn gaps(pairs: &[(&str, GapKind)]) -> BTreeSet<Gap> {
    let gap = |(source, kind): &(&str, GapKind)| Gap {
        source: name(source),
        kind: *kind,
    };
    pairs.iter().map(gap).collect()
}

fn lacking(pairs: &[(&str, GapKind)]) -> Gathered {
    holding(vec![], pairs)
}

fn holding(items: Vec<Item>, pairs: &[(&str, GapKind)]) -> Gathered {
    Gathered::Partial {
        items,
        more: false,
        gaps: gaps(pairs),
    }
}

fn item(source: &str, (key, revision): &(MemoryKey, Revision)) -> Item {
    Item {
        source: name(source),
        key: key.clone(),
        revision: revision.clone(),
    }
}

#[track_caller]
fn partial(world: &World, retriever: &tod_kernel::Retriever, query: &GatherQuery) -> BTreeSet<Gap> {
    let called = world.call(retriever, query);
    let result = called.result.expect("a result");
    let gaps = result
        .whole()
        .expect_err("a Partial gives its gaps")
        .clone();
    assert!(matches!(result, Gathered::Partial { .. }), "{result:?}");
    gaps
}

#[test]
fn with_no_provider_wired_each_asked_source_is_absent_and_one_gap_entry_stands() {
    let world = World::new();
    let retriever = world.retriever(false);
    retriever.enable();
    let called = world.call(&retriever, &world.query(&["refs", "memo"]));
    let gaps = [("memo", ABSENT), ("refs", ABSENT)];
    assert_eq!(
        called.result,
        Ok(lacking(&gaps)),
        "the gaps order by source name"
    );
    let [entry] = &called.entries[..] else {
        panic!("one gap entry")
    };
    assert_eq!(
        (entry.task, entry.run, entry.kind.as_str()),
        (world.lease.task, world.run, "retrieval-gap")
    );
    assert_eq!(
        called.payloads,
        ["retrieval-gap 1\nmemo unavailable absent\nrefs unavailable absent\n"]
    );
    assert_eq!(world.logged(), Vec::<&str>::new());
    world.quiet();
}

#[test]
fn the_switch_starts_off_only_enable_turns_it_on_and_a_new_retriever_is_off() {
    let world = World::new();
    let query = world.query(&["memo"]);
    let retriever = world.retriever(true);
    let called = world.call(&retriever, &query);
    assert_eq!(called.result, Ok(lacking(&[("memo", OFF)])));
    assert_eq!(
        called.payloads,
        ["retrieval-gap 1\nmemo unavailable switched-off\n"]
    );
    assert_eq!(
        world.logged(),
        Vec::<&str>::new(),
        "no request leaves while the switch is off"
    );
    world.quiet();
    retriever.enable();
    let _ = world.call(&retriever, &query);
    assert_eq!(
        world.logged(),
        ["bind", "find"],
        "the enabled switch reaches the provider"
    );
    let again = world.retriever(true);
    assert_eq!(
        world.call(&again, &query).result,
        Ok(lacking(&[("memo", OFF)]))
    );
    assert_eq!(
        world.logged(),
        ["bind", "find"],
        "a second retriever over the same handle starts off"
    );
    retriever.disable();
    assert_eq!(
        world.call(&retriever, &query).result,
        Ok(lacking(&[("memo", OFF)]))
    );
}

#[test]
fn an_unavailable_provider_answers_the_bind_and_no_find_follows() {
    let world = World::new();
    world.provider.set_available(false);
    let retriever = world.on();
    let gaps = partial(&world, &retriever, &world.query(&["memo", "refs"]));
    assert_eq!(gaps, self::gaps(&[("memo", OUT), ("refs", OUT)]));
    assert_eq!(world.logged(), ["bind"], "the outage answered the one Bind");
    world.quiet();
    world.provider.set_available(true);
    let _ = world.record("memo", "key-1", TOKEN);
    let called = world.call(&retriever, &world.query(&["memo"]));
    assert!(
        matches!(called.result, Ok(Gathered::Whole { .. })),
        "the next call reaches the provider"
    );
    assert_eq!(world.logged(), ["bind", "bind", "find"]);
}

#[test]
fn a_disable_inside_a_call_drops_the_reply_and_no_key_of_it_stands() {
    for (operation, logged) in [("bind", &["bind"][..]), ("find", &["bind", "find"])] {
        let world = World::new();
        let planted = world.record("memo", "key-pzqxv", &format!("a {TOKEN} note"));
        let retriever = std::sync::Arc::new(world.on());
        let held = retriever.clone();
        world.on_call(operation, move || held.disable());
        let called = world.call(&retriever, &world.query(&["memo", "refs"]));
        assert_eq!(called.result, Ok(lacking(&[("memo", OFF), ("refs", OFF)])));
        assert_eq!(
            world.logged(),
            logged,
            "the hook ran inside the {operation}"
        );
        let text = format!("{:?}{:?}", called.result, world.stores());
        assert!(
            !text.contains(planted.0.as_str()),
            "no key of the dropped reply stands"
        );
        world.quiet();
    }
}

#[test]
fn a_disable_while_the_identity_is_read_sends_no_bind() {
    let world = World::new();
    let retriever = std::sync::Arc::new(world.on());
    let held = retriever.clone();
    world
        .store
        .after_get(Key::Scope(world.rig.scope), move || held.disable());
    let called = world.call(&retriever, &world.query(&["memo", "temp"]));
    let transient = GapKind::Withheld(Retention::Transient);
    assert_eq!(
        called.result,
        Ok(lacking(&[("memo", OFF), ("temp", transient)]))
    );
    assert_eq!(
        world.logged(),
        Vec::<&str>::new(),
        "no request leaves behind the disable"
    );
    assert_eq!(
        world.store.ran().after_get,
        1,
        "the hook ran inside the identity's reads"
    );
}

fn lose(world: &World, cancel: bool) -> (KernelError, Box<dyn FnOnce() + Send>) {
    world.rig.observer().advance(25_000);
    match cancel {
        true => (KernelError::TaskCancelled, Box::new(world.cancel())),
        false => (KernelError::LeaseLost, Box::new(world.take_lease())),
    }
}

#[test]
fn a_lease_lost_inside_a_call_returns_the_kernels_error_with_no_gap_entry() {
    for (operation, logged) in [("bind", &["bind"][..]), ("find", &["bind", "find"])] {
        for cancel in [true, false] {
            let world = World::new();
            let _ = world.record("memo", "key-1", TOKEN);
            let (want, step) = lose(&world, cancel);
            world.on_call(operation, step);
            let called = world.call(&world.on(), &world.query(&["memo"]));
            assert_eq!(called.result, Err(want), "{operation}");
            assert_eq!(
                world.logged(),
                logged,
                "the hook ran inside the {operation}"
            );
        }
    }
}

#[test]
fn the_lease_is_judged_ahead_of_the_switch_after_each_call() {
    for (operation, logged) in [("bind", &["bind"][..]), ("find", &["bind", "find"])] {
        let world = World::new();
        let retriever = std::sync::Arc::new(world.on());
        let (held, cancel, store) = (retriever.clone(), world.cancel(), world.store.clone());
        let task = Key::Task(world.lease.task);
        world.on_call(operation, move || {
            held.disable();
            store.after_get(task, cancel);
        });
        let called = world.call(&retriever, &world.query(&["memo"]));
        assert_eq!(
            called.result,
            Err(KernelError::TaskCancelled),
            "{operation}"
        );
        assert_eq!(world.logged(), logged, "{operation}");
        assert_eq!(
            world.store.ran().after_get,
            1,
            "the cancel landed behind the call's lease check"
        );
    }
}

#[test]
fn the_lease_is_judged_ahead_of_the_bind_and_ahead_of_the_result() {
    for (sources, logged) in [(&["memo"][..], 0), (&["temp"], 0), (&["memo"], 2)] {
        for cancel in [true, false] {
            let world = World::new();
            let _ = world.record("memo", "key-1", TOKEN);
            let (want, step) = lose(&world, cancel);
            let (store, task) = (world.store.clone(), Key::Task(world.lease.task));
            match logged {
                0 => world.store.after_get(Key::Scope(world.rig.scope), step),
                _ => world.on_call("find", move || store.after_get(task, step)),
            }
            let called = world.call(&world.on(), &world.query(sources));
            assert_eq!(called.result, Err(want), "{sources:?}");
            assert_eq!(world.logged().len(), logged, "{sources:?}");
            assert_eq!(world.store.ran().after_get, 1, "{sources:?}: the hook ran");
        }
    }
}

#[test]
fn a_lease_lost_ahead_of_the_call_is_answered_ahead_of_the_run() {
    for cancel in [true, false] {
        let world = World::new();
        let (want, step) = lose(&world, cancel);
        step();
        let unbegun = tod_core::records::RunId::mint(world.rig.at(), world.rig.draw()).unwrap();
        let retriever = world.on();
        let query = world.query(&["memo"]);
        let before = support::snapshot(world.rig.observer());
        assert_eq!(
            retriever.gather(&world.kernel, &world.lease, unbegun, &query),
            Err(want)
        );
        assert_eq!(
            support::snapshot(world.rig.observer()),
            before,
            "nothing is written"
        );
        assert!(world.logged().is_empty(), "no request leaves");
    }
}

fn bind_line(world: &World) -> String {
    let (workspace, principal) = (world.identity.workspace(), world.identity.principal());
    format!(
        "bind {} {}\n",
        hex(workspace.scope()),
        hex(principal.scope())
    )
}

#[test]
fn before_the_bind_an_unresolved_chain_or_a_task_away_from_home_is_denied_with_no_request() {
    let world = World::new();
    let rig = &world.rig;
    let mut root = rig.scope_record(rig.scope, None, &[]);
    root.parent = Some(tod_core::records::ScopeId::mint(rig.at(), rig.draw()).unwrap());
    rig.put(Record::Scope(root));
    let gaps = partial(&world, &world.on(), &world.query(&["memo", "unlisted"]));
    let denied = [("memo", GapKind::Denied), ("unlisted", GapKind::Denied)];
    assert_eq!(
        gaps,
        self::gaps(&denied),
        "an unresolved chain denies each asked source"
    );
    assert_eq!(world.logged(), Vec::<&str>::new(), "no request leaves");
    let gaps = partial(&world, &world.retriever(false), &world.query(&["memo"]));
    assert_eq!(
        gaps,
        self::gaps(&[("memo", ABSENT)]),
        "the provider stands first"
    );
    let world = World::new();
    let rig = &world.rig;
    rig.put(Record::Scope(rig.scope_record(rig.scope, None, &[])));
    assert!(
        world.kernel.identity(world.lease.task).is_ok(),
        "the identity stands"
    );
    let called = world.call(&world.on(), &world.query(&["memo", "refs"]));
    let denied = [("memo", GapKind::Denied), ("refs", GapKind::Denied)];
    assert_eq!(
        called.result,
        Ok(lacking(&denied)),
        "a root that does not read its home"
    );
    assert_eq!(
        called.payloads,
        ["retrieval-gap 1\nmemo denied\nrefs denied\n"]
    );
    assert_eq!(world.logged(), Vec::<&str>::new());
}

#[test]
fn a_task_in_a_compartment_of_its_own_is_offered_no_portable_memory() {
    let world = World::new();
    let rig = &world.rig;
    let child = tod_core::records::ScopeId::mint(rig.at(), rig.draw()).unwrap();
    rig.put(Record::Scope(rig.scope_record(
        child,
        Some(rig.scope),
        &[child, rig.scope],
    )));
    let mut task = rig.task(world.lease.task).0;
    task.scope = child;
    task.compartment = tod_core::records::CompartmentId::of(child);
    rig.put(Record::Task(task));
    assert!(
        world.kernel.identity(world.lease.task).is_ok(),
        "the identity stands"
    );
    let gaps = partial(&world, &world.on(), &world.query(&["memo", "refs"]));
    assert_eq!(
        gaps,
        self::gaps(&[("memo", GapKind::Denied), ("refs", GapKind::Denied)])
    );
    assert_eq!(
        world.logged(),
        Vec::<&str>::new(),
        "no request names either source"
    );
}

#[test]
fn a_gap_entry_stands_in_the_task_s_compartment_with_the_task_s_scope() {
    let world = World::new();
    let (lease, child) = world.rig.leased_apart();
    let run = tod_core::records::RunId::mint(world.rig.at(), world.rig.draw()).unwrap();
    world.rig.kernel.begin_run(&lease, run, &[]).unwrap();
    let task = world.rig.task(lease.task).0;
    assert_ne!(
        task.compartment,
        tod_core::records::CompartmentId::of(child)
    );
    let called = world.call_as(&world.retriever(true), &lease, run, &world.query(&["memo"]));
    assert_eq!(called.result, Ok(lacking(&[("memo", OFF)])));
    let [entry] = &called.entries[..] else {
        panic!("one gap entry")
    };
    let context = (entry.task, entry.run, entry.scope, entry.compartment);
    assert_eq!(context, (lease.task, run, child, task.compartment));
}

#[test]
fn a_transient_source_gets_no_request_and_an_unlisted_one_is_rejected() {
    let world = World::new();
    let key = world.record("memo", "key-1", TOKEN);
    let called = world.call(&world.on(), &world.query(&["memo", "temp", "unlisted"]));
    let withheld = GapKind::Withheld(Retention::Transient);
    let want = holding(
        vec![item("memo", &key)],
        &[("temp", withheld), ("unlisted", GapKind::Rejected)],
    );
    assert_eq!(called.result, Ok(want));
    let Some(Logged::Bind(bind)) = world.provider.requests().first().cloned() else {
        panic!()
    };
    assert_eq!(
        bind.sources,
        BTreeSet::from([name("memo")]),
        "the Bind names the durable source alone"
    );
    let payload = format!(
        "retrieval-gap 1\n{}temp withheld transient\nunlisted rejected\n",
        bind_line(&world)
    );
    assert_eq!(called.payloads, [payload]);
    let world = World::new();
    let called = world.call(&world.on(), &world.query(&["temp"]));
    assert_eq!(called.result, Ok(lacking(&[("temp", withheld)])));
    assert_eq!(
        called.payloads,
        ["retrieval-gap 1\ntemp withheld transient\n"],
        "no Bind, no bind line"
    );
    assert_eq!(world.logged(), Vec::<&str>::new(), "nothing is left to ask");
    let gaps = partial(&world, &world.retriever(false), &world.query(&["temp"]));
    assert_eq!(
        gaps,
        self::gaps(&[("temp", ABSENT)]),
        "the provider stands ahead of the class"
    );
}

#[test]
fn a_reference_only_source_is_found_and_its_hits_are_withheld() {
    let world = World::new();
    let durable = world.record("memo", "key-1", TOKEN);
    let _ = world.record("refs", "key-rqzvx", &format!("{TOKEN} xvqrz"));
    let (key, revision) = world.record("refs", "key-rqzvx", &format!("{TOKEN} xvqrz"));
    assert_eq!(
        revision.as_str(),
        "r2",
        "a revision that no durable hit holds"
    );
    let _ = world.record("temp", "key-tqzvx", &format!("{TOKEN} zvtqx"));
    let called = world.call(&world.on(), &world.query(&["memo", "refs", "temp"]));
    let reference = GapKind::Withheld(Retention::ReferenceOnly);
    let withheld = [
        ("refs", reference),
        ("temp", GapKind::Withheld(Retention::Transient)),
    ];
    assert_eq!(
        called.result,
        Ok(holding(vec![item("memo", &durable)], &withheld))
    );
    let [Logged::Bind(bind), Logged::Find(find)] = &world.provider.requests()[..] else {
        panic!()
    };
    assert_eq!(bind.sources, BTreeSet::from([name("memo"), name("refs")]));
    assert_eq!(find.sources, [name("memo"), name("refs")]);
    let lines = "refs withheld reference-only\ntemp withheld transient\n";
    assert_eq!(
        called.payloads,
        [format!("retrieval-gap 1\n{}{lines}", bind_line(&world))]
    );
    let text = format!(
        "{:?}{:?}{:?}",
        called.result,
        called.payloads,
        world.stores()
    );
    for hidden in [key.as_str(), revision.as_str(), "xvqrz", "zvtqx"] {
        assert!(!text.contains(hidden), "{hidden} stands nowhere");
    }
}

#[test]
fn the_bind_states_the_identity_the_sources_left_the_operations_the_session_and_version_one() {
    use tod_core::ports::retrieval::{Operation, SessionName};
    let world = World::new();
    let session = SessionName::new("session-1").unwrap();
    let sources = vec![name("memo"), name("refs")];
    let query = GatherQuery::new(TOKEN, 8, 10_000, sources, Some(session.clone())).unwrap();
    let at = tod_core::ports::record_store::RecordStore::now(world.rig.observer()).unwrap();
    let _ = world.call(&world.on(), &query);
    let [Logged::Bind(bind), Logged::Find(find)] = &world.provider.requests()[..] else {
        panic!()
    };
    assert_eq!(
        (bind.identity, &bind.session),
        (world.identity, &Some(session))
    );
    assert_eq!(bind.sources, BTreeSet::from([name("memo"), name("refs")]));
    assert_eq!(
        bind.operations,
        BTreeSet::from([Operation::Find, Operation::Read])
    );
    assert_eq!(bind.versions, BTreeSet::from([1]));
    let deadline = tod_core::records::Timestamp::from_millis(at.as_millis() + 10_000);
    assert_eq!(
        (bind.call.deadline, find.call.deadline),
        (deadline, deadline),
        "one deadline for the call"
    );
    assert_ne!(
        bind.call.id, find.call.id,
        "a fresh request id for each request"
    );
    let world = World::new();
    let _ = world.call(&world.on(), &world.query(&["refs"]));
    let Some(Logged::Bind(bind)) = world.provider.requests().first().cloned() else {
        panic!()
    };
    let find = BTreeSet::from([Operation::Find]);
    assert_eq!(
        (bind.operations, bind.session),
        (find, None),
        "a reference-only source asks Find alone"
    );
}

#[test]
fn each_refusal_of_the_bind_gives_its_gap_and_no_find_follows() {
    let refusals = [
        (
            Some(Refusal::Version(BTreeSet::from([2]))),
            OUT,
            "unavailable unavailable",
        ),
        (None, GapKind::Denied, "denied"),
        (Some(Refusal::Session), GapKind::Rejected, "rejected"),
        (Some(Refusal::Unavailable), OUT, "unavailable unavailable"),
        (Some(Refusal::Rejected), GapKind::Rejected, "rejected"),
    ];
    for (refusal, kind, words) in refusals {
        let world = World::new();
        match refusal.clone() {
            Some(Refusal::Unavailable) => world.provider.set_available(false),
            Some(refusal) => world.wrapper.twist(Twist::Refuse(refusal)),
            None => {
                for source in ["memo", "refs"] {
                    world.provider.take_source(world.identity, name(source));
                }
            }
        }
        let called = world.call(&world.on(), &world.query(&["memo", "refs", "temp"]));
        let transient = GapKind::Withheld(Retention::Transient);
        let want = [("memo", kind), ("refs", kind), ("temp", transient)];
        assert_eq!(called.result, Ok(lacking(&want)), "{refusal:?}");
        let lines = format!("memo {words}\nrefs {words}\ntemp withheld transient\n");
        let payload = format!("retrieval-gap 1\n{}{lines}", bind_line(&world));
        assert_eq!(
            called.payloads,
            [payload],
            "{refusal:?}: the bind line names the sent Bind"
        );
        assert_eq!(world.logged(), ["bind"], "{refusal:?}");
        let made = refusal
            .filter(|refusal| *refusal != Refusal::Unavailable)
            .map(Twist::Refuse);
        assert_eq!(
            world.wrapper.fired(),
            Vec::from_iter(made),
            "the wrapper's refusal fired"
        );
        world.quiet();
    }
}

#[test]
fn a_binding_for_another_identity_under_another_version_or_another_request_is_dropped() {
    let world = World::new();
    let rig = &world.rig;
    let id = tod_core::records::ScopeId::mint(rig.at(), rig.draw()).unwrap();
    let child = rig.scope_record(id, Some(rig.scope), &[rig.scope]);
    let root = rig.scope_record(rig.scope, None, &[rig.scope]);
    let other = tod_core::identity::Identity::of_chain([&child, &root]).unwrap();
    assert_ne!(other, world.identity);
    for twist in [
        Twist::OtherIdentity(other),
        Twist::OtherVersion,
        Twist::EarlierBind,
    ] {
        let world = World::new();
        let _ = world.record("memo", "key-1", TOKEN);
        let retriever = world.on();
        let query = world.query(&["memo", "refs"]);
        let before = match twist {
            Twist::EarlierBind => {
                let _ = world.call(&retriever, &query);
                world.provider.restart();
                world.logged().len()
            }
            _ => 0,
        };
        world.wrapper.twist(twist.clone());
        let called = world.call(&retriever, &query);
        assert_eq!(
            called.result,
            Ok(lacking(&[("memo", DROPPED), ("refs", DROPPED)])),
            "{twist:?}"
        );
        let lines = "memo unavailable dropped\nrefs unavailable dropped\n";
        assert_eq!(
            called.payloads,
            [format!("retrieval-gap 1\n{}{lines}", bind_line(&world))]
        );
        assert_eq!(
            world.logged()[before..],
            ["bind"],
            "{twist:?}: one Bind and no Find"
        );
        assert_eq!(world.wrapper.fired(), [twist]);
        world.quiet();
    }
}

#[test]
fn the_switch_is_judged_ahead_of_accept() {
    let world = World::new();
    let retriever = std::sync::Arc::new(world.on());
    let query = world.query(&["memo"]);
    let _ = world.call(&retriever, &query);
    world.provider.restart();
    world.wrapper.twist(Twist::EarlierBind);
    let held = retriever.clone();
    world.on_call("bind", move || held.disable());
    let called = world.call(&retriever, &query);
    assert_eq!(
        called.result,
        Ok(lacking(&[("memo", OFF)])),
        "a switched-off reply that accept drops"
    );
    assert_eq!(world.wrapper.fired(), [Twist::EarlierBind]);
}

#[test]
fn a_source_the_binding_did_not_grant_is_denied_and_not_asked() {
    let world = World::new();
    let (memo, notes) = (
        world.record("memo", "key-1", TOKEN),
        world.record("notes", "key-2", TOKEN),
    );
    world.provider.take_source(world.identity, name("refs"));
    let called = world.call(&world.on(), &world.query(&["memo", "notes", "refs"]));
    let items = vec![item("memo", &memo), item("notes", &notes)];
    assert_eq!(
        called.result,
        Ok(holding(items, &[("refs", GapKind::Denied)]))
    );
    let [Logged::Bind(_), Logged::Find(find)] = &world.provider.requests()[..] else {
        panic!()
    };
    assert_eq!(find.sources, [name("memo"), name("notes")]);
}

#[test]
fn a_whole_find_gives_its_items_and_more_and_writes_no_gap_entry() {
    let world = World::new();
    let first = world.record("memo", "key-1", &format!("{TOKEN} {TOKEN}"));
    let _ = world.record("memo", "key-2", TOKEN);
    let query = GatherQuery::new(TOKEN, 1, 10_000, vec![name("memo")], None).unwrap();
    let called = world.call(&world.on(), &query);
    let want = Gathered::Whole {
        items: vec![item("memo", &first)],
        more: true,
    };
    assert_eq!(called.result, Ok(want.clone()));
    assert_eq!(
        want.whole(),
        Ok(&[item("memo", &first)][..]),
        "the accessor gives a Whole's items"
    );
    assert!(
        called.entries.is_empty() && called.puts == 0,
        "a Whole writes no gap entry"
    );
    let empty = GatherQuery::new("zqqxj", 8, 10_000, vec![name("memo")], None).unwrap();
    let called = world.call(&world.on(), &empty);
    assert_eq!(
        called.result,
        Ok(Gathered::Whole {
            items: vec![],
            more: false
        })
    );
    assert!(
        called.entries.is_empty(),
        "an empty whole answer writes no gap entry"
    );
    assert_eq!(world.logged(), ["bind", "find", "bind", "find"]);
}

#[test]
fn a_part_gives_its_keys_and_the_accessor_gives_the_gaps_alone() {
    let world = World::new();
    let (first, second) = (
        world.record("memo", "key-1", TOKEN),
        world.record("memo", "key-2", TOKEN),
    );
    world
        .provider
        .fault(world.identity.workspace(), name("memo"), Fault::Part);
    let called = world.call(&world.on(), &world.query(&["memo"]));
    let Ok(Gathered::Partial { items, gaps, .. }) = &called.result else {
        panic!("{:?}", called.result)
    };
    assert_eq!(gaps, &self::gaps(&[("memo", GapKind::Part)]));
    let [held] = &items[..] else {
        panic!("one key of the part: {items:?}")
    };
    assert!([item("memo", &first), item("memo", &second)].contains(held));
    assert_eq!(
        called.result.as_ref().unwrap().whole(),
        Err(gaps),
        "never the items of a Partial"
    );
    assert_eq!(
        called.payloads,
        [format!("retrieval-gap 1\n{}memo part\n", bind_line(&world))]
    );
    let [Logged::Bind(sent), Logged::Find(_)] = &world.provider.requests()[..] else {
        panic!()
    };
    assert_eq!(
        sent.identity, world.identity,
        "the bind line names the two ids the Bind sent"
    );
    let [entry] = &called.entries[..] else {
        panic!()
    };
    let task = world.rig.task(world.lease.task).0;
    let context = (
        entry.scope,
        entry.compartment,
        entry.cost.billionths(),
        &entry.cause,
    );
    assert_eq!(
        context,
        (task.scope, task.compartment, 0, &Cause::Unrecorded)
    );
}

#[test]
fn a_step_that_needs_the_evidence_stops_on_the_gaps() {
    let world = World::new();
    let called = world.call(&world.retriever(false), &world.query(&["memo"]));
    let gathered = called.result.unwrap();
    let before = (
        support::snapshot(world.rig.observer()),
        world.rig.destination.log(),
    );
    let version = |text| tod_core::records::ModelVersion::new(text).unwrap();
    let instructions = tod_core::records::InstructionVersion::new("i-1").unwrap();
    let policy =
        tod_core::verbs::ModelPolicy::new(version("m-1"), instructions, b"answer".to_vec(), 64);
    let limit = tod_core::records::Cost::from_billionths(1);
    let step = match gathered.whole() {
        Ok(_) => Some(
            world
                .kernel
                .model_call(&world.lease, world.run, &policy, b"", limit),
        ),
        Err(gaps) => {
            assert_eq!(gaps, &self::gaps(&[("memo", ABSENT)]));
            None
        }
    };
    assert!(step.is_none(), "the step stops on the gaps");
    let after = (
        support::snapshot(world.rig.observer()),
        world.rig.destination.log(),
    );
    assert_eq!(
        after, before,
        "no model call, spend row, operation row or send"
    );
    assert!(world.rig.ports.model_access().calls().is_empty());
}

fn hex(scope: tod_core::records::ScopeId) -> String {
    scope
        .to_bytes()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

#[test]
fn a_stated_lag_is_stale_and_no_key_of_it_is_used() {
    let world = World::new();
    let _ = world.record("memo", "key-1", TOKEN);
    let _ = world.record("memo", "key-3", TOKEN);
    let notes = world.record("notes", "key-2", TOKEN);
    world
        .provider
        .fault(world.identity.workspace(), name("memo"), Fault::Lag);
    let called = world.call(&world.on(), &world.query(&["memo", "notes"]));
    assert_eq!(
        called.result,
        Ok(holding(
            vec![item("notes", &notes)],
            &[("memo", GapKind::Stale)]
        ))
    );
    assert_eq!(
        called.payloads,
        [format!(
            "retrieval-gap 1\n{}memo stale\n",
            bind_line(&world)
        )]
    );
    assert_eq!(world.logged(), ["bind", "find"], "no confirming Find");
}

#[test]
fn each_failed_cover_and_each_failed_find_gives_its_gap() {
    type Lay = fn(&World);
    let take: Lay = |world| {
        let (provider, identity) = (world.provider.clone(), world.identity);
        world.on_call("find", move || provider.take_source(identity, name("memo")));
    };
    let down: Lay = |world| {
        world
            .provider
            .fault(world.identity.workspace(), name("memo"), Fault::Down)
    };
    let out: Lay = |world| {
        let provider = world.provider.clone();
        world.on_call("find", move || provider.set_available(false));
    };
    let restart: Lay = |world| {
        let provider = world.provider.clone();
        world.on_call("find", move || provider.restart());
    };
    let reject: Lay = |world| world.wrapper.twist(Twist::RejectFind);
    let rows: [(Lay, GapKind, &str, bool); 5] = [
        (take, GapKind::Denied, "denied", false),
        (down, OUT, "unavailable unavailable", false),
        (out, OUT, "unavailable unavailable", true),
        (restart, ENDED, "unavailable ended", true),
        (reject, GapKind::Rejected, "rejected", true),
    ];
    for (at, (lay, kind, words, each)) in rows.into_iter().enumerate() {
        let world = World::new();
        let _ = world.record("memo", "key-1", TOKEN);
        let notes = world.record("notes", "key-2", TOKEN);
        lay(&world);
        let called = world.call(&world.on(), &world.query(&["memo", "notes"]));
        let want = match each {
            true => lacking(&[("memo", kind), ("notes", kind)]),
            false => holding(vec![item("notes", &notes)], &[("memo", kind)]),
        };
        assert_eq!(called.result, Ok(want), "row {at}");
        let lines = match each {
            true => format!("memo {words}\nnotes {words}\n"),
            false => format!("memo {words}\n"),
        };
        assert_eq!(
            called.payloads,
            [format!("retrieval-gap 1\n{}{lines}", bind_line(&world))]
        );
        assert_eq!(
            world.logged(),
            ["bind", "find"],
            "row {at}: one Bind and one Find"
        );
        assert_eq!(
            world.wrapper.fired().len(),
            usize::from(at == 4),
            "row {at}"
        );
        world.quiet();
    }
}

#[test]
fn a_reply_that_breaks_its_request_is_dropped_whole_and_its_planted_key_stands_nowhere() {
    let planted = || MemoryKey::new("key-wqpzx").unwrap();
    let revision = || Revision::new("r1").unwrap();
    let rows = [
        (
            Twist::AddHit(Hit::Memory(name("memo"), planted(), revision())),
            1,
        ),
        (
            Twist::AddHit(Hit::Memory(name("other"), planted(), revision())),
            8,
        ),
        (Twist::Twice, 8),
        (Twist::FindVersion, 8),
    ];
    for (twist, limit) in rows {
        let world = World::new();
        let _ = world.record("memo", "key-1", TOKEN);
        world.wrapper.twist(twist.clone());
        let query = GatherQuery::new(TOKEN, limit, 10_000, vec![name("memo"), name("refs")], None);
        let called = world.call(&world.on(), &query.unwrap());
        assert_eq!(
            called.result,
            Ok(lacking(&[("memo", DROPPED), ("refs", DROPPED)])),
            "{twist:?}"
        );
        assert_eq!(world.logged(), ["bind", "find"], "{twist:?}");
        assert_eq!(world.wrapper.fired(), std::slice::from_ref(&twist));
        let text = format!("{:?}{:?}{}", called.result, called.payloads, world.stores());
        assert!(
            !text.contains("key-wqpzx") && !text.contains("key-1"),
            "{twist:?}: no key of the reply stands"
        );
    }
}

#[test]
fn an_asked_source_left_unreported_is_unavailable_while_the_other_keys_are_used() {
    let world = World::new();
    let memo = world.record("memo", "key-1", TOKEN);
    let _ = world.record("notes", "key-2", TOKEN);
    world.wrapper.twist(Twist::Unreported(name("notes")));
    let called = world.call(&world.on(), &world.query(&["memo", "notes"]));
    assert_eq!(
        called.result,
        Ok(holding(vec![item("memo", &memo)], &[("notes", OUT)])),
        "no key of notes"
    );
    assert_eq!(world.wrapper.fired(), [Twist::Unreported(name("notes"))]);
    assert_eq!(world.logged(), ["bind", "find"]);
}

#[test]
fn two_principals_of_one_workspace_get_their_own_keys() {
    let world = World::new();
    let rig = &world.rig;
    let child = tod_core::records::ScopeId::mint(rig.at(), rig.draw()).unwrap();
    rig.put(Record::Scope(rig.scope_record(
        child,
        Some(rig.scope),
        &[rig.scope],
    )));
    let id = tod_core::records::TaskId::mint(rig.at(), rig.draw()).unwrap();
    let home = tod_core::records::CompartmentId::of(rig.scope);
    let task =
        tod_core::records::Task::new(id, tod_core::records::Serves::Goal, child, home, rig.at());
    rig.put(Record::Task(task));
    let second = rig.kernel.claim(id).unwrap();
    let run = tod_core::records::RunId::mint(rig.at(), rig.draw()).unwrap();
    rig.kernel.begin_run(&second, run, &[]).unwrap();
    let principal = world.kernel.identity(id).unwrap();
    assert_eq!(
        principal.workspace(),
        world.identity.workspace(),
        "a child scope in the root's compartment"
    );
    let own = world.record("memo", "key-pqxzv", TOKEN);
    let theirs = world.record_as(principal, "memo", "key-zvxqp", TOKEN);
    let retriever = world.on();
    let first = world.call(&retriever, &world.query(&["memo"])).result;
    assert_eq!(
        first,
        Ok(Gathered::Whole {
            items: vec![item("memo", &own)],
            more: false
        })
    );
    let other = world
        .call_as(&retriever, &second, run, &world.query(&["memo"]))
        .result;
    assert_eq!(
        other,
        Ok(Gathered::Whole {
            items: vec![item("memo", &theirs)],
            more: false
        })
    );
    let bound = |logged| match logged {
        Logged::Bind(bind) => Some(bind.identity),
        _ => None,
    };
    let binds: Vec<_> = world
        .provider
        .requests()
        .into_iter()
        .filter_map(bound)
        .collect();
    assert_eq!(
        binds,
        [world.identity, principal],
        "one workspace and two principals"
    );
    assert!(
        !format!("{first:?}").contains("key-zvxqp") && !format!("{other:?}").contains("key-pqxzv")
    );
}

#[test]
fn a_query_is_built_inside_its_bounds_or_not_at_all() {
    let sources = || vec![name("memo")];
    let long = "q".repeat(4_097);
    let built = |text: &str, limit, deadline, sources| {
        GatherQuery::new(text, limit, deadline, sources, None).is_some()
    };
    assert!(!built("", 8, 10_000, sources()) && !built(&long, 8, 10_000, sources()));
    assert!(built("q", 8, 10_000, sources()) && built(&long[1..], 8, 10_000, sources()));
    assert!(!built("q", 0, 10_000, sources()) && !built("q", 65, 10_000, sources()));
    assert!(built("q", 1, 10_000, sources()) && built("q", 64, 10_000, sources()));
    assert!(!built("q", 8, 0, sources()) && !built("q", 8, 10_001, sources()));
    assert!(built("q", 8, 1, sources()));
    assert!(!built("q", 8, 10_000, vec![]), "at least one asked source");
    assert!(
        !built("q", 8, 10_000, vec![name("tod")]),
        "the name tod is reserved"
    );
    assert!(
        !built("q", 8, 10_000, vec![name("memo"), name("memo")]),
        "a source named twice"
    );
    for spaced in ["two words", "line\nfeed", "tab\tbed"] {
        assert!(
            !built("q", 8, 10_000, vec![name(spaced)]),
            "{spaced:?} would break a payload line"
        );
    }
    assert!(
        built("q", 8, 10_000, vec![name("memo"), name("notes")]),
        "two sources"
    );
}

#[test]
fn a_failed_put_of_the_payload_returns_the_trace_error_and_no_result() {
    let world = World::new();
    world
        .blobs
        .refusing
        .store(true, std::sync::atomic::Ordering::SeqCst);
    let called = world.call(&world.retriever(false), &world.query(&["memo"]));
    assert!(
        matches!(called.result, Err(KernelError::Trace(_))),
        "{:?}",
        called.result
    );
    assert_eq!(
        (called.puts, called.entries.len()),
        (1, 0),
        "the refused put leaves no entry"
    );
}

#[test]
fn a_run_never_begun_or_begun_by_another_task_is_refused_with_nothing_written() {
    let world = World::new();
    let retriever = world.on();
    let query = world.query(&["memo"]);
    let unbegun = tod_core::records::RunId::mint(world.rig.at(), world.rig.draw()).unwrap();
    let checkpoint =
        tod_core::trace::run_entry_id(unbegun, tod_core::trace::TraceLabel::Checkpoint, 0);
    let before = support::snapshot(world.rig.observer());
    let answer = retriever.gather(&world.kernel, &world.lease, unbegun, &query);
    assert_eq!(
        answer,
        Err(KernelError::NotFound(Key::TraceEntry(checkpoint)))
    );
    assert_eq!(
        support::snapshot(world.rig.observer()),
        before,
        "nothing is written"
    );
    let second = world.rig.leased_task("task-2");
    let theirs = tod_core::records::RunId::mint(world.rig.at(), world.rig.draw()).unwrap();
    world.rig.kernel.begin_run(&second, theirs, &[]).unwrap();
    let before_theirs = support::snapshot(world.rig.observer());
    assert_eq!(
        retriever.gather(&world.kernel, &world.lease, theirs, &query),
        Err(KernelError::WrongTask)
    );
    assert_eq!(
        support::snapshot(world.rig.observer()),
        before_theirs,
        "nothing is written"
    );
    assert!(world.logged().is_empty(), "no request leaves");
}

fn manifests() -> Vec<(std::path::PathBuf, String)> {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut paths = vec![root.join("Cargo.toml")];
    for crate_dir in std::fs::read_dir(root.join("crates")).unwrap() {
        paths.push(crate_dir.unwrap().path().join("Cargo.toml"));
    }
    paths
        .into_iter()
        .map(|path| {
            let text = std::fs::read_to_string(&path).unwrap();
            (path, text)
        })
        .collect()
}

#[test]
fn no_manifest_enables_the_feature_and_the_module_stands_behind_it() {
    let manifests = manifests();
    assert!(manifests.len() > 10, "the workspace's manifests are read");
    for (path, text) in &manifests {
        for line in text.lines().filter(|line| line.contains("retrieval")) {
            let defined = line.trim() == "retrieval = []"
                || line.contains("required-features")
                || line.trim() == "name = \"retrieval\"";
            assert!(defined, "{}: {line}", path.display());
        }
        for line in text.lines().filter(|line| line.contains("tod-kernel")) {
            assert!(!line.contains("features"), "{}: {line}", path.display());
        }
    }
    let kernel =
        std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/Cargo.toml")).unwrap();
    assert!(
        kernel.contains("\n[features]\nretrieval = []\n"),
        "the kernel's manifest holds the feature"
    );
    let lib = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/src/lib.rs")).unwrap();
    let gated = "#[cfg(feature = \"retrieval\")]\n";
    assert!(
        lib.contains(&format!("{gated}mod retrieval;\n")),
        "the module line stands behind the feature"
    );
    assert!(
        lib.contains(&format!("{gated}pub use retrieval::{{")),
        "the re-export stands behind the feature"
    );
    assert_eq!(
        lib.matches("retrieval").count(),
        4,
        "no other line names the module"
    );
}

#[test]
fn no_product_code_calls_enable() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../crates");
    let mut sources = vec![];
    let mut dirs: Vec<_> = std::fs::read_dir(&root)
        .unwrap()
        .map(|entry| entry.unwrap().path().join("src"))
        .collect();
    while let Some(dir) = dirs.pop() {
        for entry in std::fs::read_dir(&dir).into_iter().flatten() {
            let path = entry.unwrap().path();
            match path.extension() {
                None => dirs.push(path),
                Some(rs) if rs == "rs" => sources.push(std::fs::read_to_string(&path).unwrap()),
                Some(_) => {}
            }
        }
    }
    assert!(sources.len() > 100, "the crates' sources are read");
    assert!(
        sources
            .iter()
            .all(|text| !text.contains(".enable(") && !text.contains("::enable(")),
        "no source under src/ calls enable"
    );
}
