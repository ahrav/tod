//! The consumer's replay and recovery rows in real time over the socket adapter and the model adapter.

use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::time::Instant;

use retrieval_port::frames::{BIND, FIND};
use retrieval_port::made::identity;
use retrieval_socket::bench::{Bench, policy};
use retrieval_socket::control::SKEW;
use retrieval_socket::desk::list;
use retrieval_socket::scene::{entry, query, told};
use retrieval_socket::served::{DIE_AHEAD, HOLD};
use tod_core::identity::Identity;
use tod_core::ports::record_store::{Record, RecordKind};
use tod_core::ports::retrieval::Staging;
use tod_core::records::{Cost, RunId, TraceEntry};
use tod_core::verbs::{Lease, ModelOutcome};
use tod_kernel::{EvidenceTurn, Gathered, Item, KernelError, Retriever, evidence_turn};

const DEADLINE: u64 = 200;
const OWN: &[u8] = b"own qzown ";

fn people() -> [Identity; 2] {
    let workspace = 0x00a1_0000_0000_0000_0000_0000_0000_00a1;
    [0xc2_u128, 0xc3].map(|child| identity(workspace, Some(workspace - 0xa1 + child)))
}

fn bench(name: &str) -> Bench {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("{name}{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("the test's directory");
    let program = PathBuf::from(env!("CARGO_BIN_EXE_provider"));
    let bench = Bench::new(&program, &dir, &people(), 1 << 50);
    for (key, text) in [("k1", "qzvkt one "), ("k2", "qzvkt two ")] {
        let laid = Staging::Record(entry(people()[0], "notes", key, text));
        bench.remote.lay(&laid);
    }
    bench
}

fn items(result: &Result<Gathered, KernelError>) -> Vec<Item> {
    match result {
        Ok(Gathered::Whole { items, .. } | Gathered::Partial { items, .. }) => items.clone(),
        Err(error) => panic!("a gathered result, and not {error:?}"),
    }
}

fn fresh(bench: &Bench, lease: &Lease, draw: u128) -> RunId {
    let at = bench.store.now().expect("the store reads its clock");
    let run = RunId::mint(at, draw).expect("the clock lies inside the id range");
    bench
        .kernel
        .begin_run(lease, run, &[])
        .expect("the run begins");
    run
}

fn turn(
    bench: &Bench,
    lease: &Lease,
    run: RunId,
    evidence: &[Item],
) -> Result<EvidenceTurn, KernelError> {
    let limit = Cost::from_billionths(u64::MAX);
    evidence_turn(&bench.kernel, lease, run, &policy(), OWN, evidence, limit)
}

fn charge(turn: &Result<EvidenceTurn, KernelError>) -> u64 {
    match turn {
        Ok(EvidenceTurn::Model(ModelOutcome::Answered { charge, .. })) => charge.billionths(),
        other => panic!("an answered turn, and not {other:?}"),
    }
}

fn requests(bench: &Bench) -> Vec<TraceEntry> {
    let rows = bench
        .store
        .scan(RecordKind::TraceEntry)
        .expect("the store scans");
    let entries = rows.into_iter().filter_map(|row| match row.into_record() {
        Record::TraceEntry(entry) if entry.kind.as_str() == "request" => Some(entry),
        _ => None,
    });
    let mut entries: Vec<TraceEntry> = entries.collect();
    entries.sort_by_key(|entry| entry.created_at);
    entries
}

#[test]
fn a_rebuild_behind_a_dead_provider_equals_what_the_model_provider_received() {
    let mut bench = bench("replay");
    let own = people()[0].principal().scope();
    let lease = bench.places[0].lease.clone();
    let ask = query("qzvkt", 8, DEADLINE, &["notes"]);
    let one = bench.gather(0, &ask);
    eprintln!("row 1: {}", told(&one));
    assert_eq!(told(&one), "whole [notes:k1@r1,notes:k2@r1] more=false");
    let mut charges = vec![charge(&turn(
        &bench,
        &lease,
        bench.places[0].run,
        &items(&one),
    ))];

    let second = Staging::Record(entry(people()[0], "notes", "k1", "qzvkt uno "));
    bench.remote.lay(&second);
    let run = fresh(&bench, &lease, 0x500);
    let three = bench.retriever.gather(&bench.kernel, &lease, run, &ask);
    eprintln!("row 3: {}", told(&three));
    assert_eq!(told(&three), "whole [notes:k1@r2,notes:k2@r1] more=false");
    charges.push(charge(&turn(&bench, &lease, run, &items(&three))));

    let key = entry(people()[0], "notes", "k1", "").key;
    let source = entry(people()[0], "notes", "k1", "").source;
    bench
        .remote
        .lay(&Staging::Hide(people()[0], source.clone(), key));
    let run = fresh(&bench, &lease, 0x501);
    let hidden = bench.retriever.gather(&bench.kernel, &lease, run, &ask);
    eprintln!("row 4 hidden: {}", told(&hidden));
    assert_eq!(told(&hidden), "whole [notes:k2@r1] more=false");
    bench.remote.lay(&Staging::TakeSource(people()[0], source));
    let run = fresh(&bench, &lease, 0x502);
    let taken = bench.retriever.gather(&bench.kernel, &lease, run, &ask);
    eprintln!("row 4 taken: {}", told(&taken));
    assert_eq!(told(&taken), "partial [] more=false gaps: notes denied");
    charges.push(charge(&turn(&bench, &lease, run, &items(&taken))));

    bench.remote.arm(DIE_AHEAD, BIND, 0);
    let run = fresh(&bench, &lease, 0x503);
    let dead = bench.retriever.gather(&bench.kernel, &lease, run, &ask);
    eprintln!(
        "the provider dies: {} alive={}",
        told(&dead),
        bench.remote.alive()
    );
    let gone = "partial [] more=false gaps: notes unavailable unavailable";
    assert_eq!((told(&dead).as_str(), bench.remote.alive()), (gone, false));

    let received = bench.model.requests();
    for (place, request) in received.iter().enumerate() {
        let data = String::from_utf8_lossy(&request.data);
        eprintln!(
            "model request {place}: data {data:?} marks {:?}",
            request.marks
        );
    }
    let (entries, before) = (requests(&bench), bench.tally.tally());
    assert_eq!((entries.len(), received.len()), (3, 3));
    let data: Vec<&[u8]> = received.iter().map(|request| &request.data[..]).collect();
    let wanted: [&[u8]; 3] = [
        b"own qzown qzvkt one qzvkt two ",
        b"own qzown qzvkt uno qzvkt two ",
        b"own qzown ",
    ];
    assert_eq!(data, wanted);
    let spent = bench.spend(own);
    for (entry, request) in entries.iter().zip(&received) {
        let (began, tally) = (Instant::now(), bench.tally.tally());
        let rebuilt = bench
            .kernel
            .rebuild_prompt(entry.id)
            .expect("the prompt rebuilds");
        let micros = began.elapsed().as_micros();
        let words = bench.tally.tally().since(tally).words();
        eprintln!(
            "rebuild: {micros} us, {} bytes, store {words}",
            rebuilt.bytes().len()
        );
        let sent = [&request.system[..], &request.data[..]].concat();
        assert_eq!(
            rebuilt.bytes(),
            &sent[..],
            "the rebuild equals the bytes received"
        );
        assert_eq!(rebuilt.breakpoint_offsets(), &request.marks[..]);
    }
    let after = bench.tally.tally().since(before);
    assert_eq!(
        (after.commits, after.refused),
        (0, 0),
        "a rebuild commits nothing"
    );
    assert_eq!(
        bench.model.requests().len(),
        3,
        "a rebuild sends no request"
    );
    assert_eq!(bench.spend(own), spent);
    let billed = bench.model.billed();
    eprintln!("charges {charges:?} billed {billed:?} spend {spent:?}");
    assert_eq!(charges, billed);
    assert_eq!(spent, (billed.iter().sum(), 0));
}

#[test]
fn a_find_held_past_the_deadline_drops_the_call_and_the_next_call_is_whole() {
    let bench = bench("late");
    let own = people()[0].principal().scope();
    let lease = bench.places[0].lease.clone();
    let ask = query("qzvkt", 8, DEADLINE, &["notes"]);
    bench.remote.arm(HOLD, FIND, DEADLINE + 50);
    let began = Instant::now();
    let late = bench.gather(0, &ask);
    let waited = began.elapsed().as_millis();
    eprintln!("late: {} in {waited} ms", told(&late));
    assert_eq!(
        told(&late),
        "partial [] more=false gaps: notes unavailable dropped"
    );
    assert!(
        u128::from(DEADLINE) <= waited && waited < u128::from(DEADLINE) + 50,
        "the call ends at its deadline"
    );
    let began = Instant::now();
    let again = bench.gather(0, &ask);
    let micros = began.elapsed().as_micros();
    eprintln!("again: {} in {micros} us", told(&again));
    assert_eq!(told(&again), "whole [notes:k1@r1,notes:k2@r1] more=false");
    let turned = turn(&bench, &lease, bench.places[0].run, &items(&again));
    let billed: u64 = bench.model.billed().iter().sum();
    assert_eq!((charge(&turned), bench.spend(own)), (billed, (billed, 0)));
    let [request] = &bench.model.requests()[..] else {
        panic!("one request at the model provider")
    };
    assert_eq!(request.data, b"own qzown qzvkt one qzvkt two ");
}

fn left(bench: &Bench, lease: &Lease) -> u64 {
    let now = bench.store.now().expect("the store reads its clock");
    lease.expires_at.as_millis().saturating_sub(now.as_millis())
}

fn step(bench: &Bench, millis: u64) {
    let total = bench.skew.fetch_add(millis, Ordering::SeqCst) + millis;
    bench.remote.set(SKEW, total);
}

fn next_holder(name: &str, deadline: u64, standing: u64) -> Result<EvidenceTurn, KernelError> {
    let bench = bench(name);
    let own = people()[0].principal().scope();
    let (old, run) = (bench.places[0].lease.clone(), bench.places[0].run);
    let ask = query("qzvkt", 8, deadline, &["notes"]);
    step(&bench, left(&bench, &old).saturating_sub(standing));
    let first = bench.gather(0, &ask);
    assert_eq!(told(&first), "whole [notes:k1@r1,notes:k2@r1] more=false");
    step(&bench, left(&bench, &old) + 1);
    let began = Instant::now();
    let lease = bench.kernel.claim(bench.places[0].task);
    let lease = lease.expect("the next holder claims behind the term");
    let stale = turn(&bench, &old, run, &items(&first));
    let again = bench.gather(0, &ask);
    eprintln!("{name}: the first holder's turn {stale:?}, its next call {again:?}");
    assert_eq!(again, Err(KernelError::LeaseLost));
    assert!(bench.model.requests().is_empty(), "no request left");
    assert_eq!(bench.spend(own), (0, 0));
    let retriever = Retriever::new(Some(bench.hook.clone()), list());
    let run = fresh(&bench, &lease, 0x510);
    let served = bench.remote.log().len();
    let off = retriever.gather(&bench.kernel, &lease, run, &ask);
    assert_eq!(
        told(&off),
        "partial [] more=false gaps: notes unavailable switched-off"
    );
    assert_eq!(bench.remote.log().len(), served, "no request while off");
    retriever.enable();
    let whole = retriever.gather(&bench.kernel, &lease, run, &ask);
    assert_eq!(told(&whole), "whole [notes:k1@r1,notes:k2@r1] more=false");
    let turned = turn(&bench, &lease, run, &items(&whole));
    let micros = began.elapsed().as_micros();
    let billed: u64 = bench.model.billed().iter().sum();
    eprintln!("{name}: claim to answered turn {micros} us, charge {billed}");
    assert_eq!((charge(&turned), bench.spend(own)), (billed, (billed, 0)));
    let [request] = &bench.model.requests()[..] else {
        panic!("one request at the model provider")
    };
    assert_eq!(request.data, b"own qzown qzvkt one qzvkt two ");
    assert!(bench.task(0).exposed);
    stale
}

#[test]
fn the_next_holder_gathers_again_and_the_first_holder_s_items_reach_no_turn() {
    let expired = next_holder("next", DEADLINE, 30_000);
    assert_eq!(expired, Ok(EvidenceTurn::Expired));
    let due = next_holder("next-due", 10_000, 3_000);
    assert_eq!(due, Err(KernelError::LeaseLost));
}

#[test]
fn a_taking_inside_the_reads_ends_the_call_and_the_next_holder_reads_again() {
    let bench = bench("inside");
    let own = people()[0].principal().scope();
    let ask = query("qzvkt", 8, 10_000, &["notes"]);
    let (old, task) = (bench.places[0].lease.clone(), bench.places[0].task);
    step(&bench, left(&bench, &old).saturating_sub(3_000));
    let (skew, other) = (bench.skew.clone(), bench.other.clone());
    let taken = std::sync::Arc::new(std::sync::Mutex::new(None));
    let slot = taken.clone();
    bench.hook.ahead(1, move || {
        skew.fetch_add(3_001, Ordering::SeqCst);
        *slot.lock().expect("the slot") = other.claim(task).ok();
    });
    let began = Instant::now();
    let cut = bench.gather(0, &ask);
    let micros = began.elapsed().as_micros();
    eprintln!(
        "inside: {cut:?} in {micros} us, exposed {}",
        bench.task(0).exposed
    );
    assert_eq!(cut, Err(KernelError::LeaseLost));
    assert!(bench.task(0).exposed, "the first Read's content was taken");
    let lease = taken.lock().expect("the slot").clone();
    let lease = lease.expect("the other worker claimed inside the call");
    step(&bench, 0);
    let stale = turn(&bench, &old, bench.places[0].run, &[]);
    eprintln!("inside: the first holder's turn with no evidence {stale:?}");
    assert_eq!(stale, Err(KernelError::LeaseLost));
    let at = bench.store.now().expect("the store reads its clock");
    let run = RunId::mint(at, 0x520).expect("the clock lies inside the id range");
    bench
        .other
        .begin_run(&lease, run, &[])
        .expect("the run begins");
    let whole = bench.retriever.gather(&bench.other, &lease, run, &ask);
    eprintln!("inside: the next holder {}", told(&whole));
    assert_eq!(told(&whole), "whole [notes:k1@r1,notes:k2@r1] more=false");
    assert!(bench.model.requests().is_empty());
    assert_eq!(bench.spend(own), (0, 0));
}

#[test]
fn an_earlier_reply_ahead_of_a_read_s_own_is_passed_over_and_the_turn_holds_both_items() {
    let bench = bench("crossed");
    let lease = bench.places[0].lease.clone();
    bench.remote.arm(
        retrieval_socket::served::EARLIER_AHEAD,
        retrieval_port::frames::READ,
        0,
    );
    let crossed = bench.gather(0, &query("qzvkt", 8, DEADLINE, &["notes"]));
    assert_eq!(told(&crossed), "whole [notes:k1@r1,notes:k2@r1] more=false");
    let turned = turn(&bench, &lease, bench.places[0].run, &items(&crossed));
    let billed: u64 = bench.model.billed().iter().sum();
    assert_eq!(charge(&turned), billed);
    let [request] = &bench.model.requests()[..] else {
        panic!("one request at the model provider")
    };
    assert_eq!(request.data, b"own qzown qzvkt one qzvkt two ");
}

#[test]
fn a_reference_only_source_is_found_and_not_read_and_no_blob_holds_its_text() {
    let bench = bench("restricted");
    let own = people()[0].principal().scope();
    let text = "qzvkt reference-zqvxc ";
    let laid = Staging::Record(entry(people()[0], "handoffs", "h1", text));
    bench.remote.lay(&laid);
    let _ = bench.blobs.taken();
    let before = bench.remote.log().len();
    let result = bench.gather(0, &query("qzvkt", 8, DEADLINE, &["handoffs"]));
    eprintln!("restricted: {}", told(&result));
    assert_eq!(
        told(&result),
        "partial [] more=false gaps: handoffs withheld reference-only"
    );
    let served: Vec<u8> = bench.remote.log()[before..]
        .iter()
        .map(|(tag, _)| *tag)
        .collect();
    eprintln!("restricted: the provider served the frames {served:?}");
    assert_eq!(served, [BIND, FIND], "a Bind and a Find, and no Read");
    let puts = bench.blobs.taken();
    eprintln!("restricted: blob puts {puts:?}");
    assert!(puts.iter().all(|put| !put.contains("reference-zqvxc")));
    assert!(bench.model.requests().is_empty());
    assert_eq!(bench.spend(own), (0, 0));
}
