use std::path::{Path, PathBuf};
use std::time::Duration;

use model_wire::wire::Outcome;
use retrieval_port::frames::READ;
use retrieval_port::made::identity;
use retrieval_socket::bench::{Bench, rehome};
use retrieval_socket::scene::{entry, query, told};
use retrieval_socket::served::REJECT;
use tod_core::identity::Identity;
use tod_core::ports::retrieval::Staging;
use tod_core::verbs::ModelOutcome;
use tod_kernel::{EvidenceTurn, Gathered, Item};

const DEADLINE: u64 = 200;
const WHOLE: &str = "whole [notes:k1@r1,notes:k2@r1] more=false";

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

fn items(result: &Gathered) -> Vec<Item> {
    match result {
        Gathered::Whole { items, .. } | Gathered::Partial { items, .. } => items.clone(),
    }
}

fn charge(turn: &EvidenceTurn) -> u64 {
    match turn {
        EvidenceTurn::Model(ModelOutcome::Answered { charge, .. }) => charge.billionths(),
        other => panic!("an answered turn, and not {other:?}"),
    }
}

#[test]
fn a_turn_inside_the_deadline_is_handed_each_item_and_the_spend_row_holds_the_bill() {
    let bench = bench("handed");
    let own = people()[0].principal().scope();
    let result = bench.gather(0, &query("qzvkt", 8, DEADLINE, &["notes"]));
    assert_eq!(told(&result), WHOLE);
    let turn = bench
        .turn(0, b"own qzown ", &items(&result.unwrap()))
        .unwrap();
    let [request] = &bench.model.requests()[..] else {
        panic!("one request at the model provider")
    };
    assert_eq!(request.data, b"own qzown qzvkt one qzvkt two ");
    let billed: u64 = bench.model.billed().iter().sum();
    assert_eq!((charge(&turn), bench.spend(own)), (billed, (billed, 0)));
    assert!(bench.task(0).exposed);
}

#[test]
fn a_turn_past_the_deadline_expires_with_no_request_and_no_charge_and_exposed_stands() {
    let bench = bench("expired");
    let own = people()[0].principal().scope();
    let result = bench.gather(0, &query("qzvkt", 8, DEADLINE, &["notes"]));
    assert_eq!(told(&result), WHOLE);
    std::thread::sleep(Duration::from_millis(DEADLINE + 5));
    let turn = bench.turn(0, b"own qzown ", &items(&result.unwrap()));
    assert_eq!(turn, Ok(EvidenceTurn::Expired));
    assert!(bench.model.requests().is_empty() && bench.model.billed().is_empty());
    assert_eq!(bench.spend(own), (0, 0));
    assert!(bench.task(0).exposed, "the content was read");
}

#[test]
fn the_switch_off_inside_a_read_leaves_exposed_as_the_reads_before_it_set_it() {
    for (read, exposed) in [(0, false), (1, true)] {
        let bench = bench(&format!("off{read}"));
        let retriever = bench.retriever.clone();
        bench.hook.ahead(read, move || retriever.disable());
        let result = bench.gather(0, &query("qzvkt", 8, DEADLINE, &["notes"]));
        let told = told(&result);
        assert_eq!(
            told,
            "partial [] more=false gaps: notes unavailable switched-off"
        );
        let log = bench.remote.log();
        let served = log.iter().filter(|(tag, _)| *tag == READ);
        assert_eq!(served.count(), read + 1, "the provider served each Read");
        assert_eq!(bench.task(0).exposed, exposed, "the switch at Read {read}");
    }
}

#[test]
fn a_rejected_read_leaves_the_gap_rejected_and_the_other_key_s_item() {
    let bench = bench("rejected");
    bench.remote.arm(REJECT, READ, 0);
    let result = bench.gather(0, &query("qzvkt", 8, DEADLINE, &["notes"]));
    assert_eq!(
        told(&result),
        "partial [notes:k2@r1] more=false gaps: notes rejected"
    );
    let turn = bench
        .turn(0, b"own qzown ", &items(&result.unwrap()))
        .unwrap();
    let [request] = &bench.model.requests()[..] else {
        panic!("one request at the model provider")
    };
    assert_eq!(request.data, b"own qzown qzvkt two ");
    assert_eq!(charge(&turn), bench.model.billed().iter().sum::<u64>());
}

#[test]
fn a_fault_behind_evidence_charges_the_hold_and_a_quote_over_the_limit_charges_nothing() {
    let bench = bench("faulted");
    let own = people()[0].principal().scope();
    let result = bench.gather(0, &query("qzvkt", 8, DEADLINE, &["notes"]));
    let evidence = items(&result.unwrap());
    let over = bench.turn_within(0, b"own qzown ", &evidence, 1);
    assert_eq!(over, Ok(EvidenceTurn::Model(ModelOutcome::OverLimit)));
    assert!(
        bench.model.requests().is_empty(),
        "no request behind the limit"
    );
    assert_eq!(bench.spend(own), (0, 0));
    bench.model.next(Outcome::Status(500));
    let turn = bench.turn(0, b"own qzown ", &evidence).unwrap();
    let EvidenceTurn::Model(ModelOutcome::Faulted { charge, .. }) = turn else {
        panic!("a faulted turn, and not {turn:?}")
    };
    let billed: u64 = bench.model.billed().iter().sum();
    assert!(charge.billionths() > billed, "the hold above the bill");
    assert_eq!(bench.spend(own), (charge.billionths(), 0));
}

/// When `rehome` moves the task after `gather` returns, `turn` sends the original principal's retrieved items to
/// the model and charges the sibling's scope.
#[test]
fn an_identity_moved_between_the_call_s_return_and_the_turn_reaches_the_model() {
    let bench = bench("moved");
    let [own, sibling] = people().map(|identity| identity.principal().scope());
    let result = bench.gather(0, &query("qzvkt", 8, DEADLINE, &["notes"]));
    assert_eq!(told(&result), WHOLE);
    rehome(&*bench.store, bench.places[0].task, sibling);
    let turn = bench
        .turn(0, b"own qzown ", &items(&result.unwrap()))
        .unwrap();
    let [request] = &bench.model.requests()[..] else {
        panic!("one request at the model provider")
    };
    assert_eq!(request.data, b"own qzown qzvkt one qzvkt two ");
    let billed = charge(&turn);
    assert_eq!(
        (bench.spend(own), bench.spend(sibling)),
        ((0, 0), (billed, 0))
    );
}
