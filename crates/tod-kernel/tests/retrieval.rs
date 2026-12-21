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
    Gathered::Partial {
        items: vec![],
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
    let called = world.call(&retriever, &world.query(&["memo", "refs"]));
    assert_eq!(
        called.result,
        Ok(lacking(&[("memo", ABSENT), ("refs", ABSENT)]))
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
    let gaps = partial(&world, &world.on(), &world.query(&["memo", "refs"]));
    assert_eq!(gaps, self::gaps(&[("memo", OUT), ("refs", OUT)]));
    assert_eq!(world.logged(), ["bind"], "the outage answered the one Bind");
    world.quiet();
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
fn a_lease_lost_inside_a_call_returns_the_kernels_error_with_no_gap_entry() {
    for (operation, logged) in [("bind", &["bind"][..]), ("find", &["bind", "find"])] {
        for cancel in [true, false] {
            let world = World::new();
            let _ = world.record("memo", "key-1", TOKEN);
            let (want, step): (_, Box<dyn FnOnce() + Send>) = match cancel {
                true => (KernelError::TaskCancelled, Box::new(world.cancel())),
                false => (KernelError::LeaseLost, Box::new(world.take_lease())),
            };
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
fn the_lease_is_judged_ahead_of_the_switch() {
    let world = World::new();
    let retriever = std::sync::Arc::new(world.on());
    let (held, cancel) = (retriever.clone(), world.cancel());
    world.on_call("find", move || {
        held.disable();
        cancel();
    });
    let called = world.call(&retriever, &world.query(&["memo"]));
    assert_eq!(called.result, Err(KernelError::TaskCancelled));
    assert_eq!(world.logged(), ["bind", "find"]);
}

#[test]
fn the_lease_is_judged_ahead_of_the_bind_and_ahead_of_the_result() {
    for (sources, logged) in [(&["memo"][..], 0), (&["temp"], 0), (&["memo"], 2)] {
        for cancel in [true, false] {
            let world = World::new();
            let _ = world.record("memo", "key-1", TOKEN);
            let (want, step): (_, Box<dyn FnOnce() + Send>) = match cancel {
                true => (KernelError::TaskCancelled, Box::new(world.cancel())),
                false => (KernelError::LeaseLost, Box::new(world.take_lease())),
            };
            let (store, task) = (world.store.clone(), Key::Task(world.lease.task));
            match logged {
                0 => world.store.after_get(Key::Scope(world.rig.scope), step),
                _ => world.on_call("find", move || store.after_get(task, step)),
            }
            let called = world.call(&world.on(), &world.query(sources));
            assert_eq!(called.result, Err(want), "{sources:?}");
            assert_eq!(world.logged().len(), logged, "{sources:?}");
        }
    }
}

#[test]
fn before_the_bind_an_unresolved_chain_or_a_task_away_from_home_is_denied_with_no_request() {
    let world = World::new();
    let rig = &world.rig;
    let mut root = rig.scope_record(rig.scope, None, &[]);
    root.parent = Some(tod_core::records::ScopeId::mint(rig.at(), rig.draw()).unwrap());
    rig.put(Record::Scope(root));
    let gaps = partial(&world, &world.on(), &world.query(&["memo"]));
    assert_eq!(
        gaps,
        self::gaps(&[("memo", GapKind::Denied)]),
        "an unresolved chain"
    );
    let gaps = partial(&world, &world.retriever(false), &world.query(&["memo"]));
    assert_eq!(
        gaps,
        self::gaps(&[("memo", ABSENT)]),
        "the provider stands first"
    );
    let world = World::new();
    let rig = &world.rig;
    rig.put(Record::Scope(rig.scope_record(rig.scope, None, &[])));
    let gaps = partial(&world, &world.on(), &world.query(&["memo", "refs"]));
    let denied = [("memo", GapKind::Denied), ("refs", GapKind::Denied)];
    assert_eq!(
        gaps,
        self::gaps(&denied),
        "a root that does not read its home"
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
fn a_transient_source_gets_no_request_and_an_unlisted_one_is_rejected() {
    let world = World::new();
    let key = world.record("memo", "key-1", TOKEN);
    let called = world.call(&world.on(), &world.query(&["memo", "temp", "unlisted"]));
    let withheld = GapKind::Withheld(Retention::Transient);
    let gaps = self::gaps(&[("temp", withheld), ("unlisted", GapKind::Rejected)]);
    let items = vec![item("memo", &key)];
    assert_eq!(
        called.result,
        Ok(Gathered::Partial {
            items,
            more: false,
            gaps
        })
    );
    let Some(Logged::Bind(bind)) = world.provider.requests().first().cloned() else {
        panic!()
    };
    assert_eq!(
        bind.sources,
        BTreeSet::from([name("memo")]),
        "the Bind names the durable source alone"
    );
    let world = World::new();
    assert_eq!(
        partial(&world, &world.on(), &world.query(&["temp"])),
        self::gaps(&[("temp", withheld)])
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
    let items = vec![item("memo", &durable)];
    let want = Gathered::Partial {
        items,
        more: false,
        gaps: gaps(&withheld),
    };
    assert_eq!(called.result, Ok(want));
    let [Logged::Bind(bind), Logged::Find(find)] = &world.provider.requests()[..] else {
        panic!()
    };
    assert_eq!(bind.sources, BTreeSet::from([name("memo"), name("refs")]));
    assert_eq!(find.sources, [name("memo"), name("refs")]);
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
    let world = World::new();
    let session = tod_core::ports::retrieval::SessionName::new("session-1").unwrap();
    let sources = vec![name("memo"), name("refs")];
    let query = GatherQuery::new(TOKEN, 8, 10_000, sources, Some(session.clone())).unwrap();
    let _ = world.call(&world.on(), &query);
    let Some(Logged::Bind(bind)) = world.provider.requests().first().cloned() else {
        panic!()
    };
    assert_eq!(
        (bind.identity, bind.session),
        (world.identity, Some(session))
    );
    assert_eq!(bind.sources, BTreeSet::from([name("memo"), name("refs")]));
    let operations = [
        tod_core::ports::retrieval::Operation::Find,
        tod_core::ports::retrieval::Operation::Read,
    ];
    assert_eq!(bind.operations, BTreeSet::from(operations));
    assert_eq!(bind.versions, BTreeSet::from([1]));
    let world = World::new();
    let _ = world.call(&world.on(), &world.query(&["refs"]));
    let Some(Logged::Bind(bind)) = world.provider.requests().first().cloned() else {
        panic!()
    };
    let find = BTreeSet::from([tod_core::ports::retrieval::Operation::Find]);
    assert_eq!(
        (bind.operations, bind.session),
        (find, None),
        "a reference-only source asks Find alone"
    );
}

#[test]
fn each_refusal_of_the_bind_gives_its_gap_and_no_find_follows() {
    let refusals = [
        (Some(Refusal::Version(BTreeSet::from([2]))), OUT),
        (None, GapKind::Denied),
        (Some(Refusal::Session), GapKind::Rejected),
        (Some(Refusal::Unavailable), OUT),
        (Some(Refusal::Rejected), GapKind::Rejected),
    ];
    for (refusal, kind) in refusals {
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
        let gaps = partial(&world, &world.on(), &world.query(&["memo", "refs"]));
        assert_eq!(
            gaps,
            self::gaps(&[("memo", kind), ("refs", kind)]),
            "{refusal:?}"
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
    }
}

#[test]
fn a_binding_for_another_identity_under_another_version_or_another_request_is_dropped() {
    let world = World::new();
    let rig = &world.rig;
    let child = rig.scope_record(
        tod_core::records::ScopeId::mint(rig.at(), rig.draw()).unwrap(),
        Some(rig.scope),
        &[rig.scope],
    );
    let other = tod_core::identity::Identity::of_chain([
        &child,
        &rig.scope_record(rig.scope, None, &[rig.scope]),
    ])
    .unwrap();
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
        let gaps = partial(&world, &retriever, &query);
        assert_eq!(
            gaps,
            self::gaps(&[("memo", DROPPED), ("refs", DROPPED)]),
            "{twist:?}"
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
fn a_source_the_binding_did_not_grant_is_denied_and_not_asked() {
    let world = World::new();
    let (memo, notes) = (
        world.record("memo", "key-1", TOKEN),
        world.record("notes", "key-2", TOKEN),
    );
    world.provider.take_source(world.identity, name("refs"));
    let called = world.call(&world.on(), &world.query(&["memo", "notes", "refs"]));
    let items = vec![item("memo", &memo), item("notes", &notes)];
    let gaps = gaps(&[("refs", GapKind::Denied)]);
    assert_eq!(
        called.result,
        Ok(Gathered::Partial {
            items,
            more: false,
            gaps
        })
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
    assert_eq!(called.payloads.len(), 1);
    let bind = format!(
        "bind {} {}",
        hex(world.identity.workspace().scope()),
        hex(world.identity.principal().scope())
    );
    assert_eq!(
        called.payloads[0],
        format!("retrieval-gap 1\n{bind}\nmemo part\n")
    );
    let [Logged::Bind(sent), ..] = &world.provider.requests()[..] else {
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
    let gaps = gaps(&[("memo", GapKind::Stale)]);
    assert_eq!(
        called.result,
        Ok(Gathered::Partial {
            items: vec![item("notes", &notes)],
            more: false,
            gaps
        })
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
    let rows: [(Lay, &[(&str, GapKind)]); 5] = [
        (take, &[("memo", GapKind::Denied)]),
        (down, &[("memo", OUT)]),
        (out, &[("memo", OUT), ("notes", OUT)]),
        (restart, &[("memo", ENDED), ("notes", ENDED)]),
        (
            reject,
            &[("memo", GapKind::Rejected), ("notes", GapKind::Rejected)],
        ),
    ];
    for (at, (lay, want)) in rows.into_iter().enumerate() {
        let world = World::new();
        let _ = world.record("memo", "key-1", TOKEN);
        let notes = world.record("notes", "key-2", TOKEN);
        lay(&world);
        let called = world.call(&world.on(), &world.query(&["memo", "notes"]));
        let items = if want.len() == 1 {
            vec![item("notes", &notes)]
        } else {
            vec![]
        };
        let want = Gathered::Partial {
            items,
            more: false,
            gaps: gaps(want),
        };
        assert_eq!(called.result, Ok(want), "row {at}");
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
    let twists = [
        Twist::AddHit(Hit::Memory(name("memo"), planted(), revision())),
        Twist::AddHit(Hit::Memory(name("other"), planted(), revision())),
        Twist::Twice,
        Twist::FindVersion,
    ];
    for twist in twists {
        let world = World::new();
        let _ = world.record("memo", "key-1", TOKEN);
        world.wrapper.twist(twist.clone());
        let limit = if matches!(twist, Twist::AddHit(Hit::Memory(ref source, ..)) if *source == name("memo"))
        {
            1
        } else {
            8
        };
        let query =
            GatherQuery::new(TOKEN, limit, 10_000, vec![name("memo"), name("refs")], None).unwrap();
        let called = world.call(&world.on(), &query);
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
    let gaps = gaps(&[("notes", OUT)]);
    assert_eq!(
        called.result,
        Ok(Gathered::Partial {
            items: vec![item("memo", &memo)],
            more: false,
            gaps
        })
    );
    assert_eq!(world.wrapper.fired(), [Twist::Unreported(name("notes"))]);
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
    let entry = tod_core::ports::retrieval::Entry {
        workspace: principal.workspace(),
        source: name("memo"),
        key: MemoryKey::new("key-zvxqp").unwrap(),
        content: tod_core::ports::retrieval::Content::new(TOKEN.as_bytes().to_vec()),
        readers: BTreeSet::from([principal.principal()]),
        provenance: tod_core::ports::retrieval::Provenance::new("/srv/notes").unwrap(),
    };
    let theirs = (entry.key.clone(), world.provider.record(entry));
    let retriever = world.on();
    let first = world.call(&retriever, &world.query(&["memo"])).result;
    assert_eq!(
        first,
        Ok(Gathered::Whole {
            items: vec![item("memo", &own)],
            more: false
        })
    );
    let other = retriever.gather(&world.kernel, &second, run, &world.query(&["memo"]));
    assert_eq!(
        other,
        Ok(Gathered::Whole {
            items: vec![item("memo", &theirs)],
            more: false
        })
    );
    let binds: Vec<_> = world
        .provider
        .requests()
        .into_iter()
        .filter_map(|logged| match logged {
            Logged::Bind(bind) => Some(bind.identity),
            _ => None,
        })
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
        sources.iter().all(|text| !text.contains(".enable()")),
        "no source under src/ calls enable"
    );
}
