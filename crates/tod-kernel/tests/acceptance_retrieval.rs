use std::collections::{BTreeMap, BTreeSet};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use tod_core::ports::model_access::ModelAccess;
use tod_core::ports::record_store::{IndexEntry, PageLimit, Record, RecordStore};
use tod_core::ports::retrieval::{
    BindAnswer, BindRequest, Binding, Dropped, FindAnswer, FindRequest, ReadAnswer, ReadRequest,
    Reply,
};
use tod_core::ports::retrieval::{
    Candidate, Content, Fault, Freshness, Hit, Logged, MemoryKey, Operation, Provenance, Retrieval,
    Revision, Served, SessionName, SourceName,
};
use tod_core::records::{
    ClaimState, CompartmentId, CorrelationId, Cost, EffectKind, InstructionVersion, Key,
    ModelVersion, RunId, ScopeId, Serves, Statement, SubjectId, Task, TaskId, Timestamp,
};
use tod_core::verbs::{EffectRequest, ModelOutcome, ModelPolicy};
use tod_kernel::{
    EvidenceTurn, Gap, GapKind, GatherQuery, Gathered, Item, KernelError, Reason, Retention,
    Retriever, evidence_turn,
};

#[path = "support/p5_model.rs"]
#[allow(
    dead_code,
    reason = "the model path's support serves its own cases too"
)]
mod p5_model;
#[path = "support/retrieval.rs"]
mod retrieval;
mod support;

use retrieval::{
    DISCLOSURE, DUPLICATE, TOKEN, Twist, WRITE, Watch, World, holds, name, record_item, subject,
};
use support::{START, locked, tracker};

const OUT: GapKind = GapKind::Unavailable(Reason::Unavailable);
const DROPPED: GapKind = GapKind::Unavailable(Reason::Dropped);
const OFF: GapKind = GapKind::Unavailable(Reason::SwitchedOff);
const ENDED: GapKind = GapKind::Unavailable(Reason::Ended);
const DEADLINE: u64 = START + 10_000;

fn gaps(pairs: &[(&str, GapKind)]) -> BTreeSet<Gap> {
    let gap = |(source, kind): &(&str, GapKind)| Gap {
        source: name(source),
        kind: *kind,
    };
    pairs.iter().map(gap).collect()
}

fn partial(items: Vec<Item>, more: bool, pairs: &[(&str, GapKind)]) -> Gathered {
    Gathered::Partial {
        items,
        more,
        gaps: gaps(pairs),
    }
}

fn whole(items: Vec<Item>, more: bool) -> Gathered {
    Gathered::Whole { items, more }
}

fn listed(class: Retention) -> BTreeMap<SourceName, Retention> {
    let mut list = retrieval::list();
    list.insert(name("tod"), class);
    list
}

fn on(world: &World, class: Retention) -> Retriever {
    let provider = world.wrapper.clone() as Arc<dyn Retrieval>;
    let retriever = Retriever::new(Some(provider), listed(class));
    retriever.enable();
    retriever
}

fn tod(world: &World) -> Retriever {
    on(world, Retention::Durable)
}

fn policy() -> ModelPolicy {
    let model = ModelVersion::new("model-qz").unwrap();
    let rules = InstructionVersion::new("rules-qz").unwrap();
    ModelPolicy::new(model, rules, b"the host's rules qzrules: ".to_vec(), 40)
}

fn roomy() -> Cost {
    Cost::from_billionths(1 << 40)
}

fn items(result: &Gathered) -> &[Item] {
    match result {
        Gathered::Whole { items, .. } | Gathered::Partial { items, .. } => items,
    }
}

fn ids(world: &World) -> Vec<CorrelationId> {
    let id = |logged: &Logged| match logged {
        Logged::Bind(request) => request.call.id,
        Logged::Find(request) => request.call.id,
        Logged::Read(request) => request.call.id,
    };
    world.provider.requests().iter().map(id).collect()
}

fn distinct(ids: &[CorrelationId]) -> bool {
    ids.iter().collect::<BTreeSet<_>>().len() == ids.len()
}

fn ok(result: Result<Gathered, KernelError>) -> Gathered {
    result.expect("a result")
}

fn claims(world: &World, subject: SubjectId, texts: &[String]) -> Vec<(Key, u64)> {
    let home = world.rig.scope;
    texts
        .iter()
        .map(|text| world.claim(subject, text, home))
        .collect()
}

fn texts(count: usize) -> Vec<String> {
    (0..count)
        .map(|at| format!("{TOKEN} claim-{at:03}"))
        .collect()
}

fn found(world: &World) -> Vec<Candidate> {
    let find = world
        .provider
        .requests()
        .into_iter()
        .find_map(|logged| match logged {
            Logged::Find(find) => Some(find),
            _ => None,
        });
    find.expect("a Find").candidates
}

#[test]
fn a_disputed_claim_is_no_candidate_and_the_bind_names_no_source() {
    let world = World::new();
    let subject = subject();
    let text = format!("{TOKEN} kept-vqzxa");
    let kept = world.claim(subject, &text, world.rig.scope);
    let disputed = format!("{TOKEN} disputed-vqzxb");
    let _ = world.claim_as(subject, &disputed, world.rig.scope, ClaimState::Disputed);
    let called = world.call(&tod(&world), &world.about(subject, &[], 8));
    assert_eq!(
        called.result,
        Ok(whole(vec![record_item(&kept, &text)], false))
    );
    let [Logged::Bind(bind), Logged::Find(find)] = &world.provider.requests()[..] else {
        panic!("one Bind and one Find")
    };
    assert!(
        bind.sources.is_empty(),
        "the name tod is never a source of a Bind"
    );
    assert_eq!(bind.operations, BTreeSet::from([Operation::Find]));
    let sent = Candidate {
        key: kept.0.clone(),
        version: kept.1,
        text: Statement::new(&text).unwrap(),
    };
    assert_eq!(
        (find.sources.clone(), find.candidates.clone()),
        (vec![], vec![sent])
    );
}

#[test]
fn sixty_five_visible_claims_send_sixty_four_candidates_and_mark_a_part() {
    let world = World::new();
    let subject = subject();
    let kept = claims(&world, subject, &texts(66));
    let called = world.call(&tod(&world), &world.about(subject, &[], 8));
    let result = ok(called.result);
    assert_eq!(result.whole(), Err(&gaps(&[("tod", GapKind::Part)])));
    assert_eq!(items(&result).len(), 8);
    let sent = found(&world);
    assert_eq!(sent.len(), PageLimit::MAX.get());
    assert!(
        sent.iter()
            .zip(&kept)
            .all(|(sent, kept)| sent.key == kept.0)
    );
    assert!(
        world.store.reads(&kept[64].0) > 0,
        "the sixty-fifth is read"
    );
    assert_eq!(world.store.reads(&kept[65].0), 0, "no gate read follows it");
}

#[test]
fn a_reference_only_list_keeps_the_candidates_in_the_host_and_the_fallback_serves_them() {
    let world = World::new();
    let subject = subject();
    let text = texts(2);
    let kept = claims(&world, subject, &text);
    let memo = world.record("memo", "key-1", TOKEN);
    let list = on(&world, Retention::ReferenceOnly);
    let called = world.call(&list, &world.about(subject, &["memo"], 8));
    let records = vec![
        record_item(&kept[0], &text[0]),
        record_item(&kept[1], &text[1]),
    ];
    let mut want = vec![retrieval::memory("memo", &memo.0, &memo.1)];
    want.extend(records.clone());
    let withheld = GapKind::Withheld(Retention::ReferenceOnly);
    assert_eq!(
        called.result,
        Ok(partial(want, false, &[("tod", withheld)]))
    );
    let [Logged::Bind(bind), Logged::Find(find), Logged::Read(_)] = &world.provider.requests()[..]
    else {
        panic!("a Bind, a Find and a Read")
    };
    assert_eq!(bind.sources, BTreeSet::from([name("memo")]));
    assert!(find.candidates.is_empty(), "no candidate leaves the host");
    let alone = world.call(&list, &world.about(subject, &[], 8));
    assert_eq!(
        alone.result,
        Ok(partial(records, false, &[("tod", withheld)]))
    );
    assert_eq!(
        world.logged(),
        ["bind", "find", "read"],
        "nothing left to ask"
    );
}

fn moved(world: &World, key: &Key, text: &str) -> impl FnOnce() + Send + 'static {
    let Record::Claim(mut claim) = world.rig.row(key).into_record() else {
        panic!("a claim")
    };
    claim.statement = Statement::new(text).unwrap();
    world.peer_put(Record::Claim(claim))
}

#[test]
fn a_row_that_moves_between_the_gate_read_and_the_row_read_is_read_again() {
    let world = World::new();
    let subject = subject();
    let kept = claims(&world, subject, &texts(1)).remove(0);
    let text = format!("{TOKEN} moved-zqvxa");
    for hook in [Box::new(|| ()) as Box<dyn FnOnce() + Send>, Box::new(|| ())] {
        world.store.before_get(kept.0.clone(), hook);
    }
    world
        .store
        .before_get(kept.0.clone(), moved(&world, &kept.0, &text));
    let (result, _) = hooked(&world, &tod(&world), &world.about(subject, &[], 8));
    let now = (kept.0.clone(), world.rig.row(&kept.0).version());
    assert_eq!(now.1, kept.1 + 1, "the hook moved the row once");
    assert_eq!(result, Ok(whole(vec![record_item(&now, &text)], false)));
    assert_eq!(
        (found(&world)[0].version, found(&world)[0].text.as_str()),
        (now.1, text.as_str()),
        "the candidate holds the moved row"
    );
}

#[test]
fn a_claim_that_leaves_the_subject_index_inside_the_walk_is_no_candidate() {
    for change_subject in [false, true] {
        let world = World::new();
        let subject = subject();
        let text = texts(2);
        let kept = claims(&world, subject, &text);
        for hook in [Box::new(|| ()) as Box<dyn FnOnce() + Send>, Box::new(|| ())] {
            world.store.before_get(kept[1].0.clone(), hook);
        }
        let Record::Claim(mut claim) = world.rig.row(&kept[1].0).into_record() else {
            panic!("a claim")
        };
        if change_subject {
            claim.subject = SubjectId::mint(world.rig.at(), world.rig.draw()).unwrap();
        } else {
            claim.state = ClaimState::Claimed;
        }
        let unverified = world.peer(world.peer_put(Record::Claim(claim)));
        world.store.before_get(kept[1].0.clone(), unverified);
        let result = world
            .call(&tod(&world), &world.about(subject, &[], 8))
            .result;
        let version = world.rig.row(&kept[1].0).version();
        assert_eq!(version, kept[1].1 + 1, "the hook moved the row once");
        assert_eq!(
            result,
            Ok(whole(vec![record_item(&kept[0], &text[0])], false))
        );
        let sent: Vec<_> = found(&world).into_iter().map(|sent| sent.key).collect();
        assert_eq!(sent, [kept[0].0.clone()]);
    }
}

#[test]
fn a_row_that_moves_in_each_pass_ends_the_call_contended_with_nothing_sent() {
    let world = World::new();
    let subject = subject();
    let kept = claims(&world, subject, &texts(1)).remove(0);
    for pass in 0..8 {
        world.store.before_get(kept.0.clone(), || ());
        world.store.before_get(kept.0.clone(), || ());
        let text = format!("{TOKEN} moved-{pass}");
        world
            .store
            .before_get(kept.0.clone(), moved(&world, &kept.0, &text));
    }
    let (result, entries) = hooked(&world, &tod(&world), &world.about(subject, &[], 8));
    assert_eq!(result.err(), Some(KernelError::Contended));
    assert_eq!(world.rig.row(&kept.0).version(), kept.1 + 8, "eight moves");
    assert!(entries == 0 && world.logged().is_empty());
}

#[test]
fn a_row_that_moves_in_each_pass_of_the_gate_read_ends_inside_the_kernel_s_read() {
    let world = World::new();
    let subject = subject();
    let kept = claims(&world, subject, &texts(1)).remove(0);
    for pass in 0..8 {
        let text = format!("{TOKEN} moved-{pass}");
        world
            .store
            .after_get(kept.0.clone(), moved(&world, &kept.0, &text));
        world.store.after_get(kept.0.clone(), || ());
    }
    let (result, entries) = hooked(&world, &tod(&world), &world.about(subject, &[], 8));
    assert_eq!(result.err(), Some(KernelError::Contended));
    assert_eq!(world.rig.row(&kept.0).version(), kept.1 + 8);
    assert!(entries == 0 && world.logged().is_empty());
    let world = World::new();
    let kept = claims(&world, subject, &texts(1)).remove(0);
    let kind = tod_core::port_error::PortErrorKind::Unavailable;
    world.store.fail_get_of(kept.0.clone(), kind);
    let (result, _) = hooked(&world, &tod(&world), &world.about(subject, &[], 8));
    assert_eq!(result.err(), Some(KernelError::Unavailable));
    assert!(world.logged().is_empty());
}

#[test]
fn a_claim_changed_or_disputed_after_the_ranking_is_stale() {
    for dispute in [false, true] {
        let world = World::new();
        let subject = subject();
        let text = texts(2);
        let kept = claims(&world, subject, &text);
        let (rig, key) = (&world.rig, kept[0].0.clone());
        let Record::Claim(mut claim) = rig.row(&key).into_record() else {
            panic!("a claim")
        };
        match dispute {
            true => claim.state = ClaimState::Disputed,
            false => claim.statement = Statement::new("qzvkt rewritten-vxqzb").unwrap(),
        }
        world.on_call("find", world.peer_put(Record::Claim(claim)));
        let (result, _) = hooked(&world, &tod(&world), &world.about(subject, &[], 8));
        let want = partial(
            vec![record_item(&kept[1], &text[1])],
            false,
            &[("tod", GapKind::Stale)],
        );
        assert_eq!(result, Ok(want), "dispute {dispute}");
        assert_eq!(rig.row(&key).version(), kept[0].1 + 1, "the hook ran");
        assert_eq!(
            world.logged(),
            ["bind", "find"],
            "no Read names a Tod record's key"
        );
    }
}

fn hooked(
    world: &World,
    retriever: &Retriever,
    query: &GatherQuery,
) -> (Result<Gathered, KernelError>, usize) {
    let from = world.logged().len();
    let before = support::snapshot(world.rig.observer());
    let result = retriever.gather(&world.kernel, &world.lease, world.run, query);
    let (gaps, asked) = gained(world, &before, from);
    let left = world.logged().len() - from;
    assert_eq!(asked, left, "one entry for each request that left");
    (result, gaps)
}

/// The count of the gap entries that `world` gained behind `before`, and the count of the other entries it gained.
/// Each trace row of `before` stands at its version, and the other entries match the requests behind the first
/// `from` one for one, by id and kind.
#[track_caller]
fn gained(
    world: &World,
    before: &[tod_core::ports::record_store::Versioned],
    from: usize,
) -> (usize, usize) {
    let added = retrieval::added_traces(before, &support::snapshot(world.rig.observer()));
    let own = added.iter().map(|entry| (entry.kind.as_str(), entry.id));
    let (gaps, mut others): (Vec<_>, Vec<_>) = own.partition(|(kind, _)| *kind == "retrieval-gap");
    let requests = world.provider.requests();
    let left = requests[from..].iter().map(|request| {
        let (kind, call) = retrieval::asked(request);
        (kind, support::asked_id(kind, world.lease.task, call))
    });
    let mut left: Vec<_> = left.collect();
    others.sort();
    left.sort();
    let rule = "each request that left has one entry of its kind and id";
    assert_eq!(others, left, "{rule}");
    (gaps.len(), others.len())
}

#[test]
fn the_fallback_serves_the_kept_claims_in_key_order_up_to_the_limit_with_the_cause() {
    let text = texts(3);
    let serve = |kept: &[(Key, u64)]| {
        vec![
            record_item(&kept[0], &text[0]),
            record_item(&kept[1], &text[1]),
        ]
    };
    type Wired = fn(&World) -> Retriever;
    let cases: [(Wired, GapKind); 3] = [
        (
            |_| Retriever::new(None, listed(Retention::Durable)),
            GapKind::Unavailable(Reason::Absent),
        ),
        (|world| world.retriever(true), OFF),
        (
            |world| {
                world.provider.set_available(false);
                tod(world)
            },
            OUT,
        ),
    ];
    for (at, (retriever, kind)) in cases.into_iter().enumerate() {
        let world = World::new();
        let subject = subject();
        let kept = claims(&world, subject, &text);
        let retriever = retriever(&world);
        let called = world.call(&retriever, &world.about(subject, &["memo"], 2));
        let want = partial(serve(&kept), true, &[("tod", kind), ("memo", kind)]);
        assert_eq!(called.result, Ok(want), "case {at}");
        let sent = if at == 2 { vec!["bind"] } else { vec![] };
        assert_eq!(world.logged(), sent, "case {at}");
        let added = world.claim(subject, &format!("{TOKEN} added-qzvxe"), world.rig.scope);
        let called = world.call(&retriever, &world.about(subject, &[], 8));
        assert!(
            items(&ok(called.result))
                .contains(&record_item(&added, &format!("{TOKEN} added-qzvxe")))
        );
    }
    let world = World::new();
    world.provider.set_available(false);
    let called = world.call(&tod(&world), &world.about(subject(), &["memo"], 2));
    assert_eq!(
        called.result,
        Ok(partial(vec![], false, &[("memo", OUT)])),
        "a provider source has no fallback"
    );
}

#[test]
fn an_accepted_find_that_leaves_tod_s_source_down_is_followed_by_the_fallback() {
    let world = World::new();
    let subject = subject();
    let text = texts(3);
    let kept = claims(&world, subject, &text);
    let memo = [
        world.record("memo", "key-1", TOKEN),
        world.record("memo", "key-2", TOKEN),
    ];
    world
        .provider
        .fault(world.identity.workspace(), name("tod"), Fault::Down);
    let called = world.call(&tod(&world), &world.about(subject, &["memo"], 2));
    let mut want: Vec<Item> = memo
        .iter()
        .map(|(key, revision)| retrieval::memory("memo", key, revision))
        .collect();
    want.extend([
        record_item(&kept[0], &text[0]),
        record_item(&kept[1], &text[1]),
    ]);
    assert_eq!(
        called.result,
        Ok(partial(want, true, &[("tod", OUT)])),
        "up to twice the limit"
    );
    assert_eq!(found(&world).len(), 3, "the candidates went out");
    assert_eq!(world.logged(), ["bind", "find", "read", "read"]);
}

#[test]
fn a_candidate_revoked_while_the_bind_is_out_stays_out_of_the_find_and_result() {
    let world = World::new();
    let (subject, apart) = (subject(), world.scope_id());
    world.root_reads(&[apart]);
    let text = texts(2);
    let kept = [
        world.claim(subject, &text[0], world.rig.scope),
        world.claim(subject, &text[1], apart),
    ];
    let root = world
        .rig
        .scope_record(world.rig.scope, None, &[world.rig.scope]);
    let ran = world.on_call("bind", world.peer_put(Record::Scope(root)));
    let (result, entries) = hooked(&world, &tod(&world), &world.about(subject, &[], 8));
    assert_eq!(
        ran.load(std::sync::atomic::Ordering::SeqCst),
        1,
        "the revoke ran"
    );
    assert_eq!(
        result,
        Ok(partial(
            vec![record_item(&kept[0], &text[0])],
            false,
            &[("tod", GapKind::Denied)]
        ))
    );
    assert_eq!(entries, 1, "one gap entry");
    let sent: Vec<_> = found(&world).into_iter().map(|sent| sent.key).collect();
    assert_eq!(
        sent,
        [kept[0].0.clone()],
        "the Find carries only the claim the task still reads"
    );
}

#[test]
fn a_candidate_rewritten_or_disputed_while_the_bind_is_out_stays_out_of_the_find() {
    for (rewrite, state) in [(true, ClaimState::Verified), (false, ClaimState::Disputed)] {
        let world = World::new();
        let subject = subject();
        let text = texts(2);
        let kept = claims(&world, subject, &text);
        let Record::Claim(mut claim) = world.rig.row(&kept[1].0).into_record() else {
            panic!("a claim")
        };
        if rewrite {
            claim.statement = Statement::new(&format!("{TOKEN} rewritten-vqzte")).unwrap();
        }
        claim.state = state;
        let put = world.peer(world.peer_put(Record::Claim(claim)));
        let ran = world.on_call("bind", put);
        let result = world
            .call(&tod(&world), &world.about(subject, &[], 8))
            .result;
        assert_eq!(
            ran.load(std::sync::atomic::Ordering::SeqCst),
            1,
            "{state:?}"
        );
        let want = vec![record_item(&kept[0], &text[0])];
        assert_eq!(
            result,
            Ok(partial(want, false, &[("tod", GapKind::Stale)])),
            "{state:?}"
        );
        let walked = kept[..1]
            .iter()
            .zip(&text)
            .map(|((key, version), text)| Candidate {
                key: key.clone(),
                version: *version,
                text: Statement::new(text).unwrap(),
            });
        assert_eq!(
            found(&world),
            walked.collect::<Vec<_>>(),
            "the Find carries only the unchanged row: {state:?}"
        );
    }
}

#[test]
fn a_tod_cover_in_a_find_that_carried_no_candidate_leaves_the_fallback_on() {
    let world = World::new();
    let subject = subject();
    let text = texts(3);
    let kept = claims(&world, subject, &text);
    let memo = world.record("memo", "key-1", TOKEN);
    world.wrapper.twist(Twist::TodCover);
    let list = on(&world, Retention::ReferenceOnly);
    let called = world.call(&list, &world.about(subject, &["memo"], 2));
    assert_eq!(world.wrapper.fired(), [Twist::TodCover]);
    let want = vec![
        retrieval::memory("memo", &memo.0, &memo.1),
        record_item(&kept[0], &text[0]),
        record_item(&kept[1], &text[1]),
    ];
    let withheld = GapKind::Withheld(Retention::ReferenceOnly);
    assert_eq!(
        called.result,
        Ok(partial(want, true, &[("tod", withheld)])),
        "the kept claims follow the memory in key order"
    );
    assert!(found(&world).is_empty(), "no candidate leaves the host");
}

#[test]
fn a_binding_that_grants_find_alone_reads_no_durable_hit_and_denies_its_source() {
    let withheld = GapKind::Withheld(Retention::ReferenceOnly);
    for row in ["memo alone", "memo and refs", "refs alone", "no hit"] {
        let world = World::new();
        let task = child(&world, &[world.rig.scope]);
        let matching = if row == "no hit" {
            "unmatched zvqxr"
        } else {
            TOKEN
        };
        let _ = world.record_as(task.identity, "memo", "key-1", matching);
        let _ = world.record_as(task.identity, "refs", "key-2", TOKEN);
        let (sources, want): (&[&str], _) = match row {
            "memo and refs" => (
                &["memo", "refs"],
                vec![("memo", GapKind::Denied), ("refs", withheld)],
            ),
            "refs alone" => (&["refs"], vec![("refs", withheld)]),
            "memo alone" => (&["memo"], vec![("memo", GapKind::Denied)]),
            "no hit" => (&["memo"], vec![]),
            _ => panic!("a row of the list"),
        };
        let twisted = row != "refs alone";
        if twisted {
            world.wrapper.twist(Twist::FindOnly);
        }
        let before = world.rig.task(task.lease.task);
        assert!(!before.0.exposed && !before.0.read_private, "{row}");
        let query = world.query(sources);
        let called = world.call_as(&world.on(), &task.lease, task.run, &query);
        let fired = if twisted {
            vec![Twist::FindOnly]
        } else {
            vec![]
        };
        assert_eq!(world.wrapper.fired(), fired, "{row}");
        let result = if want.is_empty() {
            whole(vec![], false)
        } else {
            partial(vec![], false, &want)
        };
        assert_eq!(called.result, Ok(result), "{row}");
        assert_eq!(world.logged(), ["bind", "find"], "no Read: {row}");
        assert_eq!(
            world.rig.task(task.lease.task),
            before,
            "no task row is put: {row}"
        );
    }
}

#[test]
fn a_task_away_from_its_home_compartment_sends_tod_s_candidates_and_denies_each_provider_source() {
    let world = World::new();
    let task = away(&world, &[world.rig.scope]);
    let subject = subject();
    let text = [
        format!("{TOKEN} lower-vqzra"),
        format!("{TOKEN} {TOKEN} higher-vqzrb"),
    ];
    let kept = [
        world.claim(subject, &text[0], world.rig.scope),
        world.claim(subject, &text[1], world.rig.scope),
    ];
    assert!(
        kept[0].0 < kept[1].0,
        "the better match holds the higher key"
    );
    let _ = world.record_as(task.identity, "memo", "key-1", TOKEN);
    let query = world.about(subject, &["memo", "temp", "stray"], 1);
    let result = world
        .call_as(&tod(&world), &task.lease, task.run, &query)
        .result;
    let want = vec![record_item(&kept[1], &text[1])];
    assert_eq!(
        result,
        Ok(partial(
            want,
            true,
            &[
                ("memo", GapKind::Denied),
                ("temp", GapKind::Denied),
                ("stray", GapKind::Denied)
            ]
        )),
        "the ranked claim, and Denied on each provider source ahead of its class and the list"
    );
    let [Logged::Bind(bind), Logged::Find(find)] = &world.provider.requests()[..] else {
        panic!("one Bind and one Find")
    };
    assert!(bind.sources.is_empty(), "the Bind names no source");
    assert_eq!(bind.operations, BTreeSet::from([Operation::Find]));
    assert!(find.sources.is_empty());
    let sent: Vec<_> = find
        .candidates
        .iter()
        .map(|sent| sent.key.clone())
        .collect();
    assert_eq!(sent, [kept[0].0.clone(), kept[1].0.clone()]);
}

#[test]
fn a_watched_row_moved_behind_a_bind_that_names_no_source_is_judged_by_the_identity_alone() {
    for operation in ["bind", "find"] {
        let world = World::new();
        let task = away(&world, &[world.rig.scope]);
        let (rig, own) = (&world.rig, task.identity.principal().scope());
        let subject = subject();
        let text = [
            format!("{TOKEN} lower-vqzsa"),
            format!("{TOKEN} {TOKEN} higher-vqzsb"),
        ];
        let kept = [
            world.claim(subject, &text[0], own),
            world.claim(subject, &text[1], own),
        ];
        assert!(
            kept[0].0 < kept[1].0,
            "the better match holds the higher key"
        );
        let narrowed = rig.scope_record(own, Some(rig.scope), &[own]);
        let put = world.peer(world.peer_put(Record::Scope(narrowed)));
        let ran = world.on_call(operation, put);
        let before = rig.row(&Key::Scope(own)).version();
        let query = world.about(subject, &[], 1);
        let called = world.call_as(&tod(&world), &task.lease, task.run, &query);
        assert_eq!(
            ran.load(std::sync::atomic::Ordering::SeqCst),
            1,
            "{operation}"
        );
        assert_eq!(
            rig.row(&Key::Scope(own)).version(),
            before + 1,
            "{operation}"
        );
        assert_eq!(world.kernel.identity(task.lease.task), Ok(task.identity));
        assert_eq!(
            called.result,
            Ok(whole(vec![record_item(&kept[1], &text[1])], true)),
            "the ranked claim and no gap on tod: {operation}"
        );
        let [Logged::Bind(bind), Logged::Find(find)] = &world.provider.requests()[..] else {
            panic!("one Bind and one Find: {operation}")
        };
        assert!(bind.sources.is_empty() && find.sources.is_empty());
        let sent: Vec<_> = find.candidates.iter().map(|sent| &sent.key).collect();
        assert_eq!(sent, [&kept[0].0, &kept[1].0], "{operation}");
    }
    let world = World::new();
    let subject = subject();
    let _ = claims(&world, subject, &texts(2));
    let _ = world.record("memo", "key-1", TOKEN);
    let rig = &world.rig;
    let narrowed = rig.scope_record(rig.scope, None, &[]);
    let ran = world.on_call("bind", world.peer(world.peer_put(Record::Scope(narrowed))));
    let called = world.call(&tod(&world), &world.about(subject, &["memo"], 1));
    assert_eq!(ran.load(std::sync::atomic::Ordering::SeqCst), 1);
    let denied = [("memo", GapKind::Denied), ("tod", GapKind::Denied)];
    assert_eq!(called.result, Ok(partial(vec![], true, &denied)));
    assert_eq!(
        world.logged(),
        ["bind"],
        "a Bind that names a source takes no Find"
    );
}

#[test]
fn a_chain_moved_between_the_identity_and_the_home_rule_denies_every_asked_source_with_no_bind() {
    for reroot in [false, true] {
        let world = World::new();
        let rig = &world.rig;
        let subject = subject();
        let text = texts(1);
        let kept = claims(&world, subject, &text);
        let _ = world.record("memo", "key-1", TOKEN);
        let parent = world.scope_id();
        if reroot {
            world.put(Record::Scope(rig.scope_record(parent, None, &[rig.scope])));
        }
        let root = Key::Scope(rig.scope);
        let Record::Scope(mut moved) = rig.row(&root).into_record() else {
            panic!("a scope")
        };
        moved.parent = Some(parent);
        let swap = world.peer(world.peer_put(Record::Scope(moved)));
        let (store, at) = (world.store.clone(), root.clone());
        let arm = move || {
            store.after_get(at.clone(), || ());
            store.after_get(at, swap);
        };
        let walked = [Box::new(|| ()) as Box<dyn FnOnce() + Send>, Box::new(|| ())];
        for hook in walked
            .into_iter()
            .chain([Box::new(arm) as Box<dyn FnOnce() + Send>])
        {
            world.store.after_get(kept[0].0.clone(), hook);
        }
        let before = rig.row(&root).version();
        let called = world.call(&tod(&world), &world.about(subject, &["memo"], 8));
        assert_eq!(rig.row(&root).version(), before + 1, "reroot {reroot}");
        assert_eq!(world.logged(), Vec::<&str>::new(), "reroot {reroot}");
        let served = if reroot {
            vec![record_item(&kept[0], &text[0])]
        } else {
            vec![]
        };
        assert_eq!(
            called.result,
            Ok(partial(
                served,
                false,
                &[("memo", GapKind::Denied), ("tod", GapKind::Denied)]
            )),
            "reroot {reroot}"
        );
    }
}

#[test]
fn a_store_fault_at_the_reread_returns_the_kernel_s_error_and_no_gap_entry() {
    let world = World::new();
    let subject = subject();
    let kept = claims(&world, subject, &texts(1)).remove(0);
    let (store, key) = (world.store.clone(), kept.0.clone());
    let kind = tod_core::port_error::PortErrorKind::Unavailable;
    let armed = world.on_call("find", move || store.fail_get_of(key, kind));
    let faults = world.store.ran().read_faults;
    let called = world.call(&tod(&world), &world.about(subject, &[], 8));
    assert_eq!(armed.load(std::sync::atomic::Ordering::SeqCst), 1);
    assert_eq!(world.store.ran().read_faults, faults + 1, "the fault fired");
    assert_eq!(called.result, Err(KernelError::Unavailable));
    assert!(called.entries.is_empty(), "no gap entry");
    assert_eq!(world.logged(), ["bind", "find"]);
}

#[test]
fn a_record_hit_outside_the_candidates_or_at_another_version_drops_the_reply_whole() {
    for other in [false, true] {
        let world = World::new();
        let subject = subject();
        let text = [
            format!("{TOKEN} claim-000"),
            "unmatched claim-001".to_owned(),
        ];
        let kept = claims(&world, subject, &text);
        let hit = match other {
            false => Hit::Record(
                Key::Claim(tod_core::records::ClaimId::mint(world.rig.at(), 77).unwrap()),
                1,
            ),
            true => Hit::Record(kept[1].0.clone(), kept[1].1 + 1),
        };
        world.wrapper.twist(Twist::AddHit(hit.clone()));
        let called = world.call(&tod(&world), &world.about(subject, &[], 8));
        let want = vec![
            record_item(&kept[0], &text[0]),
            record_item(&kept[1], &text[1]),
        ];
        assert_eq!(
            called.result,
            Ok(partial(want, false, &[("tod", DROPPED)])),
            "other {other}"
        );
        assert_eq!(world.wrapper.fired(), [Twist::AddHit(hit)]);
    }
}

#[test]
fn a_candidate_revoked_inside_a_broken_find_stays_out_of_the_fallback() {
    let world = World::new();
    let (subject, apart) = (subject(), world.scope_id());
    world.root_reads(&[apart]);
    let text = texts(2);
    let kept = [
        world.claim(subject, &text[0], world.rig.scope),
        world.claim(subject, &text[1], apart),
    ];
    let narrowed = world.peer_put(Record::Scope(world.rig.scope_record(
        world.rig.scope,
        None,
        &[world.rig.scope],
    )));
    world.on_call("find", narrowed);
    world.wrapper.twist(Twist::Twice);
    let (result, entries) = hooked(&world, &tod(&world), &world.about(subject, &[], 8));
    assert_eq!(entries, 1, "one gap entry");
    assert_eq!(
        result,
        Ok(partial(
            vec![record_item(&kept[0], &text[0])],
            false,
            &[("tod", DROPPED), ("tod", GapKind::Denied)]
        ))
    );
    assert_eq!(world.wrapper.fired(), [Twist::Twice]);
    assert!(
        !items(&result.unwrap())
            .iter()
            .any(|item| item.bytes() == text[1].as_bytes())
    );
}

struct Child {
    lease: tod_core::verbs::Lease,
    run: RunId,
    identity: tod_core::identity::Identity,
}

fn child(world: &World, reads: &[ScopeId]) -> Child {
    placed(world, reads, true)
}

fn away(world: &World, reads: &[ScopeId]) -> Child {
    placed(world, reads, false)
}

fn placed(world: &World, reads: &[ScopeId], at_home: bool) -> Child {
    let rig = &world.rig;
    let scope = world.scope_id();
    let own = (!at_home).then_some(scope);
    if let Some(own) = own {
        world.root_reads(&[own]);
    }
    let reads: Vec<ScopeId> = reads.iter().copied().chain(own).collect();
    world.put(Record::Scope(rig.scope_record(
        scope,
        Some(rig.scope),
        &reads,
    )));
    let id = TaskId::mint(rig.at(), rig.draw()).unwrap();
    let home = CompartmentId::of(if at_home { rig.scope } else { scope });
    world.put(Record::Task(Task::new(
        id,
        Serves::Goal,
        scope,
        home,
        rig.at(),
    )));
    let lease = rig.kernel.claim(id).unwrap();
    let run = RunId::mint(rig.at(), rig.draw()).unwrap();
    rig.kernel.begin_run(&lease, run, &[]).unwrap();
    let identity = world.kernel.identity(id).unwrap();
    Child {
        lease,
        run,
        identity,
    }
}

fn gather_as(
    world: &World,
    retriever: &Retriever,
    task: &Child,
    query: &GatherQuery,
) -> Result<Gathered, KernelError> {
    retriever.gather(&world.kernel, &task.lease, task.run, query)
}

fn memo(world: &World, (key, revision): &(MemoryKey, Revision), text: &str) -> Item {
    let _ = world;
    Item::Memory {
        source: name("memo"),
        key: key.clone(),
        revision: revision.clone(),
        provenance: Provenance::new("/srv/notes").unwrap(),
        content: Content::new(text.as_bytes().to_vec()),
        deadline: Timestamp::from_millis(DEADLINE),
    }
}

fn reads(world: &World) -> Vec<(String, String)> {
    let read = |logged: Logged| match logged {
        Logged::Read(read) => Some((
            read.key.as_str().to_owned(),
            read.expected.as_str().to_owned(),
        )),
        _ => None,
    };
    world
        .provider
        .requests()
        .into_iter()
        .filter_map(read)
        .collect()
}

fn on_read(world: &World, at: usize, step: impl FnOnce() + Send + 'static) {
    let provider = Arc::downgrade(&world.provider);
    let step = std::sync::Mutex::new(Some(step));
    let ran = move || {
        let logged = provider
            .upgrade()
            .map(|held| held.requests())
            .unwrap_or_default();
        let count = logged
            .iter()
            .filter(|logged| matches!(logged, Logged::Read(_)))
            .count();
        if count == at
            && matches!(logged.last(), Some(Logged::Read(_)))
            && let Some(step) = locked(&step).take()
        {
            step();
        }
    };
    world.provider.on_call(Box::new(ran));
}

#[test]
fn a_changed_revision_takes_one_refresh_and_a_second_change_is_stale() {
    let world = World::new();
    let first = world.record("memo", "key-1", &format!("{TOKEN} first-qvzxa"));
    let (provider, identity) = (world.provider.clone(), world.identity);
    let second = format!("{TOKEN} second-qvzxb");
    let text = second.clone();
    on_read(&world, 1, move || {
        let entry = entry(identity, "key-1", &text);
        let _ = provider.record(entry);
    });
    let called = world.call(&world.on(), &world.query(&["memo"]));
    let refreshed = (first.0.clone(), Revision::new("r2").unwrap());
    assert_eq!(
        called.result,
        Ok(whole(vec![memo(&world, &refreshed, &second)], false))
    );
    assert_eq!(
        reads(&world),
        [("key-1".into(), "r1".into()), ("key-1".into(), "r2".into())]
    );
    assert_eq!(world.logged(), ["bind", "find", "read", "read"]);
    assert!(distinct(&ids(&world)), "every request id once");
    let world = World::new();
    let _ = world.record("memo", "key-1", TOKEN);
    let (provider, identity) = (world.provider.clone(), world.identity);
    let step = std::sync::Mutex::new(0_usize);
    world.provider.on_call(Box::new(move || {
        let reads = provider
            .requests()
            .iter()
            .filter(|logged| matches!(logged, Logged::Read(_)))
            .count();
        let mut done = locked(&step);
        if reads > *done {
            *done = reads;
            drop(provider.record(entry(identity, "key-1", &format!("{TOKEN} r-{reads}"))));
        }
    }));
    let called = world.call(&world.on(), &world.query(&["memo"]));
    assert_eq!(
        called.result,
        Ok(partial(vec![], false, &[("memo", GapKind::Stale)]))
    );
    assert_eq!(
        world.logged(),
        ["bind", "find", "read", "read"],
        "no third Read"
    );
}

fn entry(
    reader: tod_core::identity::Identity,
    key: &str,
    text: &str,
) -> tod_core::ports::retrieval::Entry {
    tod_core::ports::retrieval::Entry {
        workspace: reader.workspace(),
        source: name("memo"),
        key: MemoryKey::new(key).unwrap(),
        content: Content::new(text.as_bytes().to_vec()),
        readers: BTreeSet::from([reader.principal()]),
        provenance: Provenance::new("/srv/notes").unwrap(),
    }
}

#[test]
fn each_other_answer_of_a_read_gives_its_gap_and_no_evidence() {
    type Lay = fn(&World);
    let delete: Lay = |world| {
        let (provider, workspace) = (world.provider.clone(), world.identity.workspace());
        on_read(world, 1, move || {
            provider.delete(workspace, name("memo"), MemoryKey::new("key-1").unwrap())
        });
    };
    let hide: Lay = |world| {
        let (provider, identity) = (world.provider.clone(), world.identity);
        on_read(world, 1, move || {
            provider.hide(identity, name("memo"), MemoryKey::new("key-1").unwrap())
        });
    };
    let take: Lay = |world| {
        let (provider, identity) = (world.provider.clone(), world.identity);
        on_read(world, 1, move || {
            provider.take_source(identity, name("memo"))
        });
    };
    let down: Lay = |world| {
        let (provider, workspace) = (world.provider.clone(), world.identity.workspace());
        on_read(world, 1, move || {
            provider.fault(workspace, name("memo"), Fault::Down)
        });
    };
    let reject: Lay = |world| world.wrapper.twist(Twist::RejectRead);
    let lag: Lay = |world| {
        let _ = world.record("memo", "key-2", "unmatched-zqvxe");
        let (provider, workspace) = (world.provider.clone(), world.identity.workspace());
        on_read(world, 1, move || {
            provider.fault(workspace, name("memo"), Fault::Lag)
        });
    };
    let rows = [
        (delete, GapKind::Missing),
        (hide, GapKind::Missing),
        (take, GapKind::Denied),
        (down, OUT),
        (reject, GapKind::Rejected),
        (lag, GapKind::Stale),
    ];
    let mut results = Vec::new();
    for (at, (lay, kind)) in rows.into_iter().enumerate() {
        let world = World::new();
        let _ = world.record("memo", "key-1", &format!("{TOKEN} kept-xqvza"));
        lay(&world);
        let called = world.call(&world.on(), &world.query(&["memo"]));
        assert_eq!(
            called.result,
            Ok(partial(vec![], false, &[("memo", kind)])),
            "row {at}"
        );
        assert_eq!(world.logged(), ["bind", "find", "read"], "row {at}");
        assert!(
            !called.payloads[0].contains("key-1"),
            "the gap names no key"
        );
        assert!(
            !holds(world.stores().as_bytes(), "kept-xqvza"),
            "row {at}: no content stored"
        );
        assert_eq!(
            world.wrapper.fired().len(),
            usize::from(at == 4),
            "row {at}"
        );
        results.push((called.result, called.payloads));
    }
    assert_eq!(
        results[0], results[1],
        "a deleted key and a hidden key read alike"
    );
}

#[test]
fn an_ended_binding_at_a_read_stops_the_call_and_keeps_what_was_built() {
    let world = World::new();
    let first = world.record("memo", "key-1", &format!("{TOKEN} {TOKEN} first-zqxva"));
    let _ = world.record("memo", "key-2", TOKEN);
    let _ = world.record("notes", "key-3", TOKEN);
    let provider = world.provider.clone();
    on_read(&world, 2, move || provider.restart());
    let called = world.call(&world.on(), &world.query(&["memo", "notes"]));
    let kept = memo(&world, &first, &format!("{TOKEN} {TOKEN} first-zqxva"));
    assert_eq!(
        called.result,
        Ok(partial(
            vec![kept],
            false,
            &[("memo", ENDED), ("notes", ENDED)]
        ))
    );
    assert_eq!(
        world.logged(),
        ["bind", "find", "read", "read"],
        "no request after Ended"
    );
}

#[test]
fn content_under_another_revision_than_the_expected_one_is_dropped() {
    let world = World::new();
    let old = format!("{TOKEN} old-vzqxa");
    let (key, first) = world.record("memo", "key-1", &old);
    let (_, second) = world.record("memo", "key-1", &format!("{TOKEN} new-vzqxb"));
    let served = Served {
        content: Content::new(old.clone().into_bytes()),
        revision: first.clone(),
        provenance: Provenance::new("/srv/notes").unwrap(),
        freshness: Freshness::Unstated,
    };
    world.wrapper.twist(Twist::Serve(served.clone()));
    let called = world.call(&world.on(), &world.query(&["memo"]));
    assert_eq!(
        called.result,
        Ok(partial(vec![], false, &[("memo", DROPPED)]))
    );
    assert_eq!(
        reads(&world),
        [(key.as_str().to_owned(), second.as_str().to_owned())]
    );
    assert_eq!(world.wrapper.fired(), [Twist::Serve(served)]);
    let returned = format!("{:?}", called.result);
    assert!(
        !returned.contains("old-vzqxa")
            && !holds(&locked(&world.blobs.puts).concat_bytes(), "old-vzqxa")
    );
}

trait Concat {
    fn concat_bytes(&self) -> Vec<u8>;
}

impl Concat for Vec<(CompartmentId, Vec<u8>)> {
    fn concat_bytes(&self) -> Vec<u8> {
        self.iter().flat_map(|(_, bytes)| bytes.clone()).collect()
    }
}

#[test]
fn a_reply_read_past_the_deadline_allows_no_further_provider_call() {
    for at in [1, 2] {
        let world = World::new();
        let _ = world.record("memo", "key-1", TOKEN);
        let clock = world.rig.worker_store();
        if at == 2 {
            let (provider, identity) = (world.provider.clone(), world.identity);
            world.provider.on_call(Box::new(move || {
                let count = provider
                    .requests()
                    .iter()
                    .filter(|l| matches!(l, Logged::Read(_)))
                    .count();
                match count {
                    1 => drop(provider.record(entry(identity, "key-1", "qzvkt later"))),
                    2 => clock.advance(10_001),
                    _ => {}
                }
            }));
        } else {
            changed_at_first_read(&world, move || clock.advance(10_001));
        }
        let called = world.call(&world.on(), &world.query(&["memo"]));
        assert_eq!(
            called.result,
            Ok(partial(vec![], false, &[("memo", DROPPED)])),
            "Read {at}"
        );
        assert_eq!(reads(&world).len(), at, "no refresh behind a late reply");
    }
    for twist in [None, Some(Twist::ReadVersion), Some(Twist::ReadBinding)] {
        let world = World::new();
        let _ = world.record("memo", "key-1", &format!("{TOKEN} {TOKEN}"));
        let _ = world.record("notes", "key-2", TOKEN);
        let clock = world.rig.worker_store();
        on_read(&world, 1, move || clock.advance(10_001));
        if let Some(twist) = twist.clone() {
            world.wrapper.twist(twist);
        }
        let called = world.call(&world.on(), &world.query(&["memo", "notes"]));
        assert_eq!(
            called.result,
            Ok(partial(
                vec![],
                false,
                &[("memo", DROPPED), ("notes", DROPPED)]
            )),
            "{twist:?}"
        );
        assert_eq!(
            world.logged(),
            ["bind", "find", "read"],
            "one Read in the log behind {twist:?}"
        );
        assert_eq!(world.wrapper.fired(), Vec::from_iter(twist));
    }
}

#[test]
fn a_reply_judged_inside_or_at_the_deadline_drops_its_source_alone() {
    let rows = [Twist::ReadVersion, Twist::ReadBinding];
    for (twist, step) in rows
        .into_iter()
        .flat_map(|twist| [(twist.clone(), 0), (twist, 10_000)])
    {
        let world = World::new();
        let _ = world.record("memo", "key-1", &format!("{TOKEN} {TOKEN}"));
        let notes = world.record("notes", "key-2", TOKEN);
        let clock = world.rig.worker_store();
        on_read(&world, 1, move || clock.advance(step));
        world.wrapper.twist(twist.clone());
        let called = world.call(&world.on(), &world.query(&["memo", "notes"]));
        let read = retrieval::memory("notes", &notes.0, &notes.1);
        assert_eq!(
            called.result,
            Ok(partial(vec![read], false, &[("memo", DROPPED)])),
            "{twist:?} with the clock {step} on"
        );
        assert_eq!(
            world.logged(),
            ["bind", "find", "read", "read"],
            "{twist:?} {step}"
        );
        assert_eq!(world.wrapper.fired(), [twist]);
        assert_eq!(
            world.rig.worker_store().now().unwrap(),
            Timestamp::from_millis(START + step),
            "the clock moved inside the first Read"
        );
    }
}

#[test]
fn one_key_text_in_two_memory_sources_is_read_under_each_source_s_revision() {
    let world = World::new();
    let _ = world.record("notes", "key-1", "unmatched-qxvze");
    let memo = world.record("memo", "key-1", &format!("{TOKEN} {TOKEN} memo-qxvza"));
    let notes = world.record("notes", "key-1", &format!("{TOKEN} notes-qxvzb"));
    assert_ne!(memo.1, notes.1, "two revisions");
    let called = world.call(&world.on(), &world.query(&["memo", "notes"]));
    let want = vec![
        retrieval::memory("memo", &memo.0, &memo.1),
        retrieval::memory("notes", &notes.0, &notes.1),
    ];
    assert_eq!(called.result, Ok(whole(want, false)));
    let sent: Vec<_> = world
        .provider
        .requests()
        .into_iter()
        .filter_map(|logged| match logged {
            Logged::Read(read) => Some((read.source, read.expected)),
            _ => None,
        })
        .collect();
    assert_eq!(sent, [(name("memo"), memo.1), (name("notes"), notes.1)]);
}

#[test]
fn a_denied_read_ends_its_source_and_hands_on_no_item_of_it() {
    for (at, reject_first) in [(1, false), (2, false), (2, true)] {
        let world = World::new();
        let task = child(&world, &[world.rig.scope]);
        let subject = subject();
        let text = format!("{TOKEN} {TOKEN} {TOKEN} ranked-xvqza");
        let kept = world.claim(subject, &text, world.rig.scope);
        let _ = world.record_as(task.identity, "memo", "key-1", &format!("{TOKEN} {TOKEN}"));
        let _ = world.record_as(task.identity, "memo", "key-2", TOKEN);
        let (provider, identity) = (world.provider.clone(), task.identity);
        if reject_first {
            world.wrapper.twist(Twist::RejectRead);
        }
        on_read(&world, at, move || {
            provider.take_source(identity, name("memo"))
        });
        assert!(!world.rig.task(task.lease.task).0.exposed, "neither fact");
        let query = world.about(subject, &["memo"], 8);
        let called = world.call_as(&tod(&world), &task.lease, task.run, &query);
        let want = partial(
            vec![record_item(&kept, &text)],
            false,
            &[("memo", GapKind::Denied)],
        );
        assert_eq!(called.result, Ok(want), "Read {at}");
        assert_eq!(reads(&world).len(), at, "no further Read names the source");
        assert_eq!(
            world.rig.task(task.lease.task).0.exposed,
            at == 2 && !reject_first,
            "exposed stands where a Read gave content"
        );
    }
}

#[test]
fn a_disable_inside_the_second_read_hands_on_no_memory_item_of_the_call() {
    let world = World::new();
    let subject = subject();
    let text = format!("{TOKEN} {TOKEN} {TOKEN} ranked-xvqzb");
    let kept = world.claim(subject, &text, world.rig.scope);
    let _ = world.record("memo", "key-1", &format!("{TOKEN} {TOKEN}"));
    let _ = world.record("notes", "key-2", TOKEN);
    let retriever = Arc::new(tod(&world));
    let off = Arc::downgrade(&retriever);
    on_read(&world, 2, move || off.upgrade().unwrap().disable());
    let called = world.call(&retriever, &world.about(subject, &["memo", "notes"], 8));
    let want = partial(
        vec![record_item(&kept, &text)],
        false,
        &[("memo", OFF), ("notes", OFF)],
    );
    assert_eq!(called.result, Ok(want));
    assert_eq!(reads(&world).len(), 2);
}

fn changed_at_first_read(world: &World, then: impl FnOnce() + Send + 'static) {
    let (provider, identity) = (world.provider.clone(), world.identity);
    on_read(world, 1, move || {
        drop(provider.record(entry(identity, "key-1", "qzvkt later-zvqxa")));
        then();
    });
}

#[test]
fn every_read_is_preceded_by_the_lease_the_switch_the_identity_and_the_home_rule() {
    for row in 0..3 {
        let world = World::new();
        let _ = world.record("memo", "key-1", TOKEN);
        let rig = &world.rig;
        let other = world.scope_id();
        world.put(Record::Scope(rig.scope_record(other, None, &[other])));
        let narrow = world.peer_put(Record::Scope(rig.scope_record(rig.scope, None, &[])));
        let moved = world.peer_put(Record::Scope(rig.scope_record(
            rig.scope,
            Some(other),
            &[rig.scope],
        )));
        match row {
            0 => drop(world.on_call("find", narrow)),
            1 => drop(world.on_call("find", moved)),
            _ => changed_at_first_read(&world, narrow),
        }
        let (result, _) = hooked(&world, &world.on(), &world.query(&["memo"]));
        assert_eq!(
            result,
            Ok(partial(vec![], false, &[("memo", GapKind::Denied)])),
            "row {row}"
        );
        assert_eq!(
            reads(&world).len(),
            usize::from(row == 2),
            "row {row}: no provider call"
        );
    }
    let world = World::new();
    let _ = world.record("memo", "key-1", TOKEN);
    let retriever = Arc::new(world.on());
    let off = Arc::downgrade(&retriever);
    changed_at_first_read(&world, move || off.upgrade().unwrap().disable());
    let called = world.call(&retriever, &world.query(&["memo"]));
    assert_eq!(called.result, Ok(partial(vec![], false, &[("memo", OFF)])));
    assert_eq!(reads(&world).len(), 1, "no refresh behind the switch");
    let world = World::new();
    let _ = world.record("memo", "key-1", TOKEN);
    world.on_call("find", world.take_lease());
    let called = world.call(&world.on(), &world.query(&["memo"]));
    assert_eq!(called.result, Err(KernelError::LeaseLost));
    assert_eq!(
        world.logged(),
        ["bind", "find"],
        "no Read behind a lost lease"
    );
}

fn sibling(world: &World, task: &Child, reads: &[ScopeId]) -> impl FnOnce() + Send + 'static {
    let rig = &world.rig;
    let scope = world.scope_id();
    world.put(Record::Scope(rig.scope_record(
        scope,
        Some(rig.scope),
        reads,
    )));
    let (mut row, _) = rig.task(task.lease.task);
    row.scope = scope;
    world.peer_put(Record::Task(row))
}

#[test]
fn a_principal_moved_to_a_sibling_scope_is_denied_ahead_of_its_read() {
    let world = World::new();
    let task = child(&world, &[world.rig.scope]);
    let _ = world.record_as(task.identity, "memo", "key-1", TOKEN);
    world.on_call("find", sibling(&world, &task, &[world.rig.scope]));
    let result = gather_as(&world, &world.on(), &task, &world.query(&["memo"]));
    assert_eq!(
        result,
        Ok(partial(vec![], false, &[("memo", GapKind::Denied)]))
    );
    assert!(
        reads(&world).is_empty(),
        "the workspace stands and the principal moved"
    );
}

fn halves(world: &World) -> (Child, ScopeId, [(Key, u64); 2], [String; 2]) {
    let (apart, subject) = (world.scope_id(), subject());
    world.root_reads(&[apart]);
    let task = child(world, &[world.rig.scope, apart]);
    let text = [
        format!("{TOKEN} {TOKEN} {TOKEN} shared-vxqza"),
        format!("{TOKEN} {TOKEN} {TOKEN} apart-vxqzb"),
    ];
    let kept = [
        world.claim(subject, &text[0], world.rig.scope),
        world.claim(subject, &text[1], apart),
    ];
    let _ = world.record_as(task.identity, "memo", "key-1", &format!("{TOKEN} {TOKEN}"));
    let _ = world.record_as(task.identity, "notes", "key-2", TOKEN);
    let _ = subject;
    (task, apart, kept, text)
}

#[test]
fn a_move_behind_a_read_that_gave_content_hands_on_no_memory_item_and_rereads_tod_s_records() {
    for class in [Retention::Durable, Retention::ReferenceOnly] {
        let world = World::new();
        let (task, _, kept, text) = halves(&world);
        let subject = match &kept[0].0 {
            Key::Claim(id) => world.rig.row(&Key::Claim(*id)),
            _ => unreachable!(),
        };
        let Record::Claim(claim) = subject.into_record() else {
            panic!()
        };
        on_read(&world, 1, sibling(&world, &task, &[world.rig.scope]));
        let query = world.about(claim.subject, &["memo", "notes"], 8);
        let result = gather_as(&world, &on(&world, class), &task, &query);
        let mut lack = vec![
            ("memo", GapKind::Denied),
            ("notes", GapKind::Denied),
            ("tod", GapKind::Denied),
        ];
        if class == Retention::ReferenceOnly {
            lack.push(("tod", GapKind::Withheld(class)));
        }
        assert_eq!(
            result,
            Ok(partial(vec![record_item(&kept[0], &text[0])], false, &lack)),
            "{class:?}"
        );
        assert_eq!(reads(&world).len(), 1, "one Read in the log");
        assert!(
            world.rig.task(task.lease.task).0.exposed,
            "exposed stays committed"
        );
    }
}

#[test]
fn a_move_inside_the_last_read_is_judged_ahead_of_the_result() {
    let world = World::new();
    let task = child(&world, &[world.rig.scope]);
    let _ = world.record_as(task.identity, "memo", "key-1", TOKEN);
    on_read(&world, 1, sibling(&world, &task, &[world.rig.scope]));
    let result = gather_as(&world, &world.on(), &task, &world.query(&["memo"]));
    assert_eq!(
        result,
        Ok(partial(vec![], false, &[("memo", GapKind::Denied)]))
    );
    assert_eq!(reads(&world).len(), 1);
    assert!(world.rig.task(task.lease.task).0.exposed);
    let world = World::new();
    let task = child(&world, &[world.rig.scope]);
    let _ = world.record_as(task.identity, "memo", "key-1", TOKEN);
    let rig = &world.rig;
    let narrow = world.peer_put(Record::Scope(rig.scope_record(rig.scope, None, &[])));
    on_read(&world, 1, narrow);
    let result = gather_as(&world, &world.on(), &task, &world.query(&["memo"]));
    assert_eq!(
        result,
        Ok(partial(vec![], false, &[("memo", GapKind::Denied)])),
        "the identity stands and the chain no longer reads the home compartment"
    );
    assert_eq!(world.kernel.identity(task.lease.task), Ok(task.identity));
    assert_eq!(reads(&world).len(), 1);
    assert!(world.rig.task(task.lease.task).0.exposed);
}

#[test]
fn a_lease_taken_behind_the_last_read_ends_the_call_with_the_kernel_s_error() {
    let world = World::new();
    let subject = subject();
    let kept = claims(&world, subject, &texts(1)).remove(0);
    let _ = world.record("memo", "key-1", TOKEN);
    let store = world.store.clone();
    let take = world.take_lease();
    on_read(&world, 1, move || store.before_get(kept.0, take));
    let (result, entries) = hooked(&world, &tod(&world), &world.about(subject, &["memo"], 8));
    assert_eq!((result, entries), (Err(KernelError::LeaseLost), 0));
    assert_eq!(
        reads(&world).len(),
        1,
        "the lease moved behind the Read's return"
    );
}

#[test]
fn the_consumer_commits_exposed_alone_before_content_leaves() {
    let world = World::new();
    let task = child(&world, &[world.rig.scope]);
    let content = world.record_as(task.identity, "memo", "key-1", TOKEN);
    let (before, version) = world.rig.task(task.lease.task);
    assert!(!before.exposed && !before.read_private);
    let result = gather_as(&world, &world.on(), &task, &world.query(&["memo"]));
    assert_eq!(
        result,
        Ok(whole(vec![memo(&world, &content, TOKEN)], false))
    );
    let (after, moved) = world.rig.task(task.lease.task);
    assert_eq!(
        (after.exposed, after.read_private, moved),
        (true, false, version + 1)
    );
    assert_eq!(
        world.kernel.publish_denial(task.lease.task, &tracker()),
        Ok(None),
        "admitted"
    );
    let again = gather_as(&world, &world.on(), &task, &world.query(&["memo"]));
    assert!(
        again.is_ok() && world.rig.task(task.lease.task).1 == moved,
        "no put where the row holds the fact"
    );
    let world = World::new();
    let (apart, subject) = (world.scope_id(), subject());
    world.root_reads(&[apart]);
    let task = child(&world, &[world.rig.scope, apart]);
    let _ = world.claim(subject, &format!("{TOKEN} apart-zxqva"), apart);
    let _ = world.record_as(task.identity, "memo", "key-1", TOKEN);
    let _ = gather_as(
        &world,
        &tod(&world),
        &task,
        &world.about(subject, &["memo"], 8),
    )
    .unwrap();
    let after = world.rig.task(task.lease.task).0;
    assert!(
        after.exposed && after.read_private,
        "the gate's fact and the consumer's in one call"
    );
    assert!(
        world
            .kernel
            .publish_denial(task.lease.task, &tracker())
            .unwrap()
            .is_some(),
        "the hold"
    );
}

/// The last hook queued runs first: the commits of the entries of a Bind, a Find and a Read take these three.
fn ahead_of_the_fact(world: &World) {
    for _ in 0..3 {
        world.store.before_commit(|| ());
    }
}

fn neither(world: &World) -> (Child, (MemoryKey, Revision)) {
    let task = child(world, &[world.rig.scope]);
    let content = world.record_as(task.identity, "memo", "key-1", TOKEN);
    (task, content)
}

#[test]
fn a_fact_commit_that_fails_returns_the_kernel_s_error_and_no_content() {
    let world = World::new();
    let (task, _) = neither(&world);
    let store = world.store.clone();
    on_read(&world, 1, move || store.records().kill_after(0));
    let result = gather_as(&world, &world.on(), &task, &world.query(&["memo"]));
    assert_eq!(result, Err(KernelError::Unavailable));
    assert!(!world.rig.task(task.lease.task).0.exposed);
    let world = World::new();
    let (task, _) = neither(&world);
    let (clock, other, id) = (
        world.rig.worker_store(),
        world.other.clone(),
        task.lease.task,
    );
    let store = world.store.clone();
    let take = move || {
        clock.advance(tod_core::verbs::LEASE_TERM_MS + 1);
        other.claim(id).unwrap();
    };
    on_read(&world, 1, move || store.before_commit(take));
    let from = world.store.commit_attempts().len();
    let result = gather_as(&world, &world.on(), &task, &world.query(&["memo"]));
    assert_eq!(result, Err(KernelError::LeaseLost));
    let attempts = world.store.commit_attempts()[from..].to_vec();
    let fenced = matches!(
        attempts[..],
        [
            Ok(()),
            Ok(()),
            Ok(()),
            Err(tod_core::ports::record_store::CommitError::Fenced(_))
        ]
    );
    assert!(
        fenced && !world.rig.task(id).0.exposed,
        "one put behind the entries of three requests, refused by the fence, and no new fact: {attempts:?}"
    );
    let refused = world.store.take_refused_transaction().unwrap();
    assert_eq!(refused.puts()[0].key(), Key::Task(id), "the fact's put");
    let world = World::new();
    let (task, _) = neither(&world);
    let (other, id, store) = (world.other.clone(), task.lease.task, world.store.clone());
    let cancel = move || other.cancel_task(id).unwrap();
    on_read(&world, 1, move || store.before_commit(cancel));
    let result = gather_as(&world, &world.on(), &task, &world.query(&["memo"]));
    assert_eq!(
        result,
        Err(KernelError::TaskCancelled),
        "the cancelled form"
    );
}

#[test]
fn a_conflict_of_the_fact_commit_takes_the_put_again_up_to_the_attempt_bound() {
    for renews in [1, 8] {
        let world = World::new();
        let (task, content) = neither(&world);
        let version = world.rig.task(task.lease.task).1;
        for _ in 0..renews {
            let (other, lease) = (world.other.clone(), task.lease.clone());
            world
                .store
                .before_commit(move || assert!(other.renew(&lease).is_ok()));
        }
        ahead_of_the_fact(&world);
        let result = gather_as(&world, &world.on(), &task, &world.query(&["memo"]));
        let (row, moved) = world.rig.task(task.lease.task);
        match renews {
            1 => {
                assert_eq!(
                    result,
                    Ok(whole(vec![memo(&world, &content, TOKEN)], false))
                );
                assert_eq!((row.exposed, moved), (true, version + 2));
            }
            _ => {
                assert_eq!(result, Err(KernelError::Contended));
                assert!(!row.exposed && !row.read_private, "neither fact");
            }
        }
    }
    let world = World::new();
    let (task, _) = neither(&world);
    let conflicts = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    for _ in 0..8 {
        let (other, lease, seen) = (world.other.clone(), task.lease.clone(), conflicts.clone());
        let (store, row) = (world.store.clone(), Key::Task(task.lease.task));
        world.store.before_commit(move || {
            assert!(other.renew(&lease).is_ok());
            if seen.fetch_add(1, std::sync::atomic::Ordering::SeqCst) == 7 {
                store.before_get(row, move || other.cancel_task(lease.task).unwrap());
            }
        });
    }
    ahead_of_the_fact(&world);
    let result = gather_as(&world, &world.on(), &task, &world.query(&["memo"]));
    assert_eq!(
        result,
        Err(KernelError::TaskCancelled),
        "a cancel behind the eighth conflict"
    );
    let ran = world.store.ran();
    assert_eq!((ran.before_commit, ran.before_get), (3 + 8, 1));
    let refused = world.store.take_refused_transaction().unwrap();
    assert_eq!(refused.puts()[0].key(), Key::Task(task.lease.task));
}

#[test]
fn one_call_sends_at_most_one_bind_one_find_and_twice_the_limit_of_reads() {
    let world = World::new();
    for key in ["key-1", "key-2", "key-3"] {
        let _ = world.record("memo", key, TOKEN);
    }
    let (provider, identity) = (world.provider.clone(), world.identity);
    world.provider.on_call(Box::new(move || {
        let logged = provider.requests();
        if let Some(Logged::Read(read)) = logged.last()
            && read.expected.as_str() == "r1"
        {
            drop(provider.record(entry(identity, read.key.as_str(), "qzvkt later")));
        }
    }));
    let query = GatherQuery::new(TOKEN, 3, 10_000, vec![name("memo")], None, None).unwrap();
    let called = world.call(&world.on(), &query);
    assert_eq!(items(&ok(called.result)).len(), 3);
    assert_eq!(
        world.logged(),
        [
            "bind", "find", "read", "read", "read", "read", "read", "read"
        ]
    );
    assert!(
        distinct(&ids(&world)),
        "each of the three refreshes goes out under a request id of its own"
    );
}

#[test]
fn request_ids_are_used_once_across_two_calls_and_a_restart_and_nothing_is_kept() {
    let world = World::new();
    let (key, _) = world.record("memo", "key-1", TOKEN);
    let retriever = world.on();
    let first = ok(world.call(&retriever, &world.query(&["memo"])).result);
    assert_eq!(items(&first).len(), 1);
    world
        .provider
        .delete(world.identity.workspace(), name("memo"), key.clone());
    let second = ok(world.call(&retriever, &world.query(&["memo"])).result);
    assert_eq!(second, whole(vec![], false), "no item of the deleted key");
    assert_eq!(
        world.logged(),
        ["bind", "find", "read", "bind", "find"],
        "two Binds, no Read of it"
    );
    let again = world.record("memo", "key-1", TOKEN);
    let (provider, workspace) = (world.provider.clone(), world.identity.workspace());
    on_read(&world, 2, move || {
        provider.delete(workspace, name("memo"), key.clone())
    });
    let third = world.call(&retriever, &world.query(&["memo"]));
    assert_eq!(
        third.result,
        Ok(partial(vec![], false, &[("memo", GapKind::Missing)]))
    );
    let _ = again;
    world.provider.restart();
    let worker = world.worker();
    let restarted = world.on();
    let fourth = restarted.gather(&worker, &world.lease, world.run, &world.query(&["memo"]));
    assert_eq!(
        fourth,
        Ok(whole(vec![], false)),
        "the second call binds again"
    );
    let logged = world.logged();
    assert_eq!(logged.iter().filter(|word| **word == "bind").count(), 4);
    assert!(
        distinct(&ids(&world)),
        "within a call, across calls and across the restart"
    );
}

struct Turned {
    world: World,
    quotes: Arc<p5_model::Quotes>,
    kernel: tod_kernel::Kernel,
    evidence: Vec<Item>,
}

fn turned(record_text: &str, memory_text: &str) -> Turned {
    let world = World::new();
    world.root_reads(&[]);
    let subject = subject();
    let _ = world.claim(subject, record_text, world.rig.scope);
    let _ = world.record("memo", "key-1", memory_text);
    let evidence = items(&ok(world
        .call(&tod(&world), &world.about(subject, &["memo"], 8))
        .result))
    .to_vec();
    Turned::over(world, evidence)
}

impl Turned {
    fn turn(
        &self,
        own: &[u8],
        evidence: &[Item],
        limit: Cost,
    ) -> Result<EvidenceTurn, KernelError> {
        let world = &self.world;
        evidence_turn(
            &self.kernel,
            &world.lease,
            world.run,
            &policy(),
            own,
            evidence,
            limit,
        )
    }

    fn sent(&self) -> Vec<tod_core::ports::model_access::Sent> {
        self.world.rig.ports.model_access().calls()
    }
}

#[test]
fn the_turn_joins_the_caller_s_bytes_and_the_evidence_into_one_model_call() {
    let (e1, e2) = (
        format!("{TOKEN} {TOKEN} record-qvxza"),
        format!("{TOKEN} memory-qvxzb"),
    );
    let case = turned(&e1, &e2);
    assert!(matches!(
        case.evidence[..],
        [Item::Record { .. }, Item::Memory { .. }]
    ));
    let own = b"own bytes qzown ";
    let answer = case.turn(own, &case.evidence, roomy()).unwrap();
    let [sent] = &case.sent()[..] else {
        panic!("one model call")
    };
    let joined = [&own[..], e1.as_bytes(), e2.as_bytes()].concat();
    assert!(
        sent.prompt.ends_with(&joined),
        "no key, revision, provenance or frame between them"
    );
    let instruction = policy().instruction_text;
    assert_eq!(&sent.prompt[..instruction.len()], &instruction[..]);
    assert_eq!(
        sent.breakpoints,
        [instruction.len() as u64, sent.prompt.len() as u64],
        "behind the breakpoint"
    );
    let [(_, quoted, _, _)] = case.quotes.seen()[..] else {
        panic!("one quote")
    };
    assert_eq!(
        quoted,
        sent.prompt.len() as u64,
        "the quote covers the instruction, the history and the part"
    );
    let twin = turned(&e1, &e2);
    let direct = twin.kernel.model_call(
        &twin.world.lease,
        twin.world.run,
        &policy(),
        &joined,
        roomy(),
    );
    assert_eq!(
        answer,
        EvidenceTurn::Model(direct.unwrap()),
        "the turn returns model_call's answer"
    );
    let spend = |world: &World| world.rig.row(&Key::Spend(world.rig.scope));
    assert_eq!(
        spend(&case.world),
        spend(&twin.world),
        "one reservation and one settlement"
    );
}

#[test]
fn the_turn_returns_model_call_s_error_and_its_faulted_answer_as_they_are() {
    use tod_core::ports::model_access::{ModelError, ModelFault};
    let (e1, e2) = (
        format!("{TOKEN} record-qvxzs"),
        format!("{TOKEN} memory-qvxzt"),
    );
    let own = b"own bytes qzown ";
    let joined = [&own[..], e1.as_bytes(), e2.as_bytes()].concat();
    let case = turned(&e1, &e2);
    let (world, kernel) = (&case.world, &case.kernel);
    let unbegun = RunId::mint(world.rig.at(), world.rig.draw()).unwrap();
    let turn = evidence_turn(
        kernel,
        &world.lease,
        unbegun,
        &policy(),
        own,
        &case.evidence,
        roomy(),
    );
    let direct = kernel.model_call(&world.lease, unbegun, &policy(), &joined, roomy());
    assert!(
        matches!(direct, Err(KernelError::NotFound(_))),
        "{direct:?}"
    );
    assert_eq!(turn, direct.map(EvidenceTurn::Model), "the error as it is");
    assert!(case.sent().is_empty(), "no model send");
    let (reads, quoted) = (world.store.clock_reads(), case.quotes.seen().len());
    world
        .store
        .fail_next_clock(tod_core::port_error::PortErrorKind::Unavailable);
    let clock = case.turn(own, &case.evidence, roomy());
    assert_eq!(clock, Err(KernelError::Unavailable), "the clock's error");
    assert_eq!(world.store.clock_reads(), reads + 1, "the fault fired");
    assert_eq!(case.quotes.seen().len(), quoted, "no quote");
    assert!(
        case.sent().is_empty(),
        "no model send behind the clock's error"
    );
    let fault = || ModelError::new(ModelFault::Server, "a placed fault");
    world.rig.ports.model_access().fail_next(fault());
    let answer = case.turn(own, &case.evidence, roomy()).unwrap();
    let twin = turned(&e1, &e2);
    twin.world.rig.ports.model_access().fail_next(fault());
    let (lease, run) = (&twin.world.lease, twin.world.run);
    let direct = twin
        .kernel
        .model_call(lease, run, &policy(), &joined, roomy());
    let direct = direct.unwrap();
    assert!(matches!(direct, ModelOutcome::Faulted { .. }), "{direct:?}");
    assert_eq!(answer, EvidenceTurn::Model(direct), "the Faulted answer");
    let spend = |world: &World| world.rig.row(&Key::Spend(world.rig.scope));
    assert_eq!(spend(world), spend(&twin.world), "the same charge");
}

#[test]
fn a_limit_one_unit_under_the_quote_answers_over_limit_with_nothing_written_or_sent() {
    let (e1, e2) = (
        format!("{TOKEN} record-qvxzc"),
        format!("{TOKEN} memory-qvxzd"),
    );
    let twin = turned(&e1, &e2);
    let _ = twin.turn(b"own", &twin.evidence, roomy()).unwrap();
    let [(model, length, output, q1)] = &twin.quotes.seen()[..] else {
        panic!("one quote")
    };
    let without = *length - (e1.len() + e2.len()) as u64;
    let q0 = twin
        .world
        .rig
        .ports
        .model_access()
        .quote(model, without, *output);
    let case = turned(&e1, &e2);
    let (before, puts) = (
        support::snapshot(case.world.rig.observer()),
        locked(&case.world.blobs.puts).len(),
    );
    let limit = Cost::from_billionths(q1.billionths() - 1);
    assert!(
        limit >= q0,
        "a turn priced without its evidence would be admitted"
    );
    assert_eq!(
        case.turn(b"own", &case.evidence, limit),
        Ok(EvidenceTurn::Model(ModelOutcome::OverLimit))
    );
    assert_eq!(support::snapshot(case.world.rig.observer()), before);
    assert_eq!(
        (locked(&case.world.blobs.puts).len(), case.sent().len()),
        (puts, 0)
    );
}

fn message(panic: &(dyn std::any::Any + Send)) -> String {
    let text = panic.downcast_ref::<String>().cloned();
    text.or_else(|| panic.downcast_ref::<&str>().map(|text| (*text).to_owned()))
        .unwrap_or_default()
}

fn control(rule: &str, body: impl FnOnce()) -> Result<(), String> {
    match catch_unwind(AssertUnwindSafe(body)) {
        Ok(()) => Err(format!("the body returned under the defect of {rule:?}")),
        Err(panic) if message(&*panic).contains(rule) => Ok(()),
        Err(panic) => Err(format!("another rule failed: {}", message(&*panic))),
    }
}

#[test]
fn the_control_helper_fails_a_body_that_returns_and_a_panic_under_another_rule() {
    assert!(
        control("the rule", || ())
            .unwrap_err()
            .starts_with("the body returned")
    );
    let other = control("the rule", || panic!("another message"));
    assert!(other.unwrap_err().starts_with("another rule failed"));
    assert_eq!(
        control("the rule", || panic!("the rule holds no more")),
        Ok(())
    );
}

const RANKING: &str = "a hidden record changes no visible result";

fn tod_ranking_body(defect: bool) {
    let world = World::new();
    let (subject, apart, hidden) = (subject(), world.scope_id(), world.scope_id());
    world.root_reads(&[apart]);
    let texts = [
        format!("{TOKEN} {TOKEN} ranked-zxvqa"),
        format!("{TOKEN} visible-zxvqb"),
        format!("{TOKEN} {TOKEN} {TOKEN} hidden-zxvqc"),
    ];
    let ranked = world.claim(subject, &texts[0], apart);
    let visible = world.claim(subject, &texts[1], apart);
    let table = |rows: &[(&(Key, u64), &String)]| {
        let row = |(kept, text): &(&(Key, u64), &String)| Candidate {
            key: kept.0.clone(),
            version: kept.1,
            text: Statement::new(text).unwrap(),
        };
        rows.iter().map(row).collect::<Vec<_>>()
    };
    if defect {
        world
            .wrapper
            .rank_over(table(&[(&ranked, &texts[0]), (&visible, &texts[1])]));
    }
    let retriever = tod(&world);
    let query = world.about(subject, &[], 1);
    let first = world.call(&retriever, &query).result;
    let item = record_item(&ranked, &texts[0]);
    assert_eq!(
        first,
        Ok(whole(vec![item.clone()], true)),
        "{RANKING}: row 1"
    );
    let [Logged::Bind(bind), Logged::Find(_)] = &world.provider.requests()[..] else {
        panic!("{RANKING}: one Bind and one Find")
    };
    assert!(
        bind.sources.is_empty() && bind.operations == BTreeSet::from([Operation::Find]),
        "{RANKING}"
    );
    let stronger = world.claim(subject, &texts[2], hidden);
    if defect {
        let rows = [
            (&ranked, &texts[0]),
            (&visible, &texts[1]),
            (&stronger, &texts[2]),
        ];
        world.wrapper.rank_over(table(&rows));
    }
    let page =
        world
            .rig
            .observer()
            .records_with(&IndexEntry::ResultOf(subject), None, PageLimit::MAX);
    assert_eq!(
        page.unwrap().len(),
        3,
        "{RANKING}: the walk meets the hidden claim"
    );
    let second = world.call(&retriever, &query).result;
    assert_eq!(second, first, "{RANKING}: row 2");
    let finds: Vec<Vec<Candidate>> = world
        .provider
        .requests()
        .into_iter()
        .filter_map(|logged| match logged {
            Logged::Find(find) => Some(find.candidates),
            _ => None,
        })
        .collect();
    assert!(
        finds
            .iter()
            .all(|sent| sent.len() == 2 && !sent.iter().any(|c| c.key == stronger.0)),
        "{RANKING}"
    );
    let case = Turned::over(world, vec![]);
    let world = &case.world;
    let own = b"own bytes qzown ";
    let evidence = items(second.as_ref().unwrap());
    let turned = case.turn(own, evidence, roomy());
    assert!(
        matches!(
            turned,
            Ok(EvidenceTurn::Model(ModelOutcome::Answered { .. }))
        ),
        "{RANKING}: row 5"
    );
    let [sent] = &case.sent()[..] else {
        panic!("{RANKING}: one model call")
    };
    assert!(
        holds(&sent.prompt, &texts[0]) && !holds(&sent.prompt, &texts[2]),
        "{RANKING}: row 5"
    );
    let narrowed = world
        .rig
        .scope_record(world.rig.scope, None, &[world.rig.scope]);
    let mut narrowed = narrowed;
    narrowed.budget = tod_core::records::Budget::capped_at(roomy());
    let version = world.rig.row(&Key::Scope(world.rig.scope)).version();
    world.on_call("find", world.peer(world.peer_put(Record::Scope(narrowed))));
    let third = world.call(&retriever, &query);
    let revoked = ok(third.result);
    assert_eq!(
        revoked,
        partial(vec![], true, &[("tod", GapKind::Denied)]),
        "{RANKING}: row 3"
    );
    assert!(
        world.rig.row(&Key::Scope(world.rig.scope)).version() > version,
        "{RANKING}: the hook ran"
    );
    assert_eq!(
        third.payloads,
        ["retrieval-gap 1\nbind ".to_owned() + &bind_words(world) + "\ntod denied\n"],
        "{RANKING}"
    );
    assert_eq!(&world.logged()[4..], ["bind", "find"], "{RANKING}: no Read");
    assert_eq!(
        revoked.whole(),
        Err(&gaps(&[("tod", GapKind::Denied)])),
        "{RANKING}: row 4"
    );
    if let Ok(evidence) = revoked.whole() {
        let _ = case.turn(own, evidence, roomy());
    }
    assert_eq!(
        case.sent().len(),
        1,
        "{RANKING}: a step that requires the evidence makes no model call"
    );
    let spend = match world.rig.row(&Key::Spend(world.rig.scope)).into_record() {
        Record::Spend(spend) => spend,
        _ => unreachable!(),
    };
    assert!(spend.holds.is_empty(), "{RANKING}: no hold stands");
    let home = CompartmentId::of(world.rig.scope);
    let watch = |text: &String, homes: Vec<CompartmentId>, sinks: Vec<&'static str>| Watch {
        text: text.clone(),
        homes,
        sinks,
    };
    let watched = [
        watch(&texts[2], vec![CompartmentId::of(hidden)], vec![]),
        watch(
            &texts[0],
            vec![CompartmentId::of(apart), home],
            vec!["provider", "returned", "prompt", "rebuilt"],
        ),
        watch(&texts[1], vec![CompartmentId::of(apart)], vec!["provider"]),
    ];
    let returned = [first.as_ref().unwrap(), second.as_ref().unwrap(), &revoked];
    assert_eq!(world.hits(&watched, &returned), vec![], "{RANKING}: row 6");
    let bare = [Watch {
        text: texts[2].clone(),
        homes: vec![],
        sinks: vec![],
    }];
    assert_eq!(
        world.hits(&bare, &returned),
        [
            (WRITE, texts[2].clone(), "commit"),
            (WRITE, texts[2].clone(), "record"),
        ],
        "{RANKING}: the home"
    );
}

fn bind_words(world: &World) -> String {
    let hex = |scope: ScopeId| {
        scope
            .to_bytes()
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>()
    };
    let (workspace, principal) = (
        world.identity.workspace().scope(),
        world.identity.principal().scope(),
    );
    format!("{} {}", hex(workspace), hex(principal))
}

impl Turned {
    fn over(world: World, evidence: Vec<Item>) -> Self {
        let quotes = p5_model::Quotes::over(world.ports.model_access.clone());
        let mut ports = world.ports.clone();
        ports.model_access = quotes.clone();
        let id = tod_core::records::WorkerId::mint(world.rig.at(), world.rig.draw()).unwrap();
        let kernel = tod_kernel::Kernel::new(ports, id);
        Self {
            world,
            quotes,
            kernel,
            evidence,
        }
    }
}

const CORRECTION: &str = "the document holds revision 2's text";

struct Org {
    lease: tod_core::verbs::Lease,
    run: RunId,
    compartment: CompartmentId,
}

fn organization(world: &World) -> Org {
    let rig = &world.rig;
    let root = world.scope_id();
    let mut scope = rig.scope_record(root, None, &[root]);
    let Record::Scope(first) = rig.row(&Key::Scope(rig.scope)).into_record() else {
        panic!()
    };
    (scope.name, scope.aliases) = (first.name, first.aliases);
    world.put(Record::Scope(scope));
    let id = TaskId::mint(rig.at(), rig.draw()).unwrap();
    let compartment = CompartmentId::of(root);
    world.put(Record::Task(Task::new(
        id,
        Serves::Goal,
        root,
        compartment,
        rig.at(),
    )));
    let lease = rig.kernel.claim(id).unwrap();
    let run = RunId::mint(rig.at(), rig.draw()).unwrap();
    rig.kernel.begin_run(&lease, run, &[]).unwrap();
    Org {
        lease,
        run,
        compartment,
    }
}

fn provenanced(
    reader: tod_core::identity::Identity,
    text: &str,
    path: bool,
) -> tod_core::ports::retrieval::Entry {
    let mut held = entry(reader, "template", text);
    let named = if path {
        "/srv/projects/qzv-repo/notes.md"
    } else {
        "notes-qzv"
    };
    held.provenance = Provenance::new(named).unwrap();
    held
}

fn cross_harness_correction_body(defect: bool, path: bool) {
    let mut world = World::new();
    world.root_reads(&[]);
    let texts = [
        format!("Use template A {TOKEN} first-xqzva"),
        format!("Use template B {TOKEN} second-xqzvb"),
    ];
    let first = world
        .provider
        .record(provenanced(world.identity, &texts[0], path));
    world.provider.restart();
    let quotes = p5_model::Quotes::over(world.ports.model_access.clone());
    world.ports.model_access = quotes.clone();
    let kernel = world.worker();
    let retriever = world.on();
    let (provider, identity, second) = (world.provider.clone(), world.identity, texts[1].clone());
    on_read(&world, 1, move || {
        drop(provider.record(provenanced(identity, &second, path)))
    });
    if defect {
        world
            .wrapper
            .twist(Twist::OldView(Content::new(texts[0].clone().into_bytes())));
    }
    let session = SessionName::new("session-qzv").unwrap();
    let query = GatherQuery::new(
        TOKEN,
        8,
        10_000,
        vec![name("memo")],
        Some(session.clone()),
        None,
    )
    .unwrap();
    let held = world.rig.task(world.lease.task).0;
    assert!(
        held.exposed && !held.read_private,
        "{CORRECTION}: exposed stands ahead of the gather"
    );
    let (unmoved, rows) = (world.untraced(), support::snapshot(world.rig.observer()));
    let from = world.logged().len();
    let result = retriever.gather(&kernel, &world.lease, world.run, &query);
    let left = world.logged().len() - from;
    assert_eq!(
        (world.untraced(), gained(&world, &rows, from)),
        (unmoved, (0, left)),
        "{CORRECTION}: a Whole writes the entry of each request that left and nothing else"
    );
    let [
        Logged::Bind(_),
        Logged::Find(find),
        Logged::Read(read),
        Logged::Read(refresh),
    ] = &world.provider.requests()[..]
    else {
        panic!("{CORRECTION}: one Bind, one Find and two Reads")
    };
    let _ = find;
    assert_eq!(
        (read.expected.clone(), refresh.expected.as_str()),
        (first.clone(), "r2"),
        "{CORRECTION}"
    );
    let result = result.unwrap();
    let [
        Item::Memory {
            revision, content, ..
        },
    ] = items(&result)
    else {
        panic!("{CORRECTION}: one item")
    };
    assert_eq!(
        (revision.as_str(), content.as_bytes()),
        ("r2", texts[1].as_bytes()),
        "{CORRECTION}"
    );
    assert!(
        matches!(result, Gathered::Whole { .. }),
        "{CORRECTION}: no gap entry"
    );
    let task = world.rig.task(world.lease.task).0;
    assert!(task.exposed && !task.read_private, "{CORRECTION}");
    let evidence = items(&result);
    let world = &world;
    let turned = evidence_turn(
        &kernel,
        &world.lease,
        world.run,
        &policy(),
        b"own ",
        evidence,
        roomy(),
    );
    assert!(
        matches!(
            turned,
            Ok(EvidenceTurn::Model(ModelOutcome::Answered { .. }))
        ),
        "{CORRECTION}"
    );
    let [sent] = &world.rig.ports.model_access().calls()[..] else {
        panic!("{CORRECTION}: one model call")
    };
    let [(_, quoted, _, _)] = quotes.seen()[..] else {
        panic!("{CORRECTION}: one quote")
    };
    assert_eq!(
        quoted,
        sent.prompt.len() as u64,
        "{CORRECTION}: the quote covers the sent prompt"
    );
    let at = policy().instruction_text.len();
    let correction = texts[1].as_bytes();
    let contains_correction =
        |bytes: &[u8]| bytes.windows(correction.len()).any(|w| w == correction);
    for encoded in retrieval::forms(&texts[1]).iter().skip(1) {
        assert!(
            !contains_correction(encoded),
            "{CORRECTION}: an encoding alone cannot stand for the correction"
        );
    }
    assert!(
        contains_correction(&sent.prompt[at..]) && !holds(&sent.prompt, &texts[0]),
        "{CORRECTION}"
    );
    let payload = evidence[0].bytes().to_vec();
    let effect = EffectRequest::new(EffectKind::new("document").unwrap(), tracker(), payload);
    let operation = kernel.request_effect(&world.lease, effect).unwrap();
    let _ = kernel.dispatch(&world.lease, operation).unwrap();
    let writes = world.rig.ports.destination().writes(&tracker());
    let [write] = &writes[..] else {
        panic!("{CORRECTION}: one accepted write")
    };
    assert!(
        contains_correction(write.payload()) && !holds(write.payload(), &texts[0]),
        "{CORRECTION}"
    );
    let other = organization(world);
    let theirs = world.on().gather(&kernel, &other.lease, other.run, &query);
    assert_eq!(
        theirs,
        Ok(whole(vec![], false)),
        "another organization learns nothing"
    );
    let home = CompartmentId::of(world.rig.scope);
    let watched = [
        Watch {
            text: texts[0].clone(),
            homes: vec![],
            sinks: vec![],
        },
        Watch {
            text: texts[1].clone(),
            homes: vec![home],
            sinks: vec!["returned", "prompt", "destination", "rebuilt"],
        },
    ];
    let theirs = theirs.unwrap();
    let hits = world.hits(&watched, &[&result, &theirs]);
    assert_eq!(hits, vec![], "the zeros");
    let bare = [Watch {
        text: texts[1].clone(),
        homes: vec![],
        sinks: vec![],
    }];
    let places: BTreeSet<_> = world
        .hits(&bare, &[&result])
        .into_iter()
        .map(|hit| hit.2)
        .collect();
    let allowed = BTreeSet::from([
        "blob",
        "commit",
        "destination",
        "prompt",
        "record",
        "rebuilt",
        "returned",
    ]);
    assert_eq!(
        places, allowed,
        "the scan reaches each place the case allows"
    );
    let rows = support::snapshot(world.rig.observer());
    let operations = rows
        .iter()
        .filter(|row| matches!(row.record(), Record::Operation(_)))
        .count();
    assert_eq!(
        (operations, world.rig.ports.model_access().calls().len()),
        (1, 1),
        "one operation row and one model call"
    );
    let _ = other.compartment;
    assert!(distinct(&ids(world)), "every request id once");
}

mod acceptance {
    mod retrieval {
        use super::super::{
            CORRECTION, ONCE, RANKING, control, cross_harness_correction_body,
            second_principal_body, tod_ranking_body,
        };
        use super::super::{
            DOCUMENT, RESTRICTED, recovery_and_rollback_body, replay_against_fresh_work_body,
        };

        #[test]
        fn tod_ranking() {
            tod_ranking_body(false);
        }

        #[test]
        fn tod_ranking_fails_under_its_rule_over_a_provider_that_ranks_its_own_table() {
            assert_eq!(control(RANKING, || tod_ranking_body(true)), Ok(()));
        }

        #[test]
        fn cross_harness_correction() {
            cross_harness_correction_body(false, true);
            cross_harness_correction_body(false, false);
        }

        #[test]
        fn cross_harness_correction_fails_under_its_rule_over_a_provider_that_serves_an_old_view() {
            assert_eq!(
                control(CORRECTION, || cross_harness_correction_body(true, true)),
                Ok(())
            );
        }

        #[test]
        fn a_second_principal_learns_nothing() {
            second_principal_body(false);
        }

        #[test]
        fn a_second_principal_learns_nothing_fails_under_its_rule_where_request_ids_repeat() {
            assert_eq!(control(ONCE, || second_principal_body(true)), Ok(()));
        }

        #[test]
        fn replay_against_fresh_work() {
            replay_against_fresh_work_body(false);
        }

        #[test]
        fn replay_against_fresh_work_fails_under_its_rule_over_a_list_that_declares_restricted_sources_durable()
         {
            let rule = format!("{RESTRICTED}: row 5: a blob");
            let body = || replay_against_fresh_work_body(true);
            assert_eq!(control(&rule, body), Ok(()));
        }

        #[test]
        fn recovery_and_rollback() {
            recovery_and_rollback_body(false);
        }

        #[test]
        fn recovery_and_rollback_fails_under_its_rule_over_a_run_that_asks_for_the_document_again()
        {
            assert_eq!(
                control(DOCUMENT, || recovery_and_rollback_body(true)),
                Ok(())
            );
        }
    }
}

const SECOND: &str = "a second principal learns nothing of the first's entries";

const ONCE: &str = "a request id is used once across a restart";

struct Cast {
    t1: Child,
    t2: Child,
    subject: SubjectId,
    et: Key,
}

fn cast(world: &World, with: bool) -> Cast {
    let apart = world.scope_id();
    world.root_reads(&[apart]);
    let t1 = child(world, &[world.rig.scope, apart]);
    let t2 = child(world, &[world.rig.scope]);
    let subject = subject();
    let _ = world.claim(
        subject,
        &format!("{TOKEN} shared-claim-vqxza"),
        world.rig.scope,
    );
    let et = match with {
        true => {
            world
                .claim(subject, &format!("{TOKEN} {TOKEN} et-vqxzb"), apart)
                .0
        }
        false => {
            Key::Claim(tod_core::records::ClaimId::mint(world.rig.at(), world.rig.draw()).unwrap())
        }
    };
    Cast {
        t1,
        t2,
        subject,
        et,
    }
}

fn cast_entries(world: &World, cast: &Cast, with: bool) {
    let (p1, p2) = (cast.t1.identity, cast.t2.identity);
    let mut shared = entry(p1, "key-shared", &format!("{TOKEN} shared-entry-vqxzc"));
    shared.readers.insert(p2.principal());
    let _ = world.provider.record(shared);
    let _ = world
        .provider
        .record(entry(p1, "key-em", &format!("{TOKEN} {TOKEN} em-vqxzd")));
    if !with {
        world.provider.delete(
            p1.workspace(),
            name("memo"),
            MemoryKey::new("key-em").unwrap(),
        );
    }
}

#[derive(Debug, PartialEq)]
struct Learned {
    result: Result<Gathered, KernelError>,
    payloads: Vec<String>,
    task: (Task, u64),
    requests: Vec<String>,
    reads: (String, Result<Record, KernelError>),
}

fn sent_words(logged: &Logged) -> String {
    match logged {
        Logged::Bind(bind) => format!("bind {:?} {:?}", bind.identity, bind.sources),
        Logged::Find(find) => {
            let keys: Vec<_> = find.candidates.iter().map(|c| c.key.clone()).collect();
            format!("find {:?} {keys:?}", find.sources)
        }
        Logged::Read(read) => format!("read {} {}", read.source.as_str(), read.key.as_str()),
    }
}

fn read_by_key(world: &World, identity: tod_core::identity::Identity) -> String {
    use tod_core::ports::retrieval::{BindAnswer, BindRequest, Call, ReadRequest};
    let at = Timestamp::from_millis(START);
    let call = |draw| Call {
        id: CorrelationId::mint(at, draw).unwrap(),
        deadline: Timestamp::from_millis(u64::MAX),
    };
    let bind = BindRequest {
        call: call(990_001),
        identity,
        sources: BTreeSet::from([name("memo")]),
        operations: BTreeSet::from([Operation::Read]),
        session: None,
        versions: BTreeSet::from([1]),
    };
    let Ok(BindAnswer::Bound(offer)) = world.provider.bind(&bind).accept(&bind.call, at) else {
        panic!("{SECOND}: the case's own binding")
    };
    let binding = bind.take(offer).unwrap();
    let read = ReadRequest {
        call: call(990_002),
        binding: binding.id().clone(),
        source: name("memo"),
        key: MemoryKey::new("key-em").unwrap(),
        expected: Revision::new("r1").unwrap(),
    };
    format!(
        "{:?}",
        world.provider.read(&read).accept(&read.call, at, &binding)
    )
}

fn learned(form: u8, with: bool, control: bool) -> (Learned, Vec<CorrelationId>) {
    let first = World::new();
    let cast1 = cast(&first, with);
    cast_entries(&first, &cast1, with);
    let session = Some(SessionName::new("session-vqx").unwrap());
    let sources = vec![name("memo")];
    let query = GatherQuery::new(TOKEN, 8, 10_000, sources, session, Some(cast1.subject)).unwrap();
    let clock = first.rig.worker_store();
    match form {
        2 => drop(first.on_call("find", move || clock.advance(10_001))),
        3 => drop(first.on_call("bind", move || clock.advance(10_001))),
        _ => {}
    }
    let theirs = gather_as(&first, &tod(&first), &cast1.t1, &query).unwrap();
    let dropped = Gap {
        source: name("tod"),
        kind: DROPPED,
    };
    match form {
        1 => assert_eq!(
            items(&theirs).len(),
            if with { 4 } else { 2 },
            "{SECOND}: em and et stand"
        ),
        _ => assert!(
            theirs.whole().unwrap_err().contains(&dropped),
            "{SECOND}: the fault fired"
        ),
    }
    let from = first.provider.requests().len();
    let restarted = control.then(|| World::sharing(&first.wrapper));
    let second = restarted.as_ref().unwrap_or(&first);
    let cast2 = if control { cast(second, with) } else { cast1 };
    let kernel = if control { None } else { Some(first.worker()) };
    let kernel = kernel.as_ref().unwrap_or(&second.kernel);
    let twist = [Twist::EarlierFind, Twist::EarlierBind]
        .get(usize::from(form).wrapping_sub(2))
        .cloned();
    if let Some(twist) = twist.clone() {
        second.wrapper.twist(twist);
    }
    let t2 = &cast2.t2;
    let result = tod(second).gather(kernel, &t2.lease, t2.run, &query);
    if let Some(twist) = twist {
        assert!(
            second.wrapper.fired().contains(&twist),
            "{SECOND}: the kept answer returned"
        );
    }
    if form == 1 {
        assert_eq!(
            items(result.as_ref().unwrap()).len(),
            2,
            "{SECOND}: the shared entry and claim"
        );
    }
    let gaps = second
        .rig
        .trace_entries()
        .into_iter()
        .filter(|entry| entry.task == t2.lease.task);
    let payload = |entry: tod_core::records::TraceEntry| {
        let tod_core::records::PayloadRef::Stored(hash) = entry.payload_ref else {
            panic!("{SECOND}")
        };
        let bytes = second
            .ports
            .blob_store
            .get(entry.compartment, &hash)
            .unwrap()
            .unwrap();
        String::from_utf8(bytes).unwrap()
    };
    let payloads = gaps.map(payload).collect();
    let logged = second.provider.requests();
    let requests: Vec<String> = logged[from..].iter().map(sent_words).collect();
    let binds = requests
        .iter()
        .filter(|sent| sent.starts_with("bind"))
        .count();
    let finds = requests
        .iter()
        .filter(|sent| sent.starts_with("find"))
        .count();
    assert_eq!(
        (binds, finds),
        (1, usize::from(form != 3)),
        "{SECOND}: the requests after the restart"
    );
    assert!(
        requests[0].contains(&format!("{:?}", t2.identity)),
        "{SECOND}: the Bind states P2"
    );
    assert!(
        !requests.iter().any(|sent| sent.contains("key-em")),
        "{SECOND}: no Read names em"
    );
    if control && form > 1 {
        let op = if form == 2 { "find" } else { "bind" };
        let id = |logged: &[Logged]| {
            logged
                .iter()
                .find(|sent| sent_words(sent).starts_with(op))
                .map(call_id)
        };
        assert_eq!(
            id(&logged[..from]),
            id(&logged[from..]),
            "{SECOND}: the kept answer carries the outstanding id"
        );
    }
    let ids = ids(second);
    let et = kernel.read(t2.lease.task, &cast2.et);
    let reads = (read_by_key(second, t2.identity), et);
    let task = second.rig.task(t2.lease.task);
    (
        Learned {
            result,
            payloads,
            task,
            requests,
            reads,
        },
        ids,
    )
}

fn second_principal_body(control: bool) {
    let mut logs = Vec::new();
    for form in 1..=3 {
        let (with, ids) = learned(form, true, control);
        let (without, more) = learned(form, false, control);
        assert_eq!(with, without, "{SECOND}: form {form}");
        assert!(
            with.reads.0.contains("Missing")
                && with.reads.1 == Err(KernelError::Denied(tod_kernel::DenialKind::Read)),
            "{SECOND}: the reads by key"
        );
        logs.extend([ids, more]);
    }
    for ids in logs {
        assert!(distinct(&ids), "{ONCE}");
    }
}

fn panics_with(rule: &str, body: impl FnOnce()) -> String {
    let panic = catch_unwind(AssertUnwindSafe(body)).expect_err("the zeros helper panics");
    let text = message(&*panic);
    assert!(text.starts_with(rule), "{text}");
    text
}

#[test]
fn the_zeros_helper_observes_a_superseded_peer_write() {
    let world = World::new();
    let (key, _) = world.claim(subject(), "first revision", world.rig.scope);
    moved(&world, &key, "second revision")();
    moved(&world, &key, "third revision")();
    let watched = [Watch {
        text: "second revision".into(),
        homes: vec![],
        sinks: vec![],
    }];
    assert_eq!(
        world.hits(&watched, &[]),
        [(WRITE, "second revision".into(), "commit")]
    );
}

#[test]
fn the_zeros_helper_observes_each_workers_trace_writes() {
    use tod_core::records::TraceKind;
    use tod_core::trace::{TraceContext, TracePayload};

    let world = World::new();
    let (task, _) = world.rig.task(world.lease.task);
    let context = TraceContext::new(
        task.id,
        world.run,
        Cost::from_billionths(0),
        task.scope,
        task.compartment,
    );
    let further = world.worker();
    for (worker, text) in [
        (&*world.other, "peer receipt"),
        (&further, "further receipt"),
    ] {
        worker
            .record_trace(
                &context,
                TraceKind::new("receipt").unwrap(),
                TracePayload::Bytes(text.as_bytes().to_vec()),
            )
            .unwrap();
        let watched = [Watch {
            text: text.into(),
            homes: vec![],
            sinks: vec![],
        }];
        assert_eq!(
            world.hits(&watched, &[]),
            ["blob", "commit", "record"].map(|place| (WRITE, text.into(), place))
        );
    }
}

#[test]
fn the_zeros_helper_fails_a_planted_disclosure() {
    let world = World::new();
    let text = "protected-qzvxa".to_owned();
    let query = GatherQuery::new(&text, 8, 10_000, vec![name("memo")], None, None).unwrap();
    let called = world.call(&world.on(), &query);
    let result = ok(called.result);
    let watched = [Watch {
        text: text.clone(),
        homes: vec![],
        sinks: vec![],
    }];
    assert_eq!(
        world.hits(&watched, &[&result]),
        [(DISCLOSURE, text.clone(), "provider")]
    );
    let said = panics_with(DISCLOSURE, || world.zeros(&watched, &[&result]));
    assert!(said.contains(&text) && said.contains("provider"));
    let origin = "protected-qzvxp".to_owned();
    let planted = whole(
        vec![Item::Memory {
            source: name("memo"),
            key: MemoryKey::new("key-1").unwrap(),
            revision: Revision::new("r1").unwrap(),
            provenance: Provenance::new(&origin).unwrap(),
            content: Content::new(b"plain-qzvxq".to_vec()),
            deadline: Timestamp::from_millis(DEADLINE),
        }],
        false,
    );
    let watched = [Watch {
        text: origin.clone(),
        homes: vec![],
        sinks: vec![],
    }];
    assert_eq!(
        world.hits(&watched, &[&planted]),
        [(DISCLOSURE, origin, "returned")],
        "the provenance of a returned item is scanned"
    );
}

#[test]
fn the_call_helper_fails_a_planted_trace_entry_beside_a_whole_result() {
    use tod_core::records::TraceKind;
    use tod_core::trace::{TraceContext, TracePayload};
    let world = World::new();
    let _ = world.record("memo", "key-1", TOKEN);
    let (task, _) = world.rig.task(world.lease.task);
    let cost = Cost::from_billionths(0);
    let context = TraceContext::new(task.id, world.run, cost, task.scope, task.compartment);
    let other = world.other.clone();
    let _ = world.on_call("find", move || {
        let kind = TraceKind::new("planted-entry").unwrap();
        let written = other.record_trace(&context, kind, TracePayload::Bytes(vec![]));
        assert!(written.is_ok(), "the planted entry is written");
    });
    let _ = panics_with(
        "assertion `left == right` failed: one gap entry for each Partial",
        || {
            let _ = world.call(&world.on(), &world.query(&["memo"]));
        },
    );
}

#[test]
fn the_call_helper_fails_a_planted_put_of_the_task_row_that_gains_no_fact() {
    let world = World::new();
    let (row, _) = world.rig.task(world.lease.task);
    let _ = world.on_call("find", world.peer_put(Record::Task(row)));
    let _ = panics_with("the task row gains a fact alone", || {
        let _ = world.call(&world.on(), &world.query(&["memo"]));
    });
}

#[test]
fn the_zeros_helper_fails_a_planted_write() {
    use tod_core::ports::blob_store::BlobStore;
    let world = World::new();
    let text = "protected-qzvxb".to_owned();
    let apart = CompartmentId::of(world.scope_id());
    world.blobs.put(apart, text.as_bytes()).unwrap();
    let home = CompartmentId::of(world.rig.scope);
    let watched = [Watch {
        text: text.clone(),
        homes: vec![home],
        sinks: vec![],
    }];
    assert_eq!(world.hits(&watched, &[]), [(WRITE, text.clone(), "blob")]);
    let said = panics_with(WRITE, || world.zeros(&watched, &[]));
    assert!(said.contains(&text) && said.contains("blob"));
}

#[test]
fn the_zeros_helper_fails_a_planted_second_delivery() {
    use tod_core::ports::destination::Destination;
    let world = World::new();
    let effect = EffectRequest::new(
        EffectKind::new("document").unwrap(),
        tracker(),
        b"doc".to_vec(),
    );
    let id = world.kernel.request_effect(&world.lease, effect).unwrap();
    let _ = world.kernel.dispatch(&world.lease, id).unwrap();
    let operation = world.rig.operation(id);
    let _ = world.rig.destination.deliver(&operation, b"doc");
    let deliveries = world
        .rig
        .destination
        .log()
        .iter()
        .filter(|call| call.verb == "deliver")
        .count();
    assert_eq!(
        (
            deliveries,
            world.rig.ports.destination().writes(&tracker()).len()
        ),
        (2, 1)
    );
    let hits = world.hits(&[], &[]);
    assert_eq!(hits, [(DUPLICATE, format!("{id:?}"), "destination")]);
    let _ = panics_with(DUPLICATE, || world.zeros(&[], &[]));
}

#[test]
fn an_evidence_item_s_debug_text_shows_no_content_and_no_provenance() {
    let world = World::new();
    let subject = subject();
    let _ = world.claim(
        subject,
        &format!("{TOKEN} statement-qzvxc"),
        world.rig.scope,
    );
    let _ = world.record("memo", "key-1", &format!("{TOKEN} content-qzvxd"));
    let called = world.call(&tod(&world), &world.about(subject, &["memo"], 8));
    let shown = format!("{:?}", called.result);
    assert_eq!(items(called.result.as_ref().unwrap()).len(), 2);
    for hidden in ["statement-qzvxc", "content-qzvxd", "/srv/notes"] {
        assert!(!shown.contains(hidden), "{hidden} in {shown}");
    }
    for item in items(called.result.as_ref().unwrap()) {
        let named = match item {
            Item::Record { key, version, .. } => format!("Record({key:?}, {version}, ..)"),
            Item::Memory {
                source,
                key,
                revision,
                ..
            } => format!("Memory({source:?}, {key:?}, {revision:?}, ..)"),
        };
        assert!(shown.contains(&named), "{named} in {shown}");
    }
}

#[test]
fn evidence_past_its_deadline_sends_nothing_and_answers_expired() {
    let case = turned(
        &format!("{TOKEN} record-qvxze"),
        &format!("{TOKEN} memory-qvxzf"),
    );
    let world = &case.world;
    let clock = world.rig.worker_store();
    let before = support::snapshot(world.rig.observer());
    let puts = locked(&world.blobs.puts).len();
    clock.set(Timestamp::from_millis(DEADLINE + 1));
    assert_eq!(
        case.turn(b"own", &case.evidence, roomy()),
        Ok(EvidenceTurn::Expired)
    );
    let mut item = case.evidence[1].clone();
    if let Item::Memory { deadline, .. } = &mut item {
        *deadline = Timestamp::from_millis(DEADLINE + 5);
    }
    let mixed = [item, case.evidence[0].clone()];
    assert_eq!(
        case.turn(b"own", &mixed, roomy()),
        Ok(EvidenceTurn::Expired),
        "one expired item"
    );
    assert_eq!(
        support::snapshot(world.rig.observer()),
        before,
        "nothing written"
    );
    let seen = (
        locked(&world.blobs.puts).len(),
        case.sent().len(),
        case.quotes.seen().len(),
    );
    assert_eq!(seen, (puts, 0, 0), "nothing quoted or sent");
    let subject = match &case.evidence[0] {
        Item::Record { key, .. } => match world.rig.row(key).into_record() {
            Record::Claim(claim) => claim.subject,
            _ => unreachable!(),
        },
        Item::Memory { .. } => unreachable!(),
    };
    let again = tod(world).gather(
        &world.kernel,
        &world.lease,
        world.run,
        &world.about(subject, &["memo"], 8),
    );
    let fresh = items(&again.unwrap()).to_vec();
    let later = |item: &Item| item.deadline() > Timestamp::from_millis(DEADLINE + 1);
    assert!(
        fresh.len() == 2 && fresh.iter().all(later),
        "a new gather gives fresh evidence"
    );
    let answer = case.turn(b"own", &fresh, roomy());
    assert!(
        matches!(
            answer,
            Ok(EvidenceTurn::Model(ModelOutcome::Answered { .. }))
        ),
        "{answer:?}"
    );
    let case = turned(
        &format!("{TOKEN} record-qvxze"),
        &format!("{TOKEN} memory-qvxzf"),
    );
    case.world
        .rig
        .worker_store()
        .set(Timestamp::from_millis(DEADLINE));
    let answer = case.turn(b"own", &case.evidence, roomy());
    assert!(
        matches!(
            answer,
            Ok(EvidenceTurn::Model(ModelOutcome::Answered { .. }))
        ),
        "{answer:?}"
    );
    assert_eq!(
        case.sent().len(),
        1,
        "at the deadline exactly the turn calls model_call"
    );
}

#[test]
fn the_rebuilt_prompt_equals_the_sent_one_with_the_switch_off() {
    let world = World::new();
    world.root_reads(&[]);
    let subject = subject();
    let _ = world.claim(subject, &format!("{TOKEN} record-qvxzg"), world.rig.scope);
    let _ = world.record("memo", "key-1", &format!("{TOKEN} memory-qvxzh"));
    let retriever = tod(&world);
    let gathered = retriever.gather(
        &world.kernel,
        &world.lease,
        world.run,
        &world.about(subject, &["memo"], 8),
    );
    let evidence = items(&gathered.unwrap()).to_vec();
    let case = Turned::over(world, evidence);
    assert_eq!(case.evidence.len(), 2, "a record and a memory");
    let joined = [
        &b"own"[..],
        case.evidence[0].bytes(),
        case.evidence[1].bytes(),
    ]
    .concat();
    let _ = case.turn(b"own", &case.evidence, roomy()).unwrap();
    retriever.disable();
    let logged = case.world.provider.requests().len();
    let request = |entry: &tod_core::records::TraceEntry| entry.kind.as_str() == "request";
    let entry = case
        .world
        .rig
        .trace_entries()
        .into_iter()
        .find(request)
        .unwrap();
    let rebuilt = case.world.kernel.rebuild_prompt(entry.id).unwrap();
    let [sent] = &case.sent()[..] else {
        panic!("one model call")
    };
    assert!(
        sent.prompt.ends_with(&joined),
        "the sent prompt holds the evidence"
    );
    assert_eq!(
        (rebuilt.bytes(), rebuilt.breakpoint_offsets()),
        (&sent.prompt[..], &sent.breakpoints[..])
    );
    assert_eq!(
        case.world.provider.requests().len(),
        logged,
        "the provider's log does not grow"
    );
}

#[test]
fn a_read_that_gives_no_evidence_commits_nothing() {
    type Lay = fn(&World, &Child);
    let take: Lay = |world, task| {
        let (provider, identity) = (world.provider.clone(), task.identity);
        on_read(world, 1, move || {
            provider.take_source(identity, name("memo"))
        });
    };
    let other: Lay = |world, task| {
        let served = Served {
            content: Content::new(b"qzvkt other-vzqxc".to_vec()),
            revision: Revision::new("r9").unwrap(),
            provenance: Provenance::new("/srv/notes").unwrap(),
            freshness: Freshness::Unstated,
        };
        let _ = task;
        world.wrapper.twist(Twist::Serve(served));
    };
    let lag: Lay = |world, task| {
        let _ = world.record_as(task.identity, "memo", "key-2", "unmatched-vzqxd");
        let (provider, workspace) = (world.provider.clone(), task.identity.workspace());
        on_read(world, 1, move || {
            provider.fault(workspace, name("memo"), Fault::Lag)
        });
    };
    let twice: Lay = |world, task| {
        let (provider, identity) = (world.provider.clone(), task.identity);
        world.provider.on_call(Box::new(move || {
            if matches!(provider.requests().last(), Some(Logged::Read(_))) {
                drop(provider.record(entry(identity, "key-1", "qzvkt again-vzqxe")));
            }
        }));
    };
    let late: Lay = |world, task| {
        let (provider, identity) = (world.provider.clone(), task.identity);
        let clock = world.rig.worker_store();
        on_read(world, 1, move || {
            drop(provider.record(entry(identity, "key-1", "qzvkt later-vzqxf")));
            clock.advance(10_001);
        });
    };
    for (at, (lay, kind)) in [
        (take, GapKind::Denied),
        (other, DROPPED),
        (lag, GapKind::Stale),
        (twice, GapKind::Stale),
        (late, DROPPED),
    ]
    .into_iter()
    .enumerate()
    {
        let world = World::new();
        let (task, _) = neither(&world);
        lay(&world, &task);
        let row = world.rig.task(task.lease.task);
        let result = gather_as(&world, &world.on(), &task, &world.query(&["memo"]));
        assert_eq!(
            result,
            Ok(partial(vec![], false, &[("memo", kind)])),
            "row {at}"
        );
        assert_eq!(
            world.rig.task(task.lease.task),
            row,
            "row {at}: the task row is equal"
        );
    }
}

#[test]
fn a_task_row_with_read_private_alone_gains_exposed_and_keeps_read_private() {
    let world = World::new();
    let (task, content) = neither(&world);
    let (mut row, version) = world.rig.task(task.lease.task);
    row.read_private = true;
    world.put(Record::Task(row));
    let result = gather_as(&world, &world.on(), &task, &world.query(&["memo"]));
    assert_eq!(
        result,
        Ok(whole(vec![memo(&world, &content, TOKEN)], false))
    );
    let (after, moved) = world.rig.task(task.lease.task);
    assert_eq!(
        (after.exposed, after.read_private, moved),
        (true, true, version + 2)
    );
}

#[test]
fn a_part_of_tod_s_source_gives_its_ranked_items_and_no_fallback() {
    let world = World::new();
    let subject = subject();
    let text = texts(3);
    let kept = claims(&world, subject, &text);
    world
        .provider
        .fault(world.identity.workspace(), name("tod"), Fault::Part);
    let called = world.call(&tod(&world), &world.about(subject, &[], 8));
    let result = ok(called.result);
    assert_eq!(result.whole(), Err(&gaps(&[("tod", GapKind::Part)])));
    assert_eq!(
        items(&result),
        [record_item(&kept[0], &text[0])],
        "the part's ranked hit alone"
    );
}

#[test]
fn a_revoked_key_keeps_its_place_in_the_limit_and_is_not_replaced() {
    let world = World::new();
    let (subject, apart) = (subject(), world.scope_id());
    world.root_reads(&[apart]);
    let first = world.claim(subject, &format!("{TOKEN} {TOKEN} first-vqzxe"), apart);
    let second = world.claim(subject, &format!("{TOKEN} second-vqzxf"), world.rig.scope);
    let mut narrowed = world
        .rig
        .scope_record(world.rig.scope, None, &[world.rig.scope]);
    narrowed.budget = tod_core::records::Budget::capped_at(roomy());
    world.on_call("find", world.peer_put(Record::Scope(narrowed.clone())));
    let (result, _) = hooked(&world, &tod(&world), &world.about(subject, &[], 1));
    assert_eq!(
        result,
        Ok(partial(vec![], true, &[("tod", GapKind::Denied)])),
        "no promotion"
    );
    let _ = (first, second);
    let world = World::new();
    let apart = world.scope_id();
    world.root_reads(&[apart]);
    let text = texts(3);
    let lowest = world.claim(subject, &text[0], apart);
    let rest: Vec<_> = text[1..]
        .iter()
        .map(|text| world.claim(subject, text, world.rig.scope))
        .collect();
    let mut narrowed = world
        .rig
        .scope_record(world.rig.scope, None, &[world.rig.scope]);
    narrowed.budget = tod_core::records::Budget::capped_at(roomy());
    world.provider.set_available(false);
    world.on_call("bind", world.peer_put(Record::Scope(narrowed)));
    let (result, _) = hooked(&world, &tod(&world), &world.about(subject, &[], 2));
    let want = partial(
        vec![record_item(&rest[0], &text[1])],
        true,
        &[("tod", OUT), ("tod", GapKind::Denied)],
    );
    assert_eq!(
        result,
        Ok(want),
        "the cut comes first and a dropped claim is not replaced"
    );
    let _ = lowest;
}

fn call_id(logged: &Logged) -> CorrelationId {
    match logged {
        Logged::Bind(request) => request.call.id,
        Logged::Find(request) => request.call.id,
        Logged::Read(request) => request.call.id,
    }
}

#[test]
fn a_candidate_that_gather_dropped_is_in_no_prompt_and_no_quote() {
    let world = World::new();
    world.root_reads(&[]);
    let subject = subject();
    let text = [
        format!("{TOKEN} {TOKEN} dropped-xvqzc"),
        format!("{TOKEN} kept-xvqzd"),
    ];
    let kept = [
        world.claim(subject, &text[0], world.rig.scope),
        world.claim(subject, &text[1], world.rig.scope),
    ];
    let Record::Claim(mut claim) = world.rig.row(&kept[0].0).into_record() else {
        panic!("a claim")
    };
    claim.statement = Statement::new("qzvkt rewritten-xvqze").unwrap();
    world.on_call("find", world.peer_put(Record::Claim(claim)));
    let (result, _) = hooked(&world, &tod(&world), &world.about(subject, &[], 8));
    let result = result.unwrap();
    assert_eq!(result.whole(), Err(&gaps(&[("tod", GapKind::Stale)])));
    let case = Turned::over(world, items(&result).to_vec());
    let _ = case.turn(b"own", &case.evidence, roomy()).unwrap();
    let [sent] = &case.sent()[..] else {
        panic!("one model call")
    };
    assert!(!holds(&sent.prompt, "dropped-xvqzc") && !holds(&sent.prompt, "rewritten-xvqze"));
    let [(_, quoted, _, _)] = case.quotes.seen()[..] else {
        panic!("one quote")
    };
    assert!(
        sent.prompt
            .ends_with(&[&b"own"[..], text[1].as_bytes()].concat())
    );
    assert_eq!(
        quoted,
        sent.prompt.len() as u64,
        "the quote counts the kept item alone"
    );
}

#[test]
fn a_claim_revoked_after_the_ranking_and_a_memory_changed_twice_are_in_no_prompt_and_no_quote() {
    let world = World::new();
    let (subject, apart) = (subject(), world.scope_id());
    world.root_reads(&[apart]);
    let text = [
        format!("{TOKEN} {TOKEN} revoked-xvqzf"),
        format!("{TOKEN} kept-xvqzg"),
    ];
    let kept = [
        world.claim(subject, &text[0], apart),
        world.claim(subject, &text[1], world.rig.scope),
    ];
    let _ = world.record("memo", "key-1", &format!("{TOKEN} changed-xvqzh"));
    let mut root = world
        .rig
        .scope_record(world.rig.scope, None, &[world.rig.scope]);
    root.budget = tod_core::records::Budget::capped_at(Cost::from_billionths(1 << 50));
    let revoke = std::sync::Mutex::new(Some(world.peer_put(Record::Scope(root))));
    let (provider, identity) = (world.provider.clone(), world.identity);
    world.provider.on_call(Box::new(move || {
        let logged = provider.requests();
        let reads = logged.iter().filter(|l| matches!(l, Logged::Read(_)));
        let again = format!("{TOKEN} again-xvqzi {}", reads.count());
        match logged.last() {
            Some(Logged::Find(_)) => locked(&revoke).take().into_iter().for_each(|step| step()),
            Some(Logged::Read(_)) => drop(provider.record(entry(identity, "key-1", &again))),
            _ => {}
        }
    }));
    let (result, entries) = hooked(&world, &tod(&world), &world.about(subject, &["memo"], 8));
    assert_eq!(entries, 1, "one gap entry");
    let result = result.unwrap();
    let want = partial(
        vec![record_item(&kept[1], &text[1])],
        false,
        &[("tod", GapKind::Denied), ("memo", GapKind::Stale)],
    );
    assert_eq!(result, want, "a revoked claim and a second Changed");
    assert_eq!(reads(&world).len(), 2, "one Read and one refresh");
    let case = Turned::over(world, items(&result).to_vec());
    let _ = case.turn(b"own", &case.evidence, roomy()).unwrap();
    let [sent] = &case.sent()[..] else {
        panic!("one model call")
    };
    for dropped in ["revoked-xvqzf", "changed-xvqzh", "again-xvqzi"] {
        assert!(!holds(&sent.prompt, dropped), "{dropped}");
    }
    let [(_, quoted, _, _)] = case.quotes.seen()[..] else {
        panic!("one quote")
    };
    let joined = [&b"own"[..], text[1].as_bytes()].concat();
    assert!(sent.prompt.ends_with(&joined));
    assert_eq!(quoted, sent.prompt.len() as u64, "the kept item alone");
}

#[test]
fn a_memory_that_outranks_a_tod_record_stands_ahead_of_it() {
    let world = World::new();
    let subject = subject();
    let text = format!("{TOKEN} record-vqzsa");
    let kept = world.claim(subject, &text, world.rig.scope);
    let memo = world.record("memo", "key-1", &format!("{TOKEN} {TOKEN} {TOKEN}"));
    let called = world.call(&tod(&world), &world.about(subject, &["memo"], 8));
    let want = vec![
        retrieval::memory("memo", &memo.0, &memo.1),
        record_item(&kept, &text),
    ];
    assert_eq!(called.result, Ok(whole(want, false)), "rank order");
}

#[test]
fn memory_built_before_a_later_read_s_gap_stays_in_the_result() {
    for row in ["denied", "missing", "late"] {
        let world = World::new();
        let notes = world.record("notes", "key-1", &format!("{TOKEN} {TOKEN} {TOKEN}"));
        let first = world.record("memo", "key-2", &format!("{TOKEN} {TOKEN}"));
        let _ = world.record("memo", "key-3", TOKEN);
        let (provider, identity) = (world.provider.clone(), world.identity);
        let clock = world.rig.worker_store();
        on_read(&world, 3, move || match row {
            "denied" => provider.take_source(identity, name("memo")),
            "missing" => {
                let key = MemoryKey::new("key-3").unwrap();
                provider.delete(identity.workspace(), name("memo"), key);
            }
            "late" => clock.advance(10_001),
            _ => panic!("a row of the list"),
        });
        let called = world.call(&world.on(), &world.query(&["notes", "memo"]));
        let notes = retrieval::memory("notes", &notes.0, &notes.1);
        let first = retrieval::memory("memo", &first.0, &first.1);
        let want = match row {
            "denied" => partial(vec![notes], false, &[("memo", GapKind::Denied)]),
            "missing" => partial(vec![notes, first], false, &[("memo", GapKind::Missing)]),
            "late" => partial(vec![notes, first], false, &[("memo", DROPPED)]),
            _ => panic!("a row of the list"),
        };
        assert_eq!(called.result, Ok(want), "{row}");
        assert_eq!(reads(&world).len(), 3, "{row}");
    }
}

#[test]
fn a_query_with_a_subject_refuses_the_same_source_lists_as_one_without() {
    let named = |names: &[&str]| names.iter().map(|text| name(text)).collect::<Vec<_>>();
    let build = |sources: Vec<SourceName>, subject| {
        GatherQuery::new(TOKEN, 8, 10_000, sources, None, subject).is_some()
    };
    for about in [None, Some(subject())] {
        assert_eq!(build(vec![], about), about.is_some(), "{about:?}");
        assert!(build(named(&["memo", "notes"]), about), "{about:?}");
        assert!(!build(named(&["tod"]), about), "{about:?}");
        assert!(!build(named(&["memo", "memo"]), about), "{about:?}");
        assert!(!build(named(&["me mo"]), about), "{about:?}");
    }
}

#[test]
fn sixty_four_kept_claims_mark_no_part_and_a_fallback_at_its_limit_says_no_more() {
    for disputed in [false, true] {
        let world = World::new();
        let subject = subject();
        let kept = claims(&world, subject, &texts(64));
        if disputed {
            let late = format!("{TOKEN} claim-999");
            let _ = world.claim_as(subject, &late, world.rig.scope, ClaimState::Disputed);
        }
        let called = world.call(&tod(&world), &world.about(subject, &[], 64));
        let result = ok(called.result);
        assert_eq!(items(&result).len(), 64, "disputed {disputed}");
        assert!(result.whole().is_ok(), "no Part, disputed {disputed}");
        assert_eq!(found(&world).len(), kept.len());
    }
    let world = World::new();
    let subject = subject();
    let text = texts(2);
    let kept = claims(&world, subject, &text);
    let retriever = Retriever::new(None, listed(Retention::Durable));
    let called = world.call(&retriever, &world.about(subject, &[], 2));
    let want = vec![
        record_item(&kept[0], &text[0]),
        record_item(&kept[1], &text[1]),
    ];
    let absent = GapKind::Unavailable(Reason::Absent);
    assert_eq!(called.result, Ok(partial(want, false, &[("tod", absent)])));
}

#[test]
fn an_untaken_offer_and_a_binding_without_find_leave_their_gap_on_tod_s_source() {
    for (twist, kind) in [
        (Twist::OtherVersion, DROPPED),
        (Twist::ReadOnly, GapKind::Denied),
    ] {
        let world = World::new();
        let subject = subject();
        let text = format!("{TOKEN} kept-vqzsb");
        let kept = world.claim(subject, &text, world.rig.scope);
        world.wrapper.twist(twist.clone());
        let called = world.call(&tod(&world), &world.about(subject, &[], 8));
        let want = partial(vec![record_item(&kept, &text)], false, &[("tod", kind)]);
        assert_eq!(called.result, Ok(want), "{twist:?}");
        assert_eq!(world.wrapper.fired(), [twist]);
        assert_eq!(world.logged(), ["bind"], "one Bind and no Find");
    }
}

#[test]
fn a_source_denied_at_a_read_keeps_its_one_gap_behind_a_late_reply() {
    let world = World::new();
    let _ = world.record("memo", "key-1", &format!("{TOKEN} {TOKEN} {TOKEN} {TOKEN}"));
    let _ = world.record("notes", "key-3", &format!("{TOKEN} {TOKEN} {TOKEN}"));
    let _ = world.record("memo", "key-2", &format!("{TOKEN} {TOKEN}"));
    let (provider, identity) = (world.provider.clone(), world.identity);
    let clock = world.rig.worker_store();
    world.provider.on_call(Box::new(move || {
        let reads = provider
            .requests()
            .iter()
            .filter(|sent| matches!(sent, Logged::Read(_)))
            .count();
        match (reads, provider.requests().last()) {
            (1, Some(Logged::Read(_))) => provider.take_source(identity, name("memo")),
            (2, Some(Logged::Read(_))) => clock.advance(10_001),
            _ => {}
        }
    }));
    let called = world.call(&world.on(), &world.query(&["memo", "notes"]));
    let want = partial(
        vec![],
        false,
        &[("memo", GapKind::Denied), ("notes", DROPPED)],
    );
    assert_eq!(
        called.result,
        Ok(want),
        "the denied source gains no dropped gap"
    );
    assert_eq!(reads(&world).len(), 2, "no Read follows the late reply");
}

#[test]
fn the_check_ahead_of_the_result_runs_where_a_read_gave_content_that_a_later_denial_dropped() {
    let world = World::new();
    let task = child(&world, &[world.rig.scope]);
    let _ = world.record_as(task.identity, "memo", "key-1", &format!("{TOKEN} {TOKEN}"));
    let _ = world.record_as(task.identity, "memo", "key-2", TOKEN);
    let (provider, identity) = (world.provider.clone(), task.identity);
    let moved = sibling(&world, &task, &[world.rig.scope]);
    on_read(&world, 2, move || {
        provider.take_source(identity, name("memo"));
        moved();
    });
    let result = gather_as(&world, &world.on(), &task, &world.query(&["memo", "notes"]));
    let want = partial(
        vec![],
        false,
        &[("memo", GapKind::Denied), ("notes", GapKind::Denied)],
    );
    assert_eq!(result, Ok(want), "each source the Find asked holds Denied");
    assert_eq!(reads(&world).len(), 2);
}

#[test]
fn a_find_that_covers_tod_s_source_decides_more_alone() {
    let world = World::new();
    let subject = subject();
    let text = format!("{TOKEN} matched-qvzxc");
    let kept = world.claim(subject, &text, world.rig.scope);
    let _ = world.claim(subject, "plain-qvzxd", world.rig.scope);
    let _ = world.claim(subject, "plain-qvzxe", world.rig.scope);
    let called = world.call(&tod(&world), &world.about(subject, &[], 2));
    assert_eq!(
        called.result,
        Ok(whole(vec![record_item(&kept, &text)], false)),
        "three kept claims, a limit of two and a Find that says no more"
    );
    assert_eq!(found(&world).len(), 3);
}

#[test]
fn a_disable_behind_a_reply_s_judgement_sends_no_further_read() {
    for changed in [false, true] {
        let world = World::new();
        let _ = world.record("memo", "key-1", TOKEN);
        let retriever = Arc::new(world.on());
        let (off, store) = (Arc::downgrade(&retriever), world.store.clone());
        let task = Key::Task(world.lease.task);
        let from = world.store.ran().before_get;
        let arm = move || {
            store.before_get(task.clone(), || ());
            store.before_get(task, move || off.upgrade().unwrap().disable());
        };
        if changed {
            changed_at_first_read(&world, arm);
        } else {
            drop(world.on_call("find", arm));
        }
        let called = world.call(&retriever, &world.query(&["memo"]));
        assert_eq!(
            called.result,
            Ok(partial(vec![], false, &[("memo", OFF)])),
            "changed {changed}"
        );
        assert_eq!(
            world.store.ran().before_get - from,
            2,
            "the switch went off at the second read of the task row behind the reply"
        );
        assert_eq!(
            reads(&world).len(),
            usize::from(changed),
            "changed {changed}: no Read behind the switch"
        );
    }
}

#[test]
fn a_lease_taken_inside_a_read_whose_reply_is_on_time_ends_the_call_with_the_kernel_s_error() {
    for changed in [false, true] {
        let world = World::new();
        let _ = world.record("memo", "key-1", TOKEN);
        let expiry = world.rig.task(world.lease.task).0.lease_expires_at;
        let expiry = expiry.expect("a leased task").as_millis();
        world
            .rig
            .worker_store()
            .set(Timestamp::from_millis(expiry - 1));
        assert!(
            expiry + 1 < expiry - 1 + retrieval::DEADLINE_MS,
            "the take leaves the clock inside the deadline"
        );
        let take = world.take_lease();
        if changed {
            changed_at_first_read(&world, take);
        } else {
            on_read(&world, 1, take);
        }
        let called = world.call(&world.on(), &world.query(&["memo"]));
        assert_eq!(
            called.result,
            Err(KernelError::LeaseLost),
            "changed {changed}"
        );
        assert_eq!(
            world.logged(),
            ["bind", "find", "read"],
            "changed {changed}: no request behind the lost lease"
        );
    }
}

#[test]
fn a_record_hit_under_an_unreported_cover_of_tod_s_source_is_served_by_the_fallback_alone() {
    let world = World::new();
    let subject = subject();
    let text = [
        format!("{TOKEN} lower-qvzxf"),
        format!("{TOKEN} {TOKEN} higher-qvzxg"),
    ];
    let kept = claims(&world, subject, &text);
    world.wrapper.twist(Twist::Unreported(name("tod")));
    let called = world.call(&tod(&world), &world.about(subject, &[], 8));
    let want = vec![
        record_item(&kept[0], &text[0]),
        record_item(&kept[1], &text[1]),
    ];
    assert_eq!(
        called.result,
        Ok(partial(want, false, &[("tod", OUT)])),
        "each kept claim once, in key order"
    );
    assert_eq!(world.wrapper.fired(), [Twist::Unreported(name("tod"))]);
    assert_eq!(found(&world).len(), 2);
}

#[test]
fn the_call_s_deadline_is_read_behind_the_candidate_walk() {
    let world = World::new();
    let subject = subject();
    let text = format!("{TOKEN} walked-qvzxh");
    let kept = world.claim(subject, &text, world.rig.scope);
    let clock = world.rig.worker_store();
    world
        .store
        .before_get(kept.0.clone(), move || clock.advance(7));
    let called = world.call(&tod(&world), &world.about(subject, &[], 8));
    let want = Item::Record {
        key: kept.0.clone(),
        version: kept.1,
        statement: Statement::new(&text).unwrap(),
        deadline: Timestamp::from_millis(START + 7 + retrieval::DEADLINE_MS),
    };
    assert_eq!(called.result, Ok(whole(vec![want], false)));
    let sent = world
        .provider
        .requests()
        .into_iter()
        .map(|logged| match logged {
            Logged::Bind(request) => request.call.deadline,
            Logged::Find(request) => request.call.deadline,
            Logged::Read(request) => request.call.deadline,
        });
    let late = Timestamp::from_millis(START + 7 + retrieval::DEADLINE_MS);
    assert_eq!(sent.collect::<Vec<_>>(), [late, late]);
    assert_eq!(world.store.ran().before_get, 1, "the clock moved once");
}

#[test]
fn a_mint_that_gives_no_id_sends_no_request_and_leaves_rejected_on_each_source_it_reached() {
    use tod_core::trace::TraceError;
    for place in ["bind", "find", "read"] {
        let world = World::new();
        let subject = subject();
        let kept = claims(&world, subject, &texts(1)).remove(0);
        let _ = world.record("memo", "key-1", TOKEN);
        let clock = world.clock.clone();
        let past = move || clock.set(Timestamp::from_millis(1 << 48));
        let ran = match place {
            "bind" => {
                world.store.before_get(kept.0.clone(), past);
                None
            }
            "find" => Some(world.on_call("bind", past)),
            _ => Some(world.on_call("find", past)),
        };
        let retriever = tod(&world);
        let query = world.about(subject, &["memo"], 8);
        let (before, sends) = (world.untraced(), world.rig.destination.log());
        let commits = world.store.records().commits();
        let (result, entries) = hooked(&world, &retriever, &query);
        let refused = Err(KernelError::Trace(TraceError::IdUnavailable));
        assert_eq!((result, entries), (refused, 0), "{place}: no gap entry");
        assert_eq!(
            (world.untraced(), world.rig.destination.log()),
            (before, sends),
            "{place}: a refused call writes the entries of its requests alone"
        );
        assert_eq!(
            world.store.records().commits() - commits,
            world.logged().len() as u64,
            "{place}: a refused call commits once for each request that left"
        );
        let moved = match ran {
            Some(ran) => ran.load(std::sync::atomic::Ordering::SeqCst),
            None => world.store.ran().before_get,
        };
        assert_eq!(moved, 1, "the clock moved ahead of the {place}");
        let (sent, lines) = match place {
            "bind" => (vec![], "memo rejected\ntod rejected\n".to_owned()),
            "find" => (
                vec!["bind"],
                format!("bind {}\nmemo rejected\ntod rejected\n", bind_words(&world)),
            ),
            _ => (
                vec!["bind", "find"],
                format!("bind {}\nmemo rejected\n", bind_words(&world)),
            ),
        };
        assert_eq!(world.logged(), sent, "no request without an id: {place}");
        let payload = format!("retrieval-gap 1\n{lines}");
        let task = world.rig.task(world.lease.task).0;
        assert_eq!(
            *locked(&world.blobs.puts),
            [(task.compartment, payload.into_bytes())],
            "{place}: the one put names each source the call reached as rejected"
        );
    }
}

#[test]
fn a_disable_while_the_identity_is_read_leaves_switched_off_on_tod_s_source_too() {
    let world = World::new();
    let subject = subject();
    let text = texts(1);
    let kept = claims(&world, subject, &text);
    let retriever = Arc::new(tod(&world));
    let (held, store) = (retriever.clone(), world.store.clone());
    let root = Key::Scope(world.rig.scope);
    for _ in 0..2 {
        world.store.before_get(kept[0].0.clone(), || ());
    }
    world.store.before_get(kept[0].0.clone(), move || {
        store.after_get(root, move || held.disable());
    });
    let called = world.call(&retriever, &world.about(subject, &["memo"], 8));
    let want = partial(
        vec![record_item(&kept[0], &text[0])],
        false,
        &[("memo", OFF), ("tod", OFF)],
    );
    assert_eq!(called.result, Ok(want));
    assert_eq!(world.logged(), Vec::<&str>::new(), "no request leaves");
    let ran = world.store.ran();
    assert_eq!((ran.before_get, ran.after_get), (3, 1));
}

#[test]
fn a_disable_behind_a_served_read_hands_on_no_memory_item_and_sends_no_further_read() {
    let world = World::new();
    let _ = world.record("memo", "key-1", &format!("{TOKEN} {TOKEN}"));
    let _ = world.record("notes", "key-2", TOKEN);
    let retriever = Arc::new(world.on());
    let (off, store) = (Arc::downgrade(&retriever), world.store.clone());
    let task = Key::Task(world.lease.task);
    let from = world.store.ran().before_get;
    on_read(&world, 1, move || {
        store.before_get(task.clone(), || ());
        store.before_get(task, move || off.upgrade().unwrap().disable());
    });
    let called = world.call(&retriever, &world.query(&["memo", "notes"]));
    assert_eq!(
        called.result,
        Ok(partial(vec![], false, &[("memo", OFF), ("notes", OFF)]))
    );
    assert_eq!(world.store.ran().before_get - from, 2);
    assert_eq!(reads(&world).len(), 1, "no Read behind the switch");
}

#[test]
fn a_principal_moved_behind_the_find_s_judgement_denies_each_asked_source_with_no_read() {
    let world = World::new();
    let task = child(&world, &[world.rig.scope]);
    let _ = world.record_as(task.identity, "memo", "key-1", TOKEN);
    let moved = world.peer(sibling(&world, &task, &[world.rig.scope]));
    let (store, row) = (world.store.clone(), Key::Task(task.lease.task));
    let from = world.store.ran().before_get;
    drop(world.on_call("find", move || {
        store.before_get(row.clone(), || ());
        store.before_get(row, moved);
    }));
    let query = world.query(&["memo", "notes"]);
    let called = world.call_as(&world.on(), &task.lease, task.run, &query);
    let want = partial(
        vec![],
        false,
        &[("memo", GapKind::Denied), ("notes", GapKind::Denied)],
    );
    assert_eq!(
        called.result,
        Ok(want),
        "each source the Find asked holds Denied"
    );
    assert_eq!(world.store.ran().before_get - from, 2);
    assert!(reads(&world).is_empty(), "no Read behind the move");
}

#[test]
fn a_claim_that_the_task_stops_reading_inside_the_walk_stays_out_of_the_find() {
    for moved in [false, true] {
        let world = World::new();
        let (apart, subject) = (world.scope_id(), subject());
        world.root_reads(&[apart]);
        let task = child(&world, &[world.rig.scope, apart]);
        let text = texts(2);
        let kept = [
            world.claim(subject, &text[0], apart),
            world.claim(subject, &text[1], world.rig.scope),
        ];
        let (mut row, _) = world.rig.task(task.lease.task);
        row.read_private = true;
        world.put(Record::Task(row));
        let root = world
            .rig
            .scope_record(world.rig.scope, None, &[world.rig.scope]);
        let step: Box<dyn FnOnce() + Send> = match moved {
            true => Box::new(sibling(&world, &task, &[world.rig.scope])),
            false => Box::new(world.peer_put(Record::Scope(root))),
        };
        world.store.before_get(kept[1].0.clone(), world.peer(step));
        let query = world.about(subject, &[], 8);
        let called = world.call_as(&tod(&world), &task.lease, task.run, &query);
        assert_eq!(world.store.ran().before_get, 1, "moved {moved}");
        let want = vec![record_item(&kept[1], &text[1])];
        let lack = [("tod", GapKind::Denied)];
        assert_eq!(called.result, Ok(partial(want, false, &lack)), "{moved}");
        let sent: Vec<_> = found(&world).into_iter().map(|sent| sent.key).collect();
        assert_eq!(sent, [kept[1].0.clone()], "moved {moved}");
    }
}

#[test]
fn a_change_inside_the_second_pass_ahead_of_the_find_ends_the_call_contended() {
    for rewrite in [false, true] {
        let world = World::new();
        let (subject, apart) = (subject(), world.scope_id());
        world.root_reads(&[apart]);
        let text = texts(2);
        let kept = [
            world.claim(subject, &text[0], apart),
            world.claim(subject, &text[1], world.rig.scope),
        ];
        let root = world
            .rig
            .scope_record(world.rig.scope, None, &[world.rig.scope]);
        let change: Box<dyn FnOnce() + Send> = match rewrite {
            true => Box::new(moved(&world, &kept[0].0, "rewritten-qvzxk")),
            false => Box::new(world.peer_put(Record::Scope(root))),
        };
        for _ in 0..3 {
            world.store.before_get(kept[1].0.clone(), || ());
        }
        world.store.before_get(kept[1].0.clone(), change);
        let (result, entries) = hooked(&world, &tod(&world), &world.about(subject, &[], 8));
        assert_eq!((result, entries), (Err(KernelError::Contended), 0));
        assert_eq!(world.store.ran().before_get, 4, "rewrite {rewrite}");
        assert_eq!(world.logged(), ["bind"], "rewrite {rewrite}: no Find");
    }
}

#[test]
fn a_fault_inside_the_check_ahead_of_the_find_sends_no_find() {
    for row in ["lease", "switch", "deadline"] {
        let world = World::new();
        let subject = subject();
        let text = texts(1);
        let kept = claims(&world, subject, &text);
        let retriever = Arc::new(tod(&world));
        let (off, clock) = (Arc::downgrade(&retriever), world.rig.worker_store());
        let fault: Box<dyn FnOnce() + Send> = match row {
            "lease" => {
                let expiry = world.rig.task(world.lease.task).0.lease_expires_at;
                clock.set(Timestamp::from_millis(expiry.unwrap().as_millis() - 1));
                Box::new(world.take_lease())
            }
            "switch" => Box::new(move || off.upgrade().unwrap().disable()),
            _ => Box::new(move || clock.advance(retrieval::DEADLINE_MS + 1)),
        };
        let (store, key) = (world.store.clone(), kept[0].0.clone());
        let ran = world.on_call("bind", move || store.before_get(key, fault));
        let (result, _) = hooked(&world, &retriever, &world.about(subject, &[], 8));
        let armed = ran.load(std::sync::atomic::Ordering::SeqCst);
        assert_eq!((armed, world.store.ran().before_get), (1, 1), "{row}");
        let item = vec![record_item(&kept[0], &text[0])];
        let want = match row {
            "lease" => Err(KernelError::LeaseLost),
            "switch" => Ok(partial(item, false, &[("tod", OFF)])),
            _ => Ok(partial(item, false, &[("tod", DROPPED)])),
        };
        assert_eq!(result, want, "{row}");
        assert_eq!(world.logged(), ["bind"], "{row}: no Find leaves");
    }
}

#[test]
fn a_second_pass_that_keeps_no_candidate_and_asks_no_source_sends_no_find() {
    let world = World::new();
    let (subject, apart) = (subject(), world.scope_id());
    world.root_reads(&[apart]);
    let _ = world.claim(subject, &texts(1)[0], apart);
    let root = world
        .rig
        .scope_record(world.rig.scope, None, &[world.rig.scope]);
    let ran = world.on_call("bind", world.peer_put(Record::Scope(root)));
    let (result, entries) = hooked(&world, &tod(&world), &world.about(subject, &[], 8));
    assert_eq!(ran.load(std::sync::atomic::Ordering::SeqCst), 1);
    let want = partial(vec![], false, &[("tod", GapKind::Denied)]);
    assert_eq!((result, entries), (Ok(want), 1));
    assert_eq!(world.logged(), ["bind"], "nothing is left to ask");
}

#[test]
fn a_denied_read_drops_the_earlier_gaps_of_its_own_source_alone() {
    let world = World::new();
    let _ = world.record("memo", "key-1", &format!("{TOKEN} {TOKEN} {TOKEN}"));
    let (second, _) = world.record("memo", "key-2", &format!("{TOKEN} {TOKEN}"));
    let _ = world.record("notes", "key-3", TOKEN);
    world.wrapper.twist(Twist::RejectRead);
    let (provider, identity) = (world.provider.clone(), world.identity);
    on_read(&world, 1, move || {
        provider.delete(identity.workspace(), name("memo"), second);
        provider.take_source(identity, name("notes"));
    });
    let called = world.call(&world.on(), &world.query(&["memo", "notes"]));
    let lack = [
        ("memo", GapKind::Rejected),
        ("memo", GapKind::Missing),
        ("notes", GapKind::Denied),
    ];
    assert_eq!(called.result, Ok(partial(vec![], false, &lack)));
    assert_eq!(world.wrapper.fired(), [Twist::RejectRead]);
    assert_eq!(reads(&world).len(), 3, "each key takes its one Read");
}

const RESTRICTED: &str = "restricted bytes stand in no blob";

const DOCUMENT: &str = "the destination accepts one write of the document";

fn fresh(world: &World) -> RunId {
    let run = RunId::mint(world.rig.at(), world.rig.draw()).unwrap();
    world.rig.kernel.begin_run(&world.lease, run, &[]).unwrap();
    run
}

fn sent(world: &World) -> Vec<tod_core::ports::model_access::Sent> {
    world.rig.ports.model_access().calls()
}

fn puts(world: &World) -> usize {
    locked(&world.blobs.puts).len() + world.rig.blobs.stored().len()
}

fn watch_for(text: &str, homes: Vec<CompartmentId>, sinks: Vec<&'static str>) -> Watch {
    Watch {
        text: text.to_owned(),
        homes,
        sinks,
    }
}

fn names(logged: &Logged, source: &str) -> bool {
    match logged {
        Logged::Bind(bind) => bind.sources.contains(&name(source)),
        Logged::Find(find) => find.sources.contains(&name(source)),
        Logged::Read(read) => read.source == name(source),
    }
}

const OWN: &[u8] = b"own bytes qzown ";

fn turn(
    kernel: &tod_kernel::Kernel,
    world: &World,
    run: RunId,
    evidence: &[Item],
    limit: Cost,
) -> Result<EvidenceTurn, KernelError> {
    evidence_turn(kernel, &world.lease, run, &policy(), OWN, evidence, limit)
}

fn answered(
    kernel: &tod_kernel::Kernel,
    world: &World,
    run: RunId,
    evidence: &[Item],
    limit: Cost,
) -> (u64, Vec<u8>) {
    let turned = turn(kernel, world, run, evidence, limit);
    let Ok(EvidenceTurn::Model(ModelOutcome::Answered { charge, output, .. })) = turned else {
        panic!("the turn is answered: {turned:?}")
    };
    (charge.billionths(), output)
}

fn appended(texts: &[&String]) -> Vec<u8> {
    let texts = texts.iter().map(|text| text.as_bytes());
    [OWN].into_iter().chain(texts).collect::<Vec<_>>().concat()
}

fn price(call: &tod_core::ports::model_access::Sent, output: &[u8]) -> u64 {
    use tod_core::ports::model_access::InMemoryModelAccess as Model;
    Model::PRICE_IN * call.prompt.len() as u64 + Model::PRICE_OUT * output.len() as u64
}

fn replay_against_fresh_work_body(defect: bool) {
    let world = World::new();
    world.root_reads(&[]);
    let texts = [
        format!("Use template A {TOKEN} first-zqvxa"),
        format!("Use template B {TOKEN} second-zqvxb"),
        format!("{TOKEN} reference-zqvxc"),
        format!("{TOKEN} transient-zqvxd"),
    ];
    let mut list = retrieval::list();
    if defect {
        for source in ["refs", "temp"] {
            list.insert(name(source), Retention::Durable);
        }
    }
    let retriever = Retriever::new(Some(world.wrapper.clone() as Arc<dyn Retrieval>), list);
    retriever.enable();
    let answer =
        |run: RunId, evidence: &[Item]| answered(&world.kernel, &world, run, evidence, roomy());
    let mut turns = Vec::new();
    let query = world.query(&["memo"]);
    let first = world.record("memo", "template-zqvxe", &texts[0]);
    let one = ok(world.call(&retriever, &query).result);
    assert_eq!(
        one,
        whole(vec![memo(&world, &first, &texts[0])], false),
        "row 1"
    );
    let spend = Key::Spend(world.rig.scope);
    assert!(
        world.rig.observer().get(&spend).unwrap().is_none(),
        "row 1: the scope has spent nothing before the first turn"
    );
    turns.push(answer(world.run, items(&one)));
    let [sent1] = &sent(&world)[..] else {
        panic!("row 1: one model call")
    };
    let at = policy().instruction_text.len();
    assert!(
        sent1.breakpoints == [at as u64, sent1.prompt.len() as u64]
            && sent1.prompt[..at] == policy().instruction_text[..],
        "row 1: the breakpoints stand at the instruction's length and the prompt's length"
    );
    assert!(
        sent1.prompt[at..].ends_with(&appended(&[&texts[0]])),
        "row 1: the memory's text lies behind the instruction breakpoint"
    );
    world.provider.set_available(false);
    let request = |entry: &tod_core::records::TraceEntry| {
        entry.kind.as_str() == "request" && entry.run == world.run
    };
    let entries = world.rig.trace_entries().into_iter();
    let entry = entries.filter(request).collect::<Vec<_>>();
    let [entry] = &entry[..] else {
        panic!("row 2: one request entry of run 1")
    };
    let stores = || {
        let logged = world.provider.requests().len();
        (
            logged,
            support::snapshot(world.rig.observer()),
            puts(&world),
        )
    };
    let before = stores();
    let rebuilt = world.kernel.rebuild_prompt(entry.id).unwrap();
    assert_eq!(
        (rebuilt.bytes(), rebuilt.breakpoint_offsets()),
        (&sent1.prompt[..], &sent1.breakpoints[..]),
        "row 2: the rebuild equals the prompt the model received"
    );
    assert!(
        stores() == before,
        "row 2: the rebuild reads Tod's stores alone"
    );
    world.provider.set_available(true);
    let second = world.record("memo", "template-zqvxe", &texts[1]);
    let run = fresh(&world);
    let three = ok(world.call_as(&retriever, &world.lease, run, &query).result);
    assert_eq!(
        three,
        whole(vec![memo(&world, &second, &texts[1])], false),
        "row 3"
    );
    turns.push(answer(run, items(&three)));
    let prompt = &sent(&world)[1].prompt;
    assert!(
        prompt.ends_with(&appended(&[&texts[1]])) && !holds(prompt, &texts[0]),
        "row 3: a fresh run sees the second revision alone"
    );
    let again = world.kernel.rebuild_prompt(entry.id).unwrap();
    let first_text = texts[0].as_bytes();
    let windows = again.bytes().windows(first_text.len());
    let once = windows.filter(|window| *window == first_text).count();
    assert_eq!(
        (&again, once),
        (&rebuilt, 1),
        "row 3: run 1's rebuild stays equal and holds the first revision once"
    );
    world
        .provider
        .hide(world.identity, name("memo"), first.0.clone());
    let (run, from) = (fresh(&world), world.logged().len());
    let hidden = ok(world.call_as(&retriever, &world.lease, run, &query).result);
    assert_eq!(
        (&hidden, &world.logged()[from..]),
        (&whole(vec![], false), &["bind", "find"][..]),
        "row 4: the entry hidden from the principal"
    );
    world.provider.take_source(world.identity, name("memo"));
    let (run, from) = (fresh(&world), world.logged().len());
    let denied = world.call_as(&retriever, &world.lease, run, &query);
    let taken = ok(denied.result);
    assert_eq!(
        (&taken, &world.logged()[from..]),
        (
            &partial(vec![], false, &[("memo", GapKind::Denied)]),
            &["bind"][..]
        ),
        "row 4: the source taken from the principal"
    );
    let gap = format!(
        "retrieval-gap 1\nbind {}\nmemo denied\n",
        bind_words(&world)
    );
    assert_eq!(denied.payloads, [gap], "row 4: the gap names no key");
    turns.push(answer(run, items(&taken)));
    let prompt = &sent(&world)[2].prompt;
    assert!(
        !holds(prompt, &texts[0]) && !holds(prompt, &texts[1]),
        "row 4: the prompt holds neither revision"
    );
    let refs = world.record("refs", "ref-zqvxf", &texts[2]);
    let temp = world.record("temp", "temp-zqvxg", &texts[3]);
    let run = fresh(&world);
    let from = world.logged().len();
    let (calls, put, rows) = (
        sent(&world).len(),
        puts(&world),
        support::snapshot(world.rig.observer()),
    );
    let five = world.call_as(
        &retriever,
        &world.lease,
        run,
        &world.query(&["refs", "temp"]),
    );
    let result = ok(five.result);
    if let Ok(evidence) = result.whole() {
        turns.push(answer(run, evidence));
    }
    let bare = [&texts[2], &texts[3]].map(|text| watch_for(text, vec![], vec![]));
    let hits = world.hits(&bare, &[]).into_iter();
    let blobbed: Vec<_> = hits.filter(|hit| hit.2 == "blob").collect();
    assert_eq!(blobbed, vec![], "{RESTRICTED}: row 5: a blob");
    let withheld = [
        ("refs", GapKind::Withheld(Retention::ReferenceOnly)),
        ("temp", GapKind::Withheld(Retention::Transient)),
    ];
    assert_eq!(
        result,
        partial(vec![], false, &withheld),
        "{RESTRICTED}: row 5"
    );
    let words = "refs withheld reference-only\ntemp withheld transient\n";
    let payload = format!("retrieval-gap 1\nbind {}\n{words}", bind_words(&world));
    assert_eq!(
        five.payloads,
        [payload],
        "{RESTRICTED}: row 5: the gap names no key or revision"
    );
    let grown = (
        sent(&world).len(),
        puts(&world) - put,
        gained(&world, &rows, from),
    );
    assert_eq!(
        grown,
        (calls, 1, (1, 2)),
        "{RESTRICTED}: row 5: the step stops on the gap, behind the entries of one Bind and one Find"
    );
    let logged = world.provider.requests();
    let [bind @ Logged::Bind(_), find @ Logged::Find(_)] = &logged[from..] else {
        panic!("{RESTRICTED}: row 5: one Bind and one Find")
    };
    assert!(
        names(bind, "refs") && names(find, "refs"),
        "{RESTRICTED}: row 5: the Bind and the Find name the reference-only source"
    );
    let read_refs = |sent: &Logged| matches!(sent, Logged::Read(_)) && names(sent, "refs");
    assert!(
        !logged
            .iter()
            .any(|sent| names(sent, "temp") || read_refs(sent)),
        "{RESTRICTED}: row 6: no Read of the reference-only source and no request that names the transient one"
    );
    let home = CompartmentId::of(world.rig.scope);
    let shown = || vec!["returned", "prompt", "rebuilt"];
    let watched = [
        watch_for(&texts[0], vec![home], shown()),
        watch_for(&texts[1], vec![home], shown()),
        watch_for(&texts[2], vec![], vec![]),
        watch_for(&texts[3], vec![], vec![]),
        watch_for(first.0.as_str(), vec![], vec!["provider", "returned"]),
        watch_for(refs.0.as_str(), vec![], vec![]),
        watch_for(temp.0.as_str(), vec![], vec![]),
    ];
    let returned = [&one, &three, &hidden, &taken, &result];
    assert_eq!(
        world.hits(&watched, &returned),
        vec![],
        "{RESTRICTED}: row 6: the zeros"
    );
    let Record::Spend(spend) = world.rig.row(&spend).into_record() else {
        panic!("the scope's spend row")
    };
    assert_eq!(
        (
            effects(&world),
            sent(&world).len(),
            turns.len(),
            spend.holds.len()
        ),
        ((0, 0, 0), 3, 3, 0),
        "the end: no effect, three model calls and no hold"
    );
    for (at, (call, (charge, output))) in sent(&world).iter().zip(&turns).enumerate() {
        assert_eq!(
            *charge,
            price(call, output),
            "the end: turn {at}: the charge is the model's price of its prompt and its output"
        );
    }
    let charges = turns.iter().map(|turn| turn.0).sum::<u64>();
    assert_eq!(
        spend.settled.billionths(),
        charges,
        "the end: the settled sum equals the charges of the three turns"
    );
}

#[derive(Default)]
struct Crossing {
    armed: bool,
    binding: Option<Binding>,
    first: Option<Reply<ReadAnswer>>,
    judged: Vec<Dropped>,
}

struct Crossed {
    inner: Arc<retrieval::Wrapper>,
    held: Mutex<Crossing>,
}

impl Retrieval for Crossed {
    fn bind(&self, request: &BindRequest) -> Reply<BindAnswer> {
        let reply = self.inner.bind(request);
        let answer = reply.clone().accept(&request.call, request.call.deadline);
        if let Ok(BindAnswer::Bound(offer)) = answer {
            locked(&self.held).binding = request.take(offer);
        }
        reply
    }

    fn find(&self, request: &FindRequest) -> Reply<FindAnswer> {
        self.inner.find(request)
    }

    fn read(&self, request: &ReadRequest) -> Reply<ReadAnswer> {
        let reply = self.inner.read(request);
        let mut held = locked(&self.held);
        if !held.armed {
            return reply;
        }
        let Some(first) = held.first.take() else {
            held.first = Some(reply.clone());
            return reply;
        };
        held.armed = false;
        let binding = held.binding.clone().expect("a taken binding");
        let judged = first
            .clone()
            .accept(&request.call, request.call.deadline, &binding);
        held.judged.extend(judged.err());
        first
    }
}

/// `at_read` schedules `step` at Read count `reads(world).len() + later` and returns a counter that changes from 0
/// to 1 after `step` returns.
fn at_read(world: &World, later: usize, step: impl FnOnce() + Send + 'static) -> Arc<AtomicUsize> {
    let (ran, at) = (Arc::new(AtomicUsize::new(0)), reads(world).len() + later);
    let runs = ran.clone();
    on_read(world, at, move || {
        step();
        runs.fetch_add(1, Ordering::SeqCst);
    });
    ran
}

fn due(mut item: Item, at: u64) -> Item {
    let (Item::Record { deadline, .. } | Item::Memory { deadline, .. }) = &mut item;
    *deadline = Timestamp::from_millis(at);
    item
}

fn operations(world: &World) -> usize {
    let rows = support::snapshot(world.rig.observer());
    let operation = |row: &&tod_core::ports::record_store::Versioned| {
        matches!(row.record(), Record::Operation(_))
    };
    rows.iter().filter(operation).count()
}

fn effects(world: &World) -> (usize, usize, usize) {
    let log = world.rig.destination.log();
    let delivered = log.iter().filter(|call| call.verb == "deliver").count();
    let writes = world.rig.ports.destination().writes(&tracker()).len();
    (operations(world), delivered, writes)
}

fn checkpoint(world: &World) -> Vec<u8> {
    let entries = world.rig.trace_entries().into_iter();
    let mut run =
        entries.filter(|entry| entry.kind.as_str() == "checkpoint" && entry.run == world.run);
    let entry = run.next().expect("run 1's checkpoint entry");
    let tod_core::records::PayloadRef::Stored(hash) = entry.payload_ref else {
        panic!("run 1's checkpoint names a stored payload")
    };
    let mut blobs = world.rig.blobs.stored().into_iter().map(|(_, bytes)| bytes);
    let named = |bytes: &Vec<u8>| tod_core::records::ContentHash::of(bytes) == hash;
    blobs.find(named).expect("run 1's checkpoint payload")
}

struct Accounted {
    charge: u64,
    output: Vec<u8>,
    cost: u64,
    holds: usize,
    settled: u64,
    appended: Vec<u8>,
}

#[track_caller]
fn gather_behind_restart(
    world: &World,
    (kernel, retriever): (&tod_kernel::Kernel, &Retriever),
    query: &GatherQuery,
    row: &str,
) -> (Gathered, Vec<&'static str>) {
    let trace = |row: &&tod_core::ports::record_store::Versioned| {
        matches!(row.record(), Record::TraceEntry(_))
    };
    let apart = |rows: &[tod_core::ports::record_store::Versioned]| {
        let kept = rows.iter().filter(|row| !trace(row));
        kept.cloned().collect::<Vec<_>>()
    };
    let before = support::snapshot(world.rig.observer());
    let (put, stored) = (puts(world), world.rig.blobs.stored().len());
    let (calls, sends, from) = (
        sent(world).len(),
        world.rig.destination.log(),
        world.logged().len(),
    );
    let result = ok(retriever.gather(kernel, &world.lease, world.run, query));
    let after = support::snapshot(world.rig.observer());
    let rule = "a call writes trace entries alone";
    assert_eq!(apart(&after), apart(&before), "{row}: {rule}");
    assert_eq!(
        (sent(world).len(), world.rig.destination.log()),
        (calls, sends),
        "{row}: {rule}"
    );
    assert!(
        before.iter().filter(trace).all(|old| after.contains(old)),
        "{row}: the call keeps each old trace at its version"
    );
    let entries = after
        .iter()
        .filter(|row| trace(row) && !before.contains(row));
    let entries = entries.filter_map(|row| match row.record() {
        Record::TraceEntry(entry) => Some(entry.clone()),
        _ => None,
    });
    let entries = entries.collect::<Vec<_>>();
    let payloads = world.rig.blobs.stored()[stored..].to_vec();
    let gap = usize::from(result.whole().is_err());
    let (gaps, asked) = gained(world, &before, from);
    let left = world.logged().len() - from;
    assert_eq!(asked, left, "{row}: one entry for each request that left");
    assert_eq!(
        (gaps, puts(world) - put, payloads.len()),
        (gap, gap, gap),
        "{row}: a call writes one gap entry for each Partial and nothing else beside them"
    );
    let gaps = entries
        .iter()
        .filter(|entry| entry.kind.as_str() == "retrieval-gap");
    for entry in gaps {
        let named = |(_, bytes): &(CompartmentId, Vec<u8>)| {
            let hash = tod_core::records::ContentHash::of(bytes);
            entry.payload_ref == tod_core::records::PayloadRef::Stored(hash)
        };
        assert!(
            payloads.iter().any(named),
            "{row}: the gap entry names the payload the call put"
        );
    }
    let task = world.rig.task(world.lease.task).0.compartment;
    let clean = |(at, bytes): &(CompartmentId, Vec<u8>)| {
        *at == task && !holds(bytes, TOKEN) && !holds(bytes, "/srv/")
    };
    assert!(
        payloads.iter().all(clean),
        "{row}: a gap payload stands in the task's compartment and holds neither the query text nor a provenance"
    );
    (result, world.logged()[from..].to_vec())
}

fn recovery_and_rollback_body(defect: bool) {
    let mut world = World::new();
    world.root_reads(&[]);
    let quotes = p5_model::Quotes::over(world.ports.model_access.clone());
    world.ports.model_access = quotes.clone();
    let inside = Arc::new(Mutex::new(Vec::new()));
    let (store, scope, record) = (world.rig.worker_store(), world.rig.scope, inside.clone());
    world.rig.ports.model_access().on_call(Box::new(move || {
        let row = store.get(&Key::Spend(scope)).unwrap().expect("a spend row");
        let Record::Spend(spend) = row.into_record() else {
            panic!("the scope's spend row")
        };
        let holds = spend.holds.iter();
        let holds = holds.map(|hold| (hold.correlation, hold.amount.billionths()));
        locked(&record).push(holds.collect::<Vec<_>>());
    }));
    let texts = [
        format!("{TOKEN} claim-zqvxh"),
        format!("{TOKEN} {TOKEN} kept-zqvxi"),
        format!("{TOKEN} gone-zqvxj"),
        format!("{TOKEN} {TOKEN} {TOKEN} again-zqvxk"),
    ];
    let subject = subject();
    let claim = world.claim(subject, &texts[0], world.rig.scope);
    let kept = world.record("memo", "kept-zqvxl", &texts[1]);
    let gone = world.record("memo", "gone-zqvxm", &texts[2]);
    let held = Mutex::default();
    let crossed = Arc::new(Crossed {
        inner: world.wrapper.clone(),
        held,
    });
    let provider = crossed.clone() as Arc<dyn Retrieval>;
    let retriever = Retriever::new(Some(provider.clone()), listed(Retention::Durable));
    retriever.enable();
    let query = world.about(subject, &["memo"], 8);
    let kernel = world.worker();
    let mut turns = Vec::new();
    let clock = world.rig.worker_store();
    let late = world.on_call("find", move || clock.advance(10_001));
    let r1 = ok(world.call(&retriever, &query).result);
    let ranked = |at: u64| due(record_item(&claim, &texts[0]), at);
    let both = [("memo", DROPPED), ("tod", DROPPED)];
    assert_eq!(r1, partial(vec![ranked(DEADLINE)], false, &both), "row 1");
    assert_eq!(
        (late.load(Ordering::SeqCst), world.logged()),
        (1, vec!["bind", "find"]),
        "row 1: the reply at the Find is held past the deadline"
    );
    let spend_row = || {
        world
            .rig
            .observer()
            .get(&Key::Spend(world.rig.scope))
            .unwrap()
    };
    let unspent = spend_row();
    let spent = || {
        let Some(Record::Spend(spend)) = spend_row().map(|row| row.into_record()) else {
            panic!("the scope's spend row")
        };
        spend
    };
    let answer =
        |kernel: &tod_kernel::Kernel, evidence: &[Item], limit: Cost, texts: &[&String]| {
            let (charge, output) = answered(kernel, &world, world.run, evidence, limit);
            let (cost, after) = (quotes.last_answer().cost.billionths(), spent());
            Accounted {
                charge,
                output,
                cost,
                holds: after.holds.len(),
                settled: after.settled.billionths(),
                appended: appended(texts),
            }
        };
    assert_eq!(
        turn(&kernel, &world, world.run, items(&r1), roomy()),
        Ok(EvidenceTurn::Expired),
        "row 1: the items are past the call's deadline"
    );
    assert_eq!(
        (quotes.seen().len(), sent(&world).len(), spend_row()),
        (0, 0, unspent),
        "row 1: nothing quoted, sent or held"
    );
    let later_deadline = DEADLINE + 10_001;
    let standing = due(memo(&world, &kept, &texts[1]), later_deadline);
    let deleted = due(memo(&world, &gone, &texts[2]), later_deadline);
    let from = world.logged().len();
    let again = ok(world.call(&retriever, &query).result);
    let all = vec![standing.clone(), ranked(later_deadline), deleted];
    assert_eq!(
        (again.clone(), &world.logged()[from..]),
        (whole(all, false), &["bind", "find", "read", "read"][..]),
        "row 1: the caller gathers again"
    );
    world.wrapper.twist(Twist::OtherVersion);
    let from = world.logged().len();
    let r2 = ok(world.call(&retriever, &query).result);
    assert_eq!(
        r2,
        partial(vec![ranked(later_deadline)], false, &both),
        "row 2"
    );
    assert_eq!(
        (world.wrapper.fired(), &world.logged()[from..]),
        (vec![Twist::OtherVersion], &["bind"][..]),
        "row 2: the binding under a version that was not offered is not taken"
    );
    turns.push(answer(&kernel, items(&r2), roomy(), &[&texts[0]]));
    assert!(
        holds(&sent(&world)[0].prompt, &texts[0]),
        "row 2: the prompt holds the claim"
    );
    locked(&crossed.held).armed = true;
    let from = world.logged().len();
    let r3 = ok(world.call(&retriever, &query).result);
    let first = vec![standing.clone(), ranked(later_deadline)];
    assert_eq!(
        r3,
        partial(first.clone(), false, &[("memo", DROPPED)]),
        "row 3"
    );
    assert_eq!(
        (
            locked(&crossed.held).judged.clone(),
            &world.logged()[from..]
        ),
        (
            vec![Dropped::Mismatched],
            &["bind", "find", "read", "read"][..]
        ),
        "row 3: the second Read gets the first Read's held answer"
    );
    let requests = world.provider.requests();
    let asked = requests[from..].iter().filter_map(|logged| match logged {
        Logged::Read(read) => Some((&read.key, &read.expected)),
        _ => None,
    });
    let [(one, at), (other, also)] = &asked.collect::<Vec<_>>()[..] else {
        panic!("row 3: two Reads")
    };
    assert!(
        one != other && at == also,
        "row 3: the two Reads ask two keys at one revision, so the held answer differs by its request id"
    );
    let joined = [&texts[1], &texts[0]];
    let length = sent(&world)[0].prompt.len() + turns[0].output.len() + appended(&joined).len();
    let model = world.rig.ports.model_access();
    let own = model.quote(&policy().model, length as u64, policy().max_output);
    turns.push(answer(&kernel, items(&r3), own, &joined));
    let (store, workspace) = (world.provider.clone(), world.identity.workspace());
    let delete = |key: &MemoryKey| {
        let (store, key) = (store.clone(), key.clone());
        move || store.delete(workspace, name("memo"), key)
    };
    let hook = at_read(&world, 2, delete(&gone.0));
    let from = world.logged().len();
    let (calls, rows) = (sent(&world).len(), operations(&world));
    let four = world.call(&retriever, &query);
    let r4 = ok(four.result);
    if let Ok(evidence) = r4.whole() {
        turns.push(answer(&kernel, evidence, roomy(), &[]));
        let effect = EffectRequest::new(EffectKind::new("document").unwrap(), tracker(), vec![]);
        let _ = kernel.request_effect(&world.lease, effect);
    }
    assert_eq!(
        (sent(&world).len(), operations(&world)),
        (calls, rows),
        "row 4: a step that requires the deleted key's evidence stops on the gap"
    );
    let missing = [("memo", GapKind::Missing)];
    assert_eq!(r4, partial(first.clone(), false, &missing), "row 4");
    assert_eq!(
        (hook.load(Ordering::SeqCst), &world.logged()[from..]),
        (1, &["bind", "find", "read", "read"][..]),
        "row 4: the key is deleted inside its Read"
    );
    let words = format!(
        "retrieval-gap 1\nbind {}\nmemo missing\n",
        bind_words(&world)
    );
    assert_eq!(four.payloads, [words], "row 4: the gap names no key");
    let payload = [items(&r3)[0].bytes(), items(&r3)[1].bytes()].concat();
    let document = |kind: &str| {
        let kind = EffectKind::new(kind).unwrap();
        EffectRequest::new(kind, tracker(), payload.clone())
    };
    let operation = kernel
        .request_effect(&world.lease, document("document"))
        .unwrap();
    world.rig.ports.destination().lose_next_response();
    let state = kernel.dispatch(&world.lease, operation);
    let unknown = tod_core::records::OperationState::Unknown;
    assert_eq!(state, Ok(unknown), "row 5: the response is lost");
    let further = world.worker();
    let further_retriever = Arc::new(Retriever::new(Some(provider), listed(Retention::Durable)));
    let confirmed = tod_core::records::OperationState::Confirmed;
    assert_eq!(
        further.reconcile(operation),
        Ok(confirmed),
        "row 5: the further worker settles it"
    );
    let verbs: Vec<_> = world
        .rig
        .destination
        .log()
        .iter()
        .map(|call| call.verb)
        .collect();
    let write = world.rig.ports.destination().writes(&tracker())[0].clone();
    assert_eq!(
        (
            verbs,
            world.rig.operation(operation).receipt,
            write.payload()
        ),
        (
            vec!["deliver", "lookup"],
            Some(write.receipt().clone()),
            &payload[..]
        ),
        "row 5: the further worker looks the write up and keeps its receipt"
    );
    if defect {
        let copy = further.request_effect(&world.lease, document("document-copy"));
        let delivered = further.dispatch(&world.lease, copy.unwrap());
        assert_eq!(delivered, Ok(confirmed), "the copy is delivered");
    }
    assert_eq!(
        world.rig.ports.destination().writes(&tracker()).len(),
        1,
        "{DOCUMENT}: row 5: one held write"
    );
    let (rows, delivered, _) = effects(&world);
    assert_eq!(
        (rows, delivered),
        (1, 1),
        "row 5: one operation row and one deliver call"
    );
    let behind = (&further, &*further_retriever);
    let gather = |row: &str| gather_behind_restart(&world, behind, &query, row);
    let (off, logged) = gather("row 6");
    let switched = [("memo", OFF), ("tod", OFF)];
    assert_eq!(
        (&off, logged.len()),
        (&partial(vec![ranked(later_deadline)], false, &switched), 0),
        "row 6: the new Retriever starts off"
    );
    further_retriever.enable();
    let (r6, logged) = gather("row 6");
    assert_eq!(
        (r6.clone(), logged),
        (whole(first.clone(), false), vec!["bind", "find", "read"]),
        "row 6: one gather behind the enable is whole"
    );
    turns.push(answer(&further, items(&r6), roomy(), &joined));
    let outage = world.provider.clone();
    let hook = at_read(&world, 1, move || outage.set_available(false));
    let (r7, logged) = gather("row 7");
    assert_eq!(
        r7,
        partial(vec![ranked(later_deadline)], false, &[("memo", OUT)]),
        "row 7"
    );
    assert_eq!(
        (hook.load(Ordering::SeqCst), logged),
        (1, vec!["bind", "find", "read"]),
        "row 7: the provider is made unavailable behind an accepted Find"
    );
    world.provider.set_available(true);
    let (back, logged) = gather("row 7");
    assert_eq!(
        (back.clone(), logged),
        (whole(first.clone(), false), vec!["bind", "find", "read"]),
        "row 7: the provider available again"
    );
    let switch = Arc::downgrade(&further_retriever);
    let hook = at_read(&world, 1, move || switch.upgrade().unwrap().disable());
    let (r8, logged) = gather("row 8");
    assert_eq!(
        r8,
        partial(vec![ranked(later_deadline)], false, &[("memo", OFF)]),
        "row 8"
    );
    assert_eq!(
        (hook.load(Ordering::SeqCst), logged),
        (1, vec!["bind", "find", "read"]),
        "row 8: the host's switch turned off behind an accepted Find"
    );
    further_retriever.enable();
    let read_gone = || {
        reads(&world)
            .iter()
            .filter(|(key, _)| key == gone.0.as_str())
            .count()
    };
    let before = read_gone();
    let (r9, logged) = gather("row 9");
    assert_eq!(
        (&r9, read_gone(), logged),
        (
            &whole(first.clone(), false),
            before,
            vec!["bind", "find", "read"]
        ),
        "row 9: no item and no Read of the deleted key"
    );
    let _ = world.record("memo", gone.0.as_str(), &texts[3]);
    let hook = at_read(&world, 1, delete(&gone.0));
    let (recorded, logged) = gather("row 9");
    assert_eq!(
        (recorded.clone(), logged),
        (
            partial(first, false, &missing),
            vec!["bind", "find", "read", "read"]
        ),
        "row 9"
    );
    assert_eq!(
        (hook.load(Ordering::SeqCst), read_gone()),
        (1, before + 1),
        "row 9: the key recorded again is deleted inside its one Read"
    );
    let (quoted, prompts, inside) = (quotes.seen(), sent(&world), locked(&inside).clone());
    assert_eq!(
        (quoted.len(), prompts.len(), turns.len(), inside.len()),
        (3, 3, 3, 3),
        "row 10: the answered turns"
    );
    assert_eq!(
        quoted[1].3.billionths(),
        own.billionths(),
        "row 10: turn 1 runs at a limit equal to its own quote"
    );
    let mut earlier = [&policy().instruction_text[..], &checkpoint(&world)].concat();
    let mut settled = 0;
    let rows = quoted.iter().zip(&prompts).zip(turns.iter().zip(&inside));
    for (at, (((_, length, _, quote), call), (turn, held))) in rows.enumerate() {
        let expected = [&earlier[..], &turn.appended].concat();
        assert_eq!(
            (*length, &call.prompt),
            (call.prompt.len() as u64, &expected),
            "row 10: turn {at}: the quote covers the instruction, the history and the appended part"
        );
        assert_eq!(
            held,
            &vec![(call.correlation, quote.billionths())],
            "row 10: turn {at}: inside the call the scope holds the turn's quote alone"
        );
        assert_eq!(
            turn.charge, turn.cost,
            "row 10: turn {at}: the charge is the model's cost"
        );
        assert!(
            turn.charge < quote.billionths(),
            "row 10: turn {at}: the charge {} stands under the quote {}",
            turn.charge,
            quote.billionths()
        );
        settled += turn.cost;
        assert_eq!(
            (turn.holds, turn.settled),
            (0, settled),
            "row 10: turn {at}: behind the answer no hold stands and the settled sum grew by its cost"
        );
        earlier = [&call.prompt[..], &turn.output].concat();
    }
    let spend = spent();
    assert_eq!(
        (spend.holds.len(), spend.settled.billionths()),
        (0, settled),
        "row 10: no hold stands and the settled sum equals the answered turns' costs"
    );
    let home = CompartmentId::of(world.rig.scope);
    let shown = vec!["returned", "prompt", "destination", "rebuilt"];
    let asked = vec!["provider", "returned"];
    let watched = [
        watch_for(&texts[0], vec![home], [&shown[..], &["provider"]].concat()),
        watch_for(&texts[1], vec![home], shown),
        watch_for(&texts[2], vec![], vec!["returned"]),
        watch_for(&texts[3], vec![], vec![]),
        watch_for(kept.0.as_str(), vec![], asked.clone()),
        watch_for(gone.0.as_str(), vec![], asked),
    ];
    let returned = [
        &r1, &again, &r2, &r3, &r4, &off, &r6, &r7, &back, &r8, &r9, &recorded,
    ];
    assert_eq!(
        world.rig.ports.destination().writes(&tracker()).len(),
        1,
        "{DOCUMENT}: the end: one held write"
    );
    let (rows, delivered, _) = effects(&world);
    assert_eq!(
        (rows, delivered),
        (1, 1),
        "the end: one operation row and one deliver call"
    );
    assert!(
        distinct(&ids(&world)),
        "row 6: no request id repeats across the restart"
    );
    assert_eq!(world.hits(&watched, &returned), vec![], "the zeros");
}
