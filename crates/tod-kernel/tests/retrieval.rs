use std::collections::BTreeSet;

use tod_core::ports::record_store::{CommitError, Record};
use tod_core::ports::retrieval::{
    Content, Entry, Fault, Hit, Logged, MemoryKey, Provenance, Refusal, Retrieval, Revision,
};
use tod_core::records::{Cause, CompartmentId, ContentHash, Key, PayloadRef, RunId, TraceEntry};
use tod_kernel::{Gap, GapKind, GatherQuery, Gathered, Item, KernelError, Reason, Retention};

#[path = "support/retrieval.rs"]
mod retrieval;
mod support;

use retrieval::{DEADLINE_MS, TOKEN, Twist, World, name};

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
    retrieval::memory(source, key, revision)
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
        "a gap of each asked source"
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
    assert_eq!(
        world.logged(),
        ["bind", "find"],
        "no request leaves behind the disable"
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
    assert_eq!(world.logged(), ["bind", "bind", "find", "read"]);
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
fn reenable_only_admits_new_calls() {
    for operation in ["bind", "find"] {
        let world = World::new();
        let retriever = std::sync::Arc::new(world.on());
        let held = retriever.clone();
        world.on_call(operation, move || {
            held.disable();
            held.enable();
        });
        let query = world.query(&["memo"]);
        assert_eq!(
            world.call(&retriever, &query).result,
            Ok(lacking(&[("memo", OFF)]))
        );
        assert!(
            world
                .call(&retriever, &query)
                .result
                .unwrap()
                .whole()
                .is_ok()
        );
    }
}

#[test]
fn authority_is_current_after_each_provider_call() {
    for (operation, logged) in [("bind", &["bind"][..]), ("find", &["bind", "find"])] {
        let world = World::new();
        let rig = &world.rig;
        let denied = rig.scope_record(rig.scope, None, &[]);
        let revoke = world.peer_put(Record::Scope(denied));
        world.on_call(operation, world.peer(revoke));
        let called = world.call(&world.on(), &world.query(&["memo"]));
        assert_eq!(called.result, Ok(lacking(&[("memo", GapKind::Denied)])));
        assert_eq!(world.logged(), logged);
    }
}

#[test]
fn a_cancelled_lease_takes_precedence_over_a_clock_fault() {
    let world = World::new();
    let (cancel, store) = (world.cancel(), world.store.clone());
    world.on_call("bind", move || {
        cancel();
        store.fail_next_clock(tod_core::port_error::PortErrorKind::Unavailable);
    });
    let called = world.call(&world.on(), &world.query(&["memo"]));
    assert_eq!(called.result, Err(KernelError::TaskCancelled));
    assert_eq!(world.logged(), ["bind"]);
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
    let payload = "retrieval-gap 1\nmemo unavailable switched-off\ntemp withheld transient\n";
    assert_eq!(called.payloads, [payload], "no Bind, no bind line");
    assert_eq!(
        world.store.ran().after_get,
        1,
        "the hook ran inside the identity's reads"
    );
}

fn lose(world: &World, cancel: bool) -> (KernelError, Box<dyn FnOnce() + Send>) {
    let early = tod_core::verbs::LEASE_TERM_MS - 5_000;
    assert!(
        tod_core::verbs::LEASE_TERM_MS + 1 < early + DEADLINE_MS,
        "a reply behind the take stays inside the deadline that `World::query` sets"
    );
    world.rig.observer().advance(early);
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
fn a_disable_and_a_cancel_inside_one_call_answer_task_cancelled() {
    for (operation, logged) in [("bind", &["bind"][..]), ("find", &["bind", "find"])] {
        let world = World::new();
        let retriever = std::sync::Arc::new(world.on());
        let (held, cancel) = (retriever.clone(), world.cancel());
        world.on_call(operation, move || {
            held.disable();
            cancel();
        });
        let called = world.call(&retriever, &world.query(&["memo"]));
        assert_eq!(
            called.result,
            Err(KernelError::TaskCancelled),
            "{operation}"
        );
        assert_eq!(world.logged(), logged, "{operation}");
    }
}

#[test]
fn the_lease_is_judged_ahead_of_the_bind_and_ahead_of_the_result() {
    #[derive(Debug, Clone, Copy)]
    enum LostAt {
        ScopeRead,
        BehindTheFind,
    }
    let rows = [
        (
            &["memo"][..],
            LostAt::ScopeRead,
            "ahead of the Bind",
            &[][..],
        ),
        (&["temp"], LostAt::ScopeRead, "ahead of the result", &[]),
        (
            &["memo"],
            LostAt::BehindTheFind,
            "ahead of the result",
            &["bind", "find"],
        ),
    ];
    for (sources, lost, check, sent) in rows {
        for cancel in [true, false] {
            let world = World::new();
            let _ = world.record("memo", "key-1", TOKEN);
            let (want, step) = lose(&world, cancel);
            let (store, task) = (world.store.clone(), Key::Task(world.lease.task));
            match lost {
                LostAt::ScopeRead => world.store.after_get(Key::Scope(world.rig.scope), step),
                LostAt::BehindTheFind => {
                    world.on_call("find", move || store.after_get(task, step));
                }
            }
            let called = world.call(&world.on(), &world.query(sources));
            assert_eq!(called.result, Err(want), "{sources:?}: the check {check}");
            assert_eq!(world.logged(), sent, "{sources:?}: the check {check}");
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
        let puts = world.blobs.puts.lock().unwrap().len();
        support::assert_refused(
            world.rig.observer(),
            world.store.records(),
            &world.rig.destination,
            want,
            || retriever.gather(&world.kernel, &world.lease, unbegun, &query),
        );
        assert_eq!(world.blobs.puts.lock().unwrap().len(), puts, "no put");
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
    world.put(Record::Scope(root));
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
    world.put(Record::Scope(rig.scope_record(rig.scope, None, &[])));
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
    world.put(Record::Scope(rig.scope_record(
        child,
        Some(rig.scope),
        &[child, rig.scope],
    )));
    let mut task = rig.task(world.lease.task).0;
    task.scope = child;
    task.compartment = tod_core::records::CompartmentId::of(child);
    world.put(Record::Task(task));
    world.put(Record::Scope(rig.scope_record(
        rig.scope,
        None,
        &[rig.scope, child],
    )));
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
    let (lease, child) = world.leased_apart();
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
    let [Logged::Bind(bind), Logged::Find(find), Logged::Read(_)] = &world.provider.requests()[..]
    else {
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
    let query = GatherQuery::new(TOKEN, 8, 7_000, sources, Some(session.clone()), None).unwrap();
    world.rig.observer().advance(1_234);
    let at = tod_core::ports::record_store::RecordStore::now(world.rig.observer()).unwrap();
    let clock = world.rig.worker_store();
    let ran = world.on_call("bind", move || clock.advance(1));
    let _ = world.call(&world.on(), &query);
    assert_eq!(
        ran.load(std::sync::atomic::Ordering::SeqCst),
        1,
        "the clock moved inside the Bind"
    );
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
    let deadline = tod_core::records::Timestamp::from_millis(at.as_millis() + 7_000);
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
    let called = world.call(&world.on(), &world.query(&["refs"]));
    assert_eq!(
        called.result,
        Ok(Gathered::Whole {
            items: vec![],
            more: false
        }),
        "a reference-only source with no hit leaves no gap"
    );
    assert_eq!(world.logged(), ["bind", "find"]);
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
    assert_eq!(
        world.logged(),
        ["bind", "find", "bind"],
        "the Bind in flight alone leaves behind the disable"
    );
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
    let [
        Logged::Bind(_),
        Logged::Find(find),
        Logged::Read(_),
        Logged::Read(_),
    ] = &world.provider.requests()[..]
    else {
        panic!()
    };
    assert_eq!(find.sources, [name("memo"), name("notes")]);
}

#[test]
fn a_whole_find_gives_its_items_and_more_and_writes_no_gap_entry() {
    let world = World::new();
    let first = world.record("memo", "key-1", &format!("{TOKEN} {TOKEN}"));
    let _ = world.record("memo", "key-2", TOKEN);
    let query = GatherQuery::new(TOKEN, 1, 10_000, vec![name("memo")], None, None).unwrap();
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
    let empty = GatherQuery::new("zqqxj", 8, 10_000, vec![name("memo")], None, None).unwrap();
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
    assert_eq!(world.logged(), ["bind", "find", "read", "bind", "find"]);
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
    let [Logged::Bind(sent), Logged::Find(_), Logged::Read(_)] = &world.provider.requests()[..]
    else {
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
    let first = world.rig.entry(task.id, "bind", &[]);
    let first = Cause::By(Key::TraceEntry(first.id));
    assert_eq!(context, (task.scope, task.compartment, 0, &first));
    let traced = world.rig.runs_traced(task.id, &[]);
    let requests = "retrieval-bind retrieval-find";
    assert_eq!(
        traced.join(" "),
        format!("checkpoint {requests} retrieval-gap retrieval-read")
    );
}

#[test]
fn a_caller_requires_a_whole_result_before_calling_the_model_and_sending() {
    use tod_core::ports::record_store::{RecordKind, RecordStore};
    use tod_core::records::{
        Budget, Cost, EffectKind, InstructionVersion, ModelVersion, OperationState,
    };
    use tod_core::verbs::{EffectRequest, ModelOutcome, ModelPolicy};

    let cap = Cost::from_billionths(1 << 40);
    let policy = ModelPolicy::new(
        ModelVersion::new("model-1").unwrap(),
        InstructionVersion::new("rules-1").unwrap(),
        b"the host's rules".to_vec(),
        8,
    );
    for part in [false, true] {
        let world = World::new();
        let rig = &world.rig;
        let mut scope = rig.scope_record(rig.scope, None, &[rig.scope]);
        scope.budget = Budget::capped_at(cap);
        world.put(Record::Scope(scope));
        world.record("memo", "key-1", TOKEN);
        world.record("memo", "key-2", TOKEN);
        if part {
            world
                .provider
                .fault(world.identity.workspace(), name("memo"), Fault::Part);
        }
        let called = world.call(&world.on(), &world.query(&["memo"]));
        let result = called.result.unwrap();
        if part {
            assert!(matches!(&result, Gathered::Partial { items, .. } if !items.is_empty()));
        }

        let step = result.whole().map(|items| {
            let Item::Memory { key, .. } = &items[0] else {
                panic!("a memory item")
            };
            let key = key.as_str().as_bytes();
            let answer = world
                .kernel
                .model_call(&world.lease, world.run, &policy, key, cap)
                .unwrap();
            assert!(
                matches!(answer, ModelOutcome::Answered { .. }),
                "{answer:?}"
            );
            let effect = EffectRequest::new(
                EffectKind::new("comment").unwrap(),
                support::tracker(),
                key.to_vec(),
            );
            let id = world.kernel.request_effect(&world.lease, effect).unwrap();
            world.kernel.dispatch(&world.lease, id).unwrap()
        });

        let spend = rig.observer().scan(RecordKind::Spend).unwrap();
        let operations = rig.observer().scan(RecordKind::Operation).unwrap();
        let models = rig.ports.model_access().calls().len();
        let sends = rig.destination.log().len();
        if part {
            assert_eq!(step, Err(&gaps(&[("memo", GapKind::Part)])));
            assert_eq!((models, spend.len(), operations.len(), sends), (0, 0, 0, 0));
        } else {
            assert_eq!(step, Ok(OperationState::Confirmed));
            assert_eq!((models, spend.len(), operations.len(), sends), (1, 1, 1, 1));
            let traced = rig.runs_traced(world.lease.task, &[]);
            let asked = "retrieval-bind retrieval-find retrieval-read retrieval-read";
            assert_eq!(
                traced.join(" "),
                format!("checkpoint input output request {asked}")
            );
            assert!(
                matches!(spend[0].record(), Record::Spend(row) if row.settled.billionths() > 0)
            );
        }
    }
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
    assert_eq!(
        world.logged(),
        ["bind", "find", "read"],
        "no confirming Find"
    );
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
    let both = &["memo", "notes"][..];
    type Row = (
        Lay,
        GapKind,
        &'static str,
        &'static [&'static str],
        Option<Twist>,
    );
    let rows: [Row; 5] = [
        (take, GapKind::Denied, "denied", &["memo"], None),
        (down, OUT, "unavailable unavailable", &["memo"], None),
        (out, OUT, "unavailable unavailable", both, None),
        (restart, ENDED, "unavailable ended", both, None),
        (
            reject,
            GapKind::Rejected,
            "rejected",
            both,
            Some(Twist::RejectFind),
        ),
    ];
    for (at, (lay, kind, words, on, fired)) in rows.into_iter().enumerate() {
        let world = World::new();
        let _ = world.record("memo", "key-1", TOKEN);
        let notes = world.record("notes", "key-2", TOKEN);
        lay(&world);
        let called = world.call(&world.on(), &world.query(&["memo", "notes"]));
        let pairs: Vec<_> = on.iter().map(|source| (*source, kind)).collect();
        let items = match on.contains(&"notes") {
            true => vec![],
            false => vec![item("notes", &notes)],
        };
        assert_eq!(called.result, Ok(holding(items, &pairs)), "row {at}");
        let lines: String = on
            .iter()
            .map(|source| format!("{source} {words}\n"))
            .collect();
        assert_eq!(
            called.payloads,
            [format!("retrieval-gap 1\n{}{lines}", bind_line(&world))]
        );
        let read = (!on.contains(&"notes")).then_some("read");
        assert_eq!(
            world.logged(),
            ["bind", "find"].into_iter().chain(read).collect::<Vec<_>>(),
            "row {at}: one Bind and one Find"
        );
        let [Logged::Bind(_), Logged::Find(find), ..] = &world.provider.requests()[..] else {
            panic!()
        };
        assert_eq!(
            find.sources,
            [name("memo"), name("notes")],
            "row {at}: the Find asks memo"
        );
        assert_eq!(world.wrapper.fired(), Vec::from_iter(fired), "row {at}");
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
            Twist::AddHit(Hit::Memory(name("notes"), planted(), revision())),
            8,
        ),
        (Twist::Twice, 8),
        (
            Twist::AddHit(Hit::Memory(
                name("memo"),
                MemoryKey::new("key-1").unwrap(),
                Revision::new("r9").unwrap(),
            )),
            8,
        ),
        (Twist::FindVersion, 8),
    ];
    for (twist, limit) in rows {
        let world = World::new();
        let _ = world.record("memo", "key-1", TOKEN);
        let _ = world.record("memo", "key-2", TOKEN);
        world.wrapper.twist(twist.clone());
        let query = GatherQuery::new(
            TOKEN,
            limit,
            10_000,
            vec![name("memo"), name("refs")],
            None,
            None,
        );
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
            !text.contains("key-wqpzx") && !text.contains("key-1") && !text.contains("key-2"),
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
    assert_eq!(world.logged(), ["bind", "find", "read"]);
}

#[test]
fn two_principals_of_one_workspace_get_their_own_keys() {
    let world = World::new();
    let rig = &world.rig;
    let (second, child) = world.leased_apart();
    let id = second.task;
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
    let query = world.query(&["memo", "temp"]);
    let called = world.call_as(&retriever, &second, run, &query);
    let transient = GapKind::Withheld(Retention::Transient);
    assert_eq!(
        called.result,
        Ok(holding(vec![item("memo", &theirs)], &[("temp", transient)]))
    );
    let line = format!("bind {} {}\n", hex(rig.scope), hex(child));
    assert_eq!(
        called.payloads,
        [format!("retrieval-gap 1\n{line}temp withheld transient\n")],
        "the bind line names the workspace first and the principal second"
    );
}

#[test]
fn a_query_is_built_inside_its_bounds_or_not_at_all() {
    let sources = || vec![name("memo")];
    let long = "q".repeat(4_097);
    let built = |text: &str, limit, deadline, sources| {
        GatherQuery::new(text, limit, deadline, sources, None, None).is_some()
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
    for spaced in [
        "two words",
        "line\nfeed",
        "tab\tbed",
        "vt\u{b}ab",
        "nul\u{0}l",
        "em\u{2003}sp",
    ] {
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
    let refused = |run, want| {
        support::assert_refused(
            world.rig.observer(),
            world.store.records(),
            &world.rig.destination,
            want,
            || world.call_as(&retriever, &world.lease, run, &query).result,
        );
    };
    refused(unbegun, KernelError::NotFound(Key::TraceEntry(checkpoint)));
    let second = world.rig.leased_task("task-2");
    let theirs = tod_core::records::RunId::mint(world.rig.at(), world.rig.draw()).unwrap();
    world.rig.kernel.begin_run(&second, theirs, &[]).unwrap();
    refused(theirs, KernelError::WrongTask);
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
                || line.trim() == "name = \"retrieval\""
                || line.trim() == "name = \"acceptance_retrieval\"";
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
    let mut dirs = vec![root];
    while let Some(dir) = dirs.pop() {
        for entry in std::fs::read_dir(&dir).unwrap() {
            let entry = entry.unwrap();
            let (path, kind) = (entry.path(), entry.file_type().unwrap());
            let rust = path.extension().is_some_and(|rs| rs == "rs");
            if kind.is_dir() && path.file_name().is_some_and(|name| name != "tests") {
                dirs.push(path);
            } else if kind.is_file() && rust {
                sources.push(std::fs::read_to_string(&path).unwrap());
            } else {
                assert!(kind.is_file() || kind.is_dir(), "{}", path.display());
            }
        }
    }
    assert!(sources.len() > 100, "the crates' sources are read");
    assert!(
        sources
            .iter()
            .all(|text| !text.contains(".enable(") && !text.contains("::enable(")),
        "no source of crates/ outside tests/ calls enable"
    );
}

#[test]
fn a_binding_that_grants_no_find_gets_no_find_and_its_sources_are_denied() {
    let world = World::new();
    let _ = world.record("memo", "key-1", TOKEN);
    world.wrapper.twist(Twist::ReadOnly);
    let called = world.call(&world.on(), &world.query(&["memo"]));
    assert_eq!(called.result, Ok(lacking(&[("memo", GapKind::Denied)])));
    assert_eq!(world.logged(), ["bind"], "one Bind and no Find");
    assert_eq!(world.wrapper.fired(), [Twist::ReadOnly]);
    assert_eq!(
        called.payloads,
        [format!(
            "retrieval-gap 1\n{}memo denied\n",
            bind_line(&world)
        )]
    );
}

#[test]
fn a_failed_read_of_the_identity_returns_the_stores_error_and_sends_nothing() {
    let world = World::new();
    world.store.fail_get_of(
        Key::Scope(world.rig.scope),
        tod_core::port_error::PortErrorKind::Unavailable,
    );
    let called = world.call(&world.on(), &world.query(&["memo"]));
    assert_eq!(called.result, Err(KernelError::Unavailable));
    assert_eq!(world.store.ran().read_faults, 1, "the fault fired");
    assert!(
        called.entries.is_empty() && called.puts == 0,
        "no gap entry"
    );
    assert_eq!(world.logged(), Vec::<&str>::new(), "no request leaves");
}

#[test]
fn the_home_rule_reads_its_rows_again_when_a_peer_commits_between_them() {
    let world = World::new();
    let rig = &world.rig;
    let (second, child) = world.leased_apart();
    let run = tod_core::records::RunId::mint(rig.at(), rig.draw()).unwrap();
    rig.kernel.begin_run(&second, run, &[]).unwrap();
    world.put(Record::Scope(rig.scope_record(rig.scope, None, &[])));
    let denying = rig.scope_record(child, Some(rig.scope), &[]);
    let reading = rig.scope_record(rig.scope, None, &[rig.scope]);
    let (child_put, root_put) = (
        world.peer_put(Record::Scope(denying)),
        world.peer_put(Record::Scope(reading)),
    );
    let swap = world.peer(move || {
        child_put();
        root_put();
    });
    let (store, key) = (world.store.clone(), Key::Scope(child));
    let (again, last) = (store.clone(), key.clone());
    let skip = move || again.after_get(last.clone(), move || drop(last));
    world.store.after_get(key.clone(), move || {
        skip();
        store.after_get(key, swap);
    });
    let before = world.store.reads(&Key::Scope(child));
    let query = world.query(&["memo"]);
    let called = world.call_as(&world.on(), &second, run, &query);
    assert_eq!(called.result, Ok(lacking(&[("memo", GapKind::Denied)])));
    assert_eq!(called.payloads, ["retrieval-gap 1\nmemo denied\n"]);
    assert_eq!(world.logged(), Vec::<&str>::new(), "no Bind");
    assert_eq!(world.store.ran().after_get, 3, "the swap ran");
    assert_eq!(
        world.store.reads(&Key::Scope(child)) - before,
        6,
        "the identity's walk, then two walks of the home rule"
    );
}

#[test]
fn a_wired_switch_left_off_stands_ahead_of_the_class_and_the_chain() {
    let world = World::new();
    let retriever = world.retriever(true);
    let called = world.call(&retriever, &world.query(&["memo", "temp"]));
    assert_eq!(called.result, Ok(lacking(&[("memo", OFF), ("temp", OFF)])));
    let lines = "memo unavailable switched-off\ntemp unavailable switched-off\n";
    assert_eq!(called.payloads, [format!("retrieval-gap 1\n{lines}")]);
    let rig = &world.rig;
    let mut root = rig.scope_record(rig.scope, None, &[]);
    root.parent = Some(tod_core::records::ScopeId::mint(rig.at(), rig.draw()).unwrap());
    world.put(Record::Scope(root));
    let called = world.call(&retriever, &world.query(&["memo"]));
    assert_eq!(called.result, Ok(lacking(&[("memo", OFF)])), "not Denied");
    assert_eq!(
        called.payloads,
        ["retrieval-gap 1\nmemo unavailable switched-off\n"]
    );
    assert_eq!(world.logged(), Vec::<&str>::new(), "no request leaves");
}

#[test]
fn a_partial_keeps_the_more_its_find_states_and_the_items_keep_the_rank_order() {
    let world = World::new();
    let first = world.record("memo", "key-1", &format!("{TOKEN} {TOKEN}"));
    let _ = world.record("memo", "key-2", TOKEN);
    let sources = vec![name("memo"), name("temp")];
    let query = GatherQuery::new(TOKEN, 1, 10_000, sources, None, None).unwrap();
    let called = world.call(&world.on(), &query);
    let transient = GapKind::Withheld(Retention::Transient);
    let want = Gathered::Partial {
        items: vec![item("memo", &first)],
        more: true,
        gaps: gaps(&[("temp", transient)]),
    };
    assert_eq!(called.result, Ok(want));
    let world = World::new();
    let low = world.record("memo", "key-1", TOKEN);
    let high = world.record("memo", "key-3", &format!("{TOKEN} {TOKEN} {TOKEN}"));
    let middle = world.record("notes", "key-2", &format!("{TOKEN} {TOKEN}"));
    let called = world.call(&world.on(), &world.query(&["memo", "notes"]));
    let items = vec![
        item("memo", &high),
        item("notes", &middle),
        item("memo", &low),
    ];
    assert_eq!(
        called.result,
        Ok(Gathered::Whole { items, more: false }),
        "the provider's rank order, not the order of source and key"
    );
}

#[test]
fn a_failed_find_under_a_narrower_grant_leaves_the_ungranted_source_denied_alone() {
    let world = World::new();
    world.provider.take_source(world.identity, name("refs"));
    world.wrapper.twist(Twist::RejectFind);
    let called = world.call(&world.on(), &world.query(&["memo", "notes", "refs"]));
    let want = [
        ("memo", GapKind::Rejected),
        ("notes", GapKind::Rejected),
        ("refs", GapKind::Denied),
    ];
    assert_eq!(called.result, Ok(lacking(&want)));
    let lines = "memo rejected\nnotes rejected\nrefs denied\n";
    assert_eq!(
        called.payloads,
        [format!("retrieval-gap 1\n{}{lines}", bind_line(&world))]
    );
    let [Logged::Bind(bind), Logged::Find(find)] = &world.provider.requests()[..] else {
        panic!()
    };
    assert_eq!(bind.sources.len(), 3);
    assert_eq!(find.sources, [name("memo"), name("notes")]);
    assert_eq!(world.wrapper.fired(), [Twist::RejectFind]);
}

#[test]
fn a_hit_of_a_source_the_bind_asked_and_the_binding_did_not_grant_drops_the_reply() {
    let world = World::new();
    let _ = world.record("memo", "key-1", TOKEN);
    world.provider.take_source(world.identity, name("notes"));
    let planted = MemoryKey::new("key-wqpzx").unwrap();
    let hit = Hit::Memory(name("notes"), planted, Revision::new("r1").unwrap());
    world.wrapper.twist(Twist::AddHit(hit.clone()));
    let called = world.call(&world.on(), &world.query(&["memo", "notes"]));
    let want = [("memo", DROPPED), ("notes", GapKind::Denied)];
    assert_eq!(called.result, Ok(lacking(&want)));
    let [Logged::Bind(bind), Logged::Find(find)] = &world.provider.requests()[..] else {
        panic!()
    };
    assert_eq!(bind.sources, BTreeSet::from([name("memo"), name("notes")]));
    assert_eq!(find.sources, [name("memo")]);
    assert_eq!(world.wrapper.fired(), [Twist::AddHit(hit)]);
    let text = format!("{:?}{:?}{}", called.result, called.payloads, world.stores());
    assert!(!text.contains("key-wqpzx") && !text.contains("key-1"));
}

#[test]
fn a_lease_lost_behind_the_last_check_leaves_the_result_and_its_gap_entry() {
    for cancel in [true, false] {
        let world = World::new();
        let (_, step) = lose(&world, cancel);
        world.store.before_commit(step);
        let called = world.call(&world.retriever(false), &world.query(&["memo"]));
        assert_eq!(called.result, Ok(lacking(&[("memo", ABSENT)])), "{cancel}");
        assert_eq!(called.entries.len(), 1, "{cancel}: the entry stands");
        assert_eq!(world.store.ran().before_commit, 1, "{cancel}: the hook ran");
    }
    let world = World::new();
    world.store.lose_commit_reply_after(0);
    let before = world.rig.trace_entries().len();
    let query = world.query(&["memo"]);
    let answer = world
        .retriever(false)
        .gather(&world.kernel, &world.lease, world.run, &query);
    assert!(matches!(answer, Err(KernelError::Trace(_))), "{answer:?}");
    assert_eq!(
        world.rig.trace_entries().len(),
        before + 1,
        "the entry stands behind its lost reply"
    );
}

#[test]
fn a_reply_behind_the_deadline_is_dropped_and_one_at_the_deadline_is_taken() {
    use std::sync::atomic::Ordering::SeqCst;
    for (operation, logged) in [("bind", &["bind"][..]), ("find", &["bind", "find"])] {
        let world = World::new();
        let _ = world.record("memo", "key-pzqxv", TOKEN);
        let clock = world.rig.worker_store();
        let ran = world.on_call(operation, move || clock.advance(DEADLINE_MS + 1));
        let called = world.call(&world.on(), &world.query(&["memo", "refs"]));
        assert_eq!(
            called.result,
            Ok(lacking(&[("memo", DROPPED), ("refs", DROPPED)])),
            "a reply to the {operation} one millisecond behind the deadline"
        );
        assert_eq!(
            ran.load(SeqCst),
            1,
            "the clock moved inside the {operation}"
        );
        assert_eq!(world.logged(), logged, "{operation}");
        let lines = "memo unavailable dropped\nrefs unavailable dropped\n";
        assert_eq!(
            called.payloads,
            [format!("retrieval-gap 1\n{}{lines}", bind_line(&world))]
        );
        let text = format!("{:?}{}", called.result, world.stores());
        assert!(
            !text.contains("key-pzqxv"),
            "no key of the late reply stands"
        );
        world.quiet();
        let world = World::new();
        let key = world.record("memo", "key-1", TOKEN);
        let clock = world.rig.worker_store();
        let ran = world.on_call(operation, move || clock.advance(DEADLINE_MS));
        let called = world.call(&world.on(), &world.query(&["memo"]));
        let want = Gathered::Whole {
            items: vec![item("memo", &key)],
            more: false,
        };
        assert_eq!(
            called.result,
            Ok(want),
            "a reply to the {operation} at the deadline is taken"
        );
        assert_eq!(
            ran.load(SeqCst),
            1,
            "the clock moved inside the {operation}"
        );
        assert_eq!(world.logged(), ["bind", "find", "read"], "{operation}");
    }
}

#[test]
fn a_find_that_carries_a_candidate_is_sent_where_the_clock_reads_the_deadline() {
    use std::sync::atomic::Ordering::SeqCst;
    use tod_core::ports::record_store::RecordStore;
    let world = World::new();
    let subject = retrieval::subject();
    let kept = world.claim(subject, TOKEN, world.rig.scope);
    let clock = world.rig.worker_store();
    let ran = world.on_call("bind", move || clock.advance(DEADLINE_MS));
    let retriever = tod_listed(&world, true);
    retriever.enable();
    let called = world.call(&retriever, &world.about(subject, &[], 8));
    let want = Gathered::Whole {
        items: vec![retrieval::record_item(&kept, TOKEN)],
        more: false,
    };
    assert_eq!(
        called.result,
        Ok(want),
        "a Find at the deadline is sent and its reply is taken"
    );
    assert_eq!(ran.load(SeqCst), 1, "the clock moved inside the Bind");
    assert_eq!(world.logged(), ["bind", "find"]);
    let [_, Logged::Find(find)] = &world.provider.requests()[..] else {
        panic!("a Find follows the Bind");
    };
    let now = world.rig.worker_store().now().unwrap();
    assert_eq!(now, find.call.deadline, "the clock reads the deadline");
}

#[test]
fn a_binding_that_grants_no_source_gets_no_find_and_each_source_is_denied() {
    let world = World::new();
    let _ = world.record("memo", "key-1", TOKEN);
    world.wrapper.twist(Twist::NoSource);
    let called = world.call(&world.on(), &world.query(&["memo", "refs"]));
    let denied = [("memo", GapKind::Denied), ("refs", GapKind::Denied)];
    assert_eq!(called.result, Ok(lacking(&denied)));
    assert_eq!(world.logged(), ["bind"], "one Bind and no Find");
    assert_eq!(world.wrapper.fired(), [Twist::NoSource]);
    let lines = "memo denied\nrefs denied\n";
    assert_eq!(
        called.payloads,
        [format!("retrieval-gap 1\n{}{lines}", bind_line(&world))]
    );
    world.quiet();
    let called = world.call(&world.on(), &world.query(&["memo", "refs"]));
    assert!(
        matches!(called.result, Ok(Gathered::Whole { .. })),
        "the provider's own binding grants both sources"
    );
    assert_eq!(world.logged(), ["bind", "bind", "find", "read"]);
}

#[test]
fn one_key_under_two_sources_is_two_hits() {
    let world = World::new();
    let memo = world.record("memo", "key-1", &format!("{TOKEN} {TOKEN}"));
    let notes = world.record("notes", "key-1", TOKEN);
    let called = world.call(&world.on(), &world.query(&["memo", "notes"]));
    let items = vec![item("memo", &memo), item("notes", &notes)];
    assert_eq!(
        called.result,
        Ok(Gathered::Whole { items, more: false }),
        "one key text under two sources is no hit twice"
    );
    assert_eq!(world.logged(), ["bind", "find", "read", "read"]);
}

#[test]
fn a_mint_that_gives_no_id_sends_no_request_and_each_source_the_call_reached_is_rejected() {
    use tod_core::records::Timestamp;
    use tod_core::trace::TraceError;
    let past = Timestamp::from_millis(1 << 48);
    let rows = [
        (
            "ahead of the Bind",
            false,
            &[][..],
            "memo rejected\nnotes rejected\n",
        ),
        (
            "ahead of the Find",
            true,
            &["bind"],
            "memo rejected\nnotes denied\n",
        ),
    ];
    for (place, inside, sent, lines) in rows {
        let world = World::new();
        let _ = world.record("memo", "key-1", TOKEN);
        world.provider.take_source(world.identity, name("notes"));
        let clock = world.clock.clone();
        let ran = match inside {
            true => Some(world.on_call("bind", move || clock.set(past))),
            false => {
                clock.set(past);
                None
            }
        };
        let retriever = world.on();
        let query = world.query(&["memo", "notes", "temp"]);
        let (before, sends) = (world.untraced(), world.rig.destination.log());
        let traces = support::snapshot(world.rig.observer());
        let commits = world.store.records().commits();
        let refused = retriever.gather(&world.kernel, &world.lease, world.run, &query);
        let want = KernelError::Trace(TraceError::IdUnavailable);
        assert_eq!(refused, Err(want), "{place}");
        assert_eq!(
            (world.untraced(), world.rig.destination.log()),
            (before, sends),
            "{place}: a refused call writes the entries of its requests alone"
        );
        let rows = support::snapshot(world.rig.observer());
        let added = retrieval::added_traces(&traces, &rows);
        let made = (world.store.records().commits() - commits) as usize;
        assert_eq!((added.len(), made), (sent.len(), sent.len()), "{place}");
        assert_eq!(world.logged(), sent, "no request leaves {place}");
        if let Some(ran) = ran {
            let runs = ran.load(std::sync::atomic::Ordering::SeqCst);
            assert_eq!(runs, 1, "the clock moved inside the Bind");
        }
        let line = match inside {
            true => bind_line(&world),
            false => String::new(),
        };
        let payload = format!("retrieval-gap 1\n{line}{lines}temp withheld transient\n");
        let task = world.rig.task(world.lease.task).0;
        assert_eq!(
            *world.blobs.puts.lock().unwrap(),
            [(task.compartment, payload.into_bytes())],
            "{place}: the one put names each source the call reached as rejected"
        );
    }
    let world = World::new();
    let key = world.record("memo", "key-1", TOKEN);
    world.clock.set(Timestamp::from_millis((1 << 48) - 1));
    let called = world.call(&world.on(), &world.query(&["memo"]));
    let want = Gathered::Whole {
        items: vec![item("memo", &key)],
        more: false,
    };
    assert_eq!(
        called.result,
        Ok(want),
        "a clock at the last millisecond an id holds"
    );
}

#[test]
fn a_hit_under_a_denied_or_an_unavailable_cover_is_not_used_and_the_reply_is_kept() {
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
    for (lay, kind, words) in [
        (take, GapKind::Denied, "denied"),
        (down, OUT, "unavailable unavailable"),
    ] {
        let world = World::new();
        let _ = world.record("memo", "key-1", TOKEN);
        let notes = world.record("notes", "key-2", TOKEN);
        lay(&world);
        let planted = MemoryKey::new("key-wqpzx").unwrap();
        let hit = Hit::Memory(name("memo"), planted, Revision::new("r1").unwrap());
        world.wrapper.twist(Twist::AddHit(hit.clone()));
        let called = world.call(&world.on(), &world.query(&["memo", "notes"]));
        assert_eq!(
            called.result,
            Ok(holding(vec![item("notes", &notes)], &[("memo", kind)])),
            "{words}: the other source's key is used and the reply is not dropped"
        );
        assert_eq!(
            called.payloads,
            [format!(
                "retrieval-gap 1\n{}memo {words}\n",
                bind_line(&world)
            )]
        );
        assert_eq!(world.logged(), ["bind", "find", "read"], "{words}");
        assert_eq!(world.wrapper.fired(), [Twist::AddHit(hit)], "{words}");
        let text = format!("{:?}{:?}{}", called.result, called.payloads, world.stores());
        assert!(
            !text.contains("key-wqpzx") && !text.contains("key-1"),
            "{words}: no key of the barred source stands"
        );
    }
}

#[test]
fn an_off_state_answers_ahead_of_the_rows_of_the_identity() {
    use tod_core::port_error::PortErrorKind;
    for (wired, kind) in [(false, ABSENT), (true, OFF)] {
        let world = World::new();
        world
            .store
            .fail_get_of(Key::Scope(world.rig.scope), PortErrorKind::Unavailable);
        let retriever = world.retriever(wired);
        if !wired {
            retriever.enable();
        }
        let called = world.call(&retriever, &world.query(&["memo"]));
        assert_eq!(
            called.result,
            Ok(lacking(&[("memo", kind)])),
            "wired {wired}: the off state answers and the store's fault is not met"
        );
        assert_eq!(world.store.ran().read_faults, 0, "wired {wired}");
        let called = world.call(&world.on(), &world.query(&["memo"]));
        assert_eq!(
            called.result,
            Err(KernelError::Unavailable),
            "wired {wired}: the same fault ends a call that reads the identity"
        );
        assert_eq!(world.store.ran().read_faults, 1, "wired {wired}");
        assert_eq!(
            world.logged(),
            Vec::<&str>::new(),
            "wired {wired}: no request leaves"
        );
    }
}

fn tod_listed(world: &World, wired: bool) -> tod_kernel::Retriever {
    let provider = wired.then(|| world.wrapper.clone() as std::sync::Arc<dyn Retrieval>);
    let mut list = retrieval::list();
    list.insert(name("tod"), Retention::Durable);
    tod_kernel::Retriever::new(provider, list)
}

#[test]
fn an_off_state_answers_a_subject_with_no_claim_ahead_of_the_scope_chain() {
    use tod_core::port_error::PortErrorKind;
    use tod_core::ports::record_store::IndexEntry;
    for (wired, kind) in [(false, ABSENT), (true, OFF)] {
        let world = World::new();
        world
            .store
            .fail_get_of(Key::Scope(world.rig.scope), PortErrorKind::Unavailable);
        let query = world.about(retrieval::subject(), &["memo"], 8);
        let entry = IndexEntry::ResultOf(retrieval::subject());
        let looked = || {
            let reads = world.store.page_reads();
            reads.iter().filter(|(read, _)| *read == entry).count()
        };
        let retriever = tod_listed(&world, wired);
        if !wired {
            retriever.enable();
        }
        let called = world.call(&retriever, &query);
        assert_eq!(
            called.result,
            Ok(lacking(&[("memo", kind)])),
            "wired {wired}: the off state answers and the store's fault is not met"
        );
        assert_eq!(world.store.ran().read_faults, 0, "wired {wired}");
        assert_eq!(looked(), 1, "wired {wired}: the subject's claims are read");
        let retriever = tod_listed(&world, true);
        retriever.enable();
        let called = world.call(&retriever, &query);
        assert_eq!(
            called.result,
            Err(KernelError::Unavailable),
            "wired {wired}: the same fault ends a call that reads the chain"
        );
        assert_eq!(looked(), 1, "wired {wired}: the chain is read first");
        assert_eq!(world.store.ran().read_faults, 1, "wired {wired}");
        assert_eq!(
            world.logged(),
            Vec::<&str>::new(),
            "wired {wired}: no request leaves"
        );
    }
}

#[test]
fn a_second_enable_leaves_the_switch_on_and_a_disable_of_an_off_switch_leaves_it_off() {
    let world = World::new();
    let query = world.query(&["memo"]);
    let retriever = world.retriever(true);
    let off = Ok(lacking(&[("memo", OFF)]));
    let whole = Ok(Gathered::Whole {
        items: vec![],
        more: false,
    });
    retriever.disable();
    assert_eq!(
        world.call(&retriever, &query).result,
        off,
        "a disable of a switch that never stood on"
    );
    assert_eq!(world.logged(), Vec::<&str>::new(), "no request leaves");
    retriever.enable();
    retriever.enable();
    assert_eq!(
        world.call(&retriever, &query).result,
        whole,
        "a second enable"
    );
    assert_eq!(world.logged(), ["bind", "find"]);
    retriever.disable();
    retriever.disable();
    assert_eq!(
        world.call(&retriever, &query).result,
        off,
        "a second disable"
    );
    assert_eq!(
        world.logged(),
        ["bind", "find"],
        "no request leaves behind the second disable"
    );
    retriever.enable();
    assert_eq!(
        world.call(&retriever, &query).result,
        whole,
        "one enable behind two disables"
    );
    assert_eq!(world.logged(), ["bind", "find", "bind", "find"]);
}

#[test]
fn a_disable_inside_a_call_answers_ahead_of_a_clock_fault() {
    use std::sync::atomic::Ordering::SeqCst;
    for (operation, logged) in [("bind", &["bind"][..]), ("find", &["bind", "find"])] {
        let world = World::new();
        let retriever = std::sync::Arc::new(world.on());
        let (held, store) = (retriever.clone(), world.store.clone());
        let ran = world.on_call(operation, move || {
            held.disable();
            store.fail_next_clock(tod_core::port_error::PortErrorKind::Unavailable);
        });
        let query = world.query(&["memo"]);
        let (entries, puts) = (
            world.rig.trace_entries().len(),
            world.blobs.puts.lock().unwrap().len(),
        );
        let answer = retriever.gather(&world.kernel, &world.lease, world.run, &query);
        assert!(
            matches!(answer, Err(KernelError::Trace(_))),
            "{operation}: the fault meets the write of the gap entry: {answer:?}"
        );
        assert_eq!(ran.load(SeqCst), 1, "the hook ran inside the {operation}");
        assert_eq!(world.logged(), logged, "{operation}");
        let payloads = world.blobs.puts.lock().unwrap()[puts..].to_vec();
        let [(_, payload)] = &payloads[..] else {
            panic!("{operation}: one payload put: {payloads:?}")
        };
        assert_eq!(
            String::from_utf8_lossy(payload),
            format!(
                "retrieval-gap 1\n{}memo unavailable switched-off\n",
                bind_line(&world)
            ),
            "{operation}: the switch answered ahead of the clock"
        );
        assert_eq!(
            world.rig.trace_entries().len(),
            entries + logged.len(),
            "{operation}: no entry beside those of the requests"
        );
    }
}

#[test]
fn a_task_moved_under_another_principal_inside_a_call_is_denied() {
    for (operation, logged) in [("bind", &["bind"][..]), ("find", &["bind", "find"])] {
        let world = World::new();
        let rig = &world.rig;
        let _ = world.record("memo", "key-pzqxv", TOKEN);
        let child = tod_core::records::ScopeId::mint(rig.at(), rig.draw()).unwrap();
        rig.put(Record::Scope(rig.scope_record(
            child,
            Some(rig.scope),
            &[rig.scope],
        )));
        let mut task = rig.task(world.lease.task).0;
        task.scope = child;
        let chain = rig.row(&Key::Scope(rig.scope)).version();
        let moved = support::peer_put(rig, Record::Task(task));
        world.on_call(operation, world.peer(moved));
        let retriever = world.on();
        let query = world.query(&["memo"]);
        let called = world.call(&retriever, &query);
        assert_eq!(
            called.result,
            Ok(lacking(&[("memo", GapKind::Denied)])),
            "{operation}: the task row moved and the chain's row stands"
        );
        assert_eq!(world.logged(), logged, "{operation}");
        assert_eq!(
            called.payloads,
            [format!(
                "retrieval-gap 1\n{}memo denied\n",
                bind_line(&world)
            )],
            "{operation}: the bind line names the identity the Bind sent"
        );
        assert_eq!(
            rig.row(&Key::Scope(rig.scope)).version(),
            chain,
            "{operation}: the chain's row stands at the version the call read"
        );
        let now = world.kernel.identity(world.lease.task).unwrap();
        assert_eq!(now.workspace(), world.identity.workspace(), "{operation}");
        assert_ne!(
            now.principal(),
            world.identity.principal(),
            "{operation}: the task stands under another principal"
        );
        let theirs = world.record_as(now, "memo", "key-zvxqp", TOKEN);
        let next = world.call(&retriever, &query).result;
        let whole = Gathered::Whole {
            items: vec![item("memo", &theirs)],
            more: false,
        };
        assert_eq!(
            next,
            Ok(whole),
            "{operation}: the next call binds as the principal the task stands under"
        );
        assert!(
            !format!("{:?}{next:?}", called.result).contains("key-pzqxv"),
            "{operation}: no key of the first principal stands"
        );
    }
}

#[test]
fn the_identity_is_derived_once_and_once_more_for_a_row_that_moved_as_it_stood() {
    use std::sync::atomic::Ordering::SeqCst;
    let chain_reads = |world: &World, sources: &[&str]| {
        let key = Key::Scope(world.rig.scope);
        let before = world.store.reads(&key);
        let called = world.call(&world.on(), &world.query(sources));
        (called.result, world.store.reads(&key) - before)
    };
    let world = World::new();
    let transient = GapKind::Withheld(Retention::Transient);
    let (result, derived) = chain_reads(&world, &["temp"]);
    assert_eq!(
        result,
        Ok(lacking(&[("temp", transient)])),
        "a call that sends no request derives the identity once"
    );
    assert!(derived > 0, "the derivation reads the chain's row");
    let world = World::new();
    let key = world.record("memo", "key-1", TOKEN);
    let whole = Ok(Gathered::Whole {
        items: vec![item("memo", &key)],
        more: false,
    });
    let (result, reads) = chain_reads(&world, &["memo"]);
    assert_eq!(result, whole, "no row moved");
    assert_eq!(
        reads,
        3 * derived + 2 + 3,
        "one derivation, one read of the chain's row behind the Bind and behind the Find, one derivation ahead of the Read and behind the Read that gave content, and one read of that row behind the entry of each of the three requests"
    );
    for operation in ["bind", "find"] {
        for (task_row, check) in [(true, 1), (false, 2)] {
            let world = World::new();
            let rig = &world.rig;
            let _ = world.record("memo", "key-1", TOKEN);
            let row = match task_row {
                true => Record::Task(rig.task(world.lease.task).0),
                false => rig.row(&Key::Scope(rig.scope)).into_record(),
            };
            let at = rig.row(&row.key()).version();
            let rewrite = support::peer_put(rig, row.clone());
            let ran = world.on_call(operation, world.peer(rewrite));
            let (result, reads) = chain_reads(&world, &["memo"]);
            let row_name = if task_row { "task" } else { "scope" };
            assert_eq!(
                result, whole,
                "{operation}: the {row_name} row rewritten as it stood leaves the identity"
            );
            assert_eq!(ran.load(SeqCst), 1, "{operation}: the rewrite ran");
            assert_eq!(
                rig.row(&row.key()).version(),
                at + 1,
                "{operation}: the {row_name} row moved to its next version"
            );
            assert_eq!(
                reads,
                4 * derived + check + 3,
                "{operation}: one more derivation for the {row_name} row that moved, and no other"
            );
        }
    }
}

#[test]
fn a_reference_only_source_under_a_part_cover_holds_its_part_and_its_withheld_hit() {
    let world = World::new();
    let _ = world.record("refs", "key-rqzvx", TOKEN);
    let _ = world.record("refs", "key-rzqxv", TOKEN);
    world
        .provider
        .fault(world.identity.workspace(), name("refs"), Fault::Part);
    let called = world.call(&world.on(), &world.query(&["refs"]));
    let reference = GapKind::Withheld(Retention::ReferenceOnly);
    assert_eq!(
        called.result,
        Ok(lacking(&[("refs", GapKind::Part), ("refs", reference)])),
        "one source holds each of its two gaps"
    );
    let lines = "refs part\nrefs withheld reference-only\n";
    assert_eq!(
        called.payloads,
        [format!("retrieval-gap 1\n{}{lines}", bind_line(&world))]
    );
    assert_eq!(world.logged(), ["bind", "find"]);
}

#[test]
fn a_kind_judged_behind_the_bind_stands_on_the_sources_of_the_bind_alone() {
    use std::sync::atomic::Ordering::SeqCst;
    for (late, kind, words) in [
        (false, OFF, "unavailable switched-off"),
        (true, DROPPED, "unavailable dropped"),
    ] {
        let world = World::new();
        let retriever = std::sync::Arc::new(world.on());
        let (held, clock) = (retriever.clone(), world.rig.worker_store());
        let ran = world.on_call("bind", move || match late {
            true => clock.advance(DEADLINE_MS + 1),
            false => held.disable(),
        });
        let called = world.call(&retriever, &world.query(&["memo", "temp", "unlisted"]));
        let transient = GapKind::Withheld(Retention::Transient);
        let gaps = [
            ("memo", kind),
            ("temp", transient),
            ("unlisted", GapKind::Rejected),
        ];
        assert_eq!(
            called.result,
            Ok(lacking(&gaps)),
            "{words}: a source that the Bind did not name keeps its own gap alone"
        );
        assert_eq!(ran.load(SeqCst), 1, "{words}: the hook ran inside the Bind");
        assert_eq!(world.logged(), ["bind"], "{words}");
        let lines = format!("memo {words}\ntemp withheld transient\nunlisted rejected\n");
        assert_eq!(
            called.payloads,
            [format!("retrieval-gap 1\n{}{lines}", bind_line(&world))],
            "{words}"
        );
    }
}

/// The first Read of a gathering over `refreshed` changes the key that the second Read names. Where `apart` is set,
/// the task stands in a child of the workspace's scope.
fn refreshed(apart: bool) -> World {
    let mut world = World::new();
    if apart {
        (world.lease, _) = world.leased_apart();
        world.run = RunId::mint(world.rig.at(), world.rig.draw()).unwrap();
        let mut task = world.rig.task(world.lease.task).0;
        task.exposed = true;
        world.put(Record::Task(task));
        let begun = (world.rig.kernel).begin_run(&world.lease, world.run, &[]);
        begun.unwrap();
        world.identity = world.kernel.identity(world.lease.task).unwrap();
    }
    for key in ["key-1", "key-2"] {
        let _ = world.record("memo", key, TOKEN);
    }
    let (provider, reader) = (world.provider.clone(), world.identity);
    world.on_call("read", move || {
        let Some(Logged::Read(read)) = provider.requests().pop() else {
            panic!("the hook runs inside a Read")
        };
        for key in ["key-1", "key-2"].map(|key| MemoryKey::new(key).unwrap()) {
            if key != read.key {
                drop(provider.record(Entry {
                    workspace: reader.workspace(),
                    source: name("memo"),
                    key,
                    content: Content::new(b"qzvkt later".to_vec()),
                    readers: BTreeSet::from([reader.principal()]),
                    provenance: Provenance::new("/srv/notes").unwrap(),
                }));
            }
        }
    });
    world
}

#[test]
fn each_request_of_a_gathering_leaves_behind_its_entry_and_none_behind_a_failed_one() {
    let logged = ["bind", "find", "read", "read", "read"];
    let world = refreshed(false);
    let called = world.call(&world.on(), &world.query(&["memo"]));
    assert!(matches!(called.result, Ok(Gathered::Whole { .. })));
    assert_eq!(world.logged(), logged, "two Reads and one refresh");
    let empty = PayloadRef::Stored(ContentHash::of(&[]));
    for (kind, count) in [("bind", 1), ("find", 1), ("read", 3)] {
        let kind = format!("retrieval-{kind}");
        let entries = world.rig.asked(world.lease.task, &kind, &[]);
        assert_eq!(entries.len(), count, "{kind}");
        let own = |entry: &TraceEntry| (entry.run, &entry.payload_ref) == (world.run, &empty);
        assert!(entries.iter().all(own), "{kind}: {entries:?}");
    }
    for (at, lost) in (0..5).flat_map(|at| [(at, false), (at, true)]) {
        let world = refreshed(false);
        let made = world.store.commit_attempts().len();
        match lost {
            true => world.store.lose_commit_reply_after(at),
            false => (world.store).refuse_attempt_after(made + at, CommitError::Unavailable),
        }
        let traces = world.rig.trace_entries().len();
        let (on, query) = (world.on(), world.query(&["memo"]));
        let ended = on.gather(&world.kernel, &world.lease, world.run, &query);
        assert_eq!(ended, Err(KernelError::Unavailable), "{at}, lost {lost}");
        assert_eq!(world.logged(), logged[..at], "{at}, lost {lost}");
        let stored = world.rig.trace_entries().len() - traces;
        assert_eq!(stored, at + usize::from(lost), "{at}, lost {lost}");
    }
}

/// Each step runs at the commit of the entry of the request at `at`, behind the checks that the host made. `behind`
/// marks a step that follows the commit.
#[test]
fn a_row_the_switch_or_the_deadline_moved_at_an_entry_s_commit_sends_no_request() {
    let cuts = ["scope", "task", "home", "grant behind", "switch", "renewed"];
    let each = (0..5).flat_map(|at| cuts.map(|cut| (at, cut)));
    let find = ["claim", "deadline", "switch behind", "lease behind"];
    let find = find.map(|cut| (1, cut)).into_iter();
    for (at, cut) in each.chain(find).chain([(0, "deep")]) {
        let world = refreshed(true);
        let rig = &world.rig;
        let found = world.claim(retrieval::subject(), TOKEN, rig.scope);
        let (apart, mut task) = (world.scope_id(), rig.task(world.lease.task).0);
        world.put(Record::Scope(rig.scope_record(apart, None, &[rig.scope])));
        let leaf = Key::Scope(task.scope);
        match cut {
            "home" => task.compartment = CompartmentId::of(task.scope),
            _ => task.scope = apart,
        }
        let retriever = std::sync::Arc::new(tod_listed(&world, true));
        retriever.enable();
        let (held, clock, store) = (retriever.clone(), rig.worker_store(), world.store.clone());
        let (other, lease) = (world.other.clone(), world.lease.clone());
        let again = |key: &Key| support::peer_put(rig, rig.row(key).into_record());
        let revoked = Record::Scope(rig.scope_record(rig.scope, None, &[]));
        let mut revoke = Some(support::peer_put(rig, revoked));
        let (claim, taken) = (found.0.clone(), world.take_lease());
        if cut == "lease behind" {
            clock.advance(tod_core::verbs::LEASE_TERM_MS - 1);
        }
        if cut == "deep" {
            rig.deepen(world.identity.principal().scope(), 63);
        }
        let step: support::Hook = match cut {
            "scope" => Box::new(again(&leaf)),
            "task" | "home" => Box::new(support::peer_put(rig, Record::Task(task))),
            "grant behind" => Box::new(move || {
                store.record_commits(move |_| revoke.take().into_iter().for_each(|step| step()));
            }),
            "claim" => Box::new(again(&claim)),
            "switch" => Box::new(move || held.disable()),
            "switch behind" => Box::new(move || store.before_get(claim, move || held.disable())),
            "lease behind" => Box::new(move || store.before_get(claim, taken)),
            "deep" => Box::new(|| ()),
            "renewed" => Box::new(move || assert!(other.renew(&lease).is_ok())),
            _ => Box::new(move || clock.advance(DEADLINE_MS + 1)),
        };
        world.store.before_commit(step);
        (0..at).for_each(|_| world.store.before_commit(|| ()));
        let query = world.about(retrieval::subject(), &["memo"], 8);
        let ended = retriever.gather(&world.kernel, &world.lease, world.run, &query);
        let found = vec![retrieval::record_item(&found, TOKEN)];
        let reach = [&["memo"][..], &["memo", "tod"]][usize::from(at < 2)];
        let lacks = |kind| {
            let gaps: Vec<_> = reach.iter().map(|source| (*source, kind)).collect();
            holding(found.clone(), &gaps)
        };
        let (want, left) = match cut {
            "renewed" | "deep" => (None, 5),
            "switch" | "switch behind" => (Some(Ok(lacks(OFF))), at),
            "deadline" => (Some(Ok(lacks(DROPPED))), at),
            "lease behind" => (Some(Err(KernelError::LeaseLost)), at),
            _ => (Some(Err(KernelError::Contended)), at),
        };
        assert_eq!(world.logged().len(), left, "{at}, {cut}");
        if let Ok(Gathered::Partial { .. }) = ended {
            let puts = world.blobs.puts.lock().unwrap();
            let text = String::from_utf8_lossy(&puts.last().unwrap().1);
            let named = text.contains(&bind_line(&world));
            assert_eq!(named, at > 0, "{at}, {cut}: the line of a Bind that left");
        }
        match want {
            Some(want) => assert_eq!(ended, want, "{at}, {cut}"),
            None => assert!(matches!(ended, Ok(Gathered::Whole { .. })), "{ended:?}"),
        }
    }
}
