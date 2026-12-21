use std::collections::{BTreeMap, BTreeSet};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;

use tod_core::ports::record_store::{IndexEntry, PageLimit, Record, RecordStore};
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
    support::peer_put(&world.rig, Record::Claim(claim))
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
    let (result, entries) = hooked(&world, &tod(&world), &world.about(subject, &[], 8));
    let now = (kept.0.clone(), world.rig.row(&kept.0).version());
    assert_eq!(now.1, kept.1 + 1, "the hook moved the row once");
    assert_eq!(result, Ok(whole(vec![record_item(&now, &text)], false)));
    assert_eq!(
        found(&world)[0].version,
        now.1,
        "the candidate holds the moved row"
    );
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
    let (result, entries) = hooked(&world, &tod(&world), &world.about(subject, &[], 8));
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
        world.on_call("find", support::peer_put(rig, Record::Claim(claim)));
        let (result, entries) = hooked(&world, &tod(&world), &world.about(subject, &[], 8));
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
    let before = world.rig.trace_entries().len();
    let result = retriever.gather(&world.kernel, &world.lease, world.run, query);
    (result, world.rig.trace_entries().len() - before)
}

#[test]
fn the_fallback_serves_the_kept_claims_in_key_order_up_to_the_limit_with_the_cause() {
    let text = texts(3);
    let serve = |world: &World, kept: &[(Key, u64)]| {
        vec![
            record_item(&kept[0], &text[0]),
            record_item(&kept[1], &text[1]),
        ]
    };
    let cases: [(fn(&World) -> Retriever, GapKind); 3] = [
        (
            |world| Retriever::new(None, listed(Retention::Durable)),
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
        let want = partial(serve(&world, &kept), true, &[("tod", kind), ("memo", kind)]);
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
fn a_record_hit_outside_the_candidates_or_at_another_version_drops_the_reply_whole() {
    for other in [false, true] {
        let world = World::new();
        let subject = subject();
        let text = texts(2);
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
    let narrowed = support::peer_put(
        &world.rig,
        Record::Scope(
            world
                .rig
                .scope_record(world.rig.scope, None, &[world.rig.scope]),
        ),
    );
    world.on_call("find", narrowed);
    world.wrapper.twist(Twist::Twice);
    let (result, _) = hooked(&world, &tod(&world), &world.about(subject, &[], 8));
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
    scope: ScopeId,
    identity: tod_core::identity::Identity,
}

fn child(world: &World, reads: &[ScopeId]) -> Child {
    let rig = &world.rig;
    let scope = world.scope_id();
    rig.put(Record::Scope(rig.scope_record(
        scope,
        Some(rig.scope),
        reads,
    )));
    let id = TaskId::mint(rig.at(), rig.draw()).unwrap();
    let home = CompartmentId::of(rig.scope);
    rig.put(Record::Task(Task::new(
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
        scope,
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
        let (provider, identity) = (world.provider.clone(), world.identity);
        on_read(&world, 1, move || {
            drop(provider.record(entry(identity, "key-1", "qzvkt later")))
        });
        let clock = world.rig.worker_store();
        if at == 2 {
            let provider = world.provider.clone();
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
            let provider = world.provider.clone();
            world.provider.on_call(Box::new(move || {
                if matches!(provider.requests().last(), Some(Logged::Read(_))) {
                    drop(provider.record(entry(identity, "key-1", "qzvkt later")));
                    clock.advance(10_001);
                }
            }));
        }
        let called = world.call(&world.on(), &world.query(&["memo"]));
        assert_eq!(
            called.result,
            Ok(partial(vec![], false, &[("memo", DROPPED)])),
            "Read {at}"
        );
        assert_eq!(reads(&world).len(), at, "no refresh behind a late reply");
    }
    let world = World::new();
    let _ = world.record("memo", "key-1", &format!("{TOKEN} {TOKEN}"));
    let _ = world.record("notes", "key-2", TOKEN);
    let clock = world.rig.worker_store();
    on_read(&world, 1, move || clock.advance(10_001));
    let called = world.call(&world.on(), &world.query(&["memo", "notes"]));
    assert_eq!(
        called.result,
        Ok(partial(
            vec![],
            false,
            &[("memo", DROPPED), ("notes", DROPPED)]
        ))
    );
    assert_eq!(
        world.logged(),
        ["bind", "find", "read"],
        "one Read in the log"
    );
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
    for at in [1, 2] {
        let world = World::new();
        let subject = subject();
        let text = format!("{TOKEN} {TOKEN} {TOKEN} ranked-xvqza");
        let kept = world.claim(subject, &text, world.rig.scope);
        let _ = world.record("memo", "key-1", &format!("{TOKEN} {TOKEN}"));
        let _ = world.record("memo", "key-2", TOKEN);
        let (provider, identity) = (world.provider.clone(), world.identity);
        on_read(&world, at, move || {
            provider.take_source(identity, name("memo"))
        });
        let called = world.call(&tod(&world), &world.about(subject, &["memo"], 8));
        let want = partial(
            vec![record_item(&kept, &text)],
            false,
            &[("memo", GapKind::Denied)],
        );
        assert_eq!(called.result, Ok(want), "Read {at}");
        assert_eq!(reads(&world).len(), at, "no further Read names the source");
        assert!(world.rig.task(world.lease.task).0.exposed);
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
        rig.put(Record::Scope(rig.scope_record(other, None, &[other])));
        let narrow = support::peer_put(rig, Record::Scope(rig.scope_record(rig.scope, None, &[])));
        let moved = support::peer_put(
            rig,
            Record::Scope(rig.scope_record(rig.scope, Some(other), &[rig.scope])),
        );
        match row {
            0 => world.on_call("find", narrow),
            1 => world.on_call("find", moved),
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
    rig.put(Record::Scope(rig.scope_record(
        scope,
        Some(rig.scope),
        reads,
    )));
    let (mut row, _) = rig.task(task.lease.task);
    row.scope = scope;
    support::peer_put(rig, Record::Task(row))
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
}

#[test]
fn a_lease_taken_behind_the_last_read_ends_the_call_with_the_kernel_s_error() {
    let world = World::new();
    let subject = subject();
    let kept = claims(&world, subject, &texts(1)).remove(0);
    let _ = world.record("memo", "key-1", TOKEN);
    for _ in 0..3 {
        world.store.before_get(kept.0.clone(), || ());
    }
    world.store.before_get(kept.0.clone(), world.take_lease());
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

fn neither(world: &World) -> (Child, (MemoryKey, Revision)) {
    let task = child(world, &[world.rig.scope]);
    let content = world.record_as(task.identity, "memo", "key-1", TOKEN);
    (task, content)
}

#[test]
fn a_read_that_gives_no_evidence_commits_nothing() {
    let world = World::new();
    let (task, _) = neither(&world);
    let row = world.rig.task(task.lease.task);
    let (provider, identity) = (world.provider.clone(), task.identity);
    on_read(&world, 1, move || {
        provider.take_source(identity, name("memo"))
    });
    let result = gather_as(&world, &world.on(), &task, &world.query(&["memo"]));
    assert_eq!(
        result,
        Ok(partial(vec![], false, &[("memo", GapKind::Denied)]))
    );
    assert_eq!(
        world.rig.task(task.lease.task),
        row,
        "the task row is equal"
    );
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
    world.store.before_commit(move || {
        clock.advance(tod_core::verbs::LEASE_TERM_MS + 1);
        other.claim(id).unwrap();
    });
    let result = gather_as(&world, &world.on(), &task, &world.query(&["memo"]));
    assert_eq!(result, Err(KernelError::LeaseLost));
    let fenced = world.store.commit_attempts().iter().any(|attempt| {
        matches!(
            attempt,
            Err(tod_core::ports::record_store::CommitError::Fenced(_))
        )
    });
    assert!(
        fenced && !world.rig.task(id).0.exposed,
        "no new fact behind a lost fence"
    );
    let world = World::new();
    let (task, _) = neither(&world);
    let (other, id) = (world.other.clone(), task.lease.task);
    world
        .store
        .before_commit(move || other.cancel_task(id).unwrap());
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
                .before_commit(move || drop(other.renew(&lease).unwrap()));
        }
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
}
