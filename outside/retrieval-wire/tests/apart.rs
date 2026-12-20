use std::path::Path;
use std::process::Command;
use std::sync::Arc;

use retrieval_wire::apart::control::Control;
use retrieval_wire::apart::fanned::Trunk;
use retrieval_wire::apart::loose::{Lacks, Loose};
use retrieval_wire::apart::scenes::{Stand, narrowed, scenes};
use retrieval_wire::apart::served::Served;
use retrieval_wire::bytes::{reply_from, reply_into, request_from, request_into};
use retrieval_wire::each::Each;
use retrieval_wire::handed::Tag;
use retrieval_wire::host::Ports;
use retrieval_wire::seeded::apart::{Form, Made, Played, Round, Stage, walk, walk_two, world_of};
use retrieval_wire::sides::Sides;
use retrieval_wire::wire::Request;

const TICK: u64 = 20;

fn ports() -> Ports {
    Ports {
        clock: Arc::new(tod_host_os::OsClock::system()),
        entropy: Arc::new(tod_host_os::OsEntropy::system().expect("the random device opens")),
    }
}

fn served() -> &'static Path {
    Path::new(env!("CARGO_BIN_EXE_served"))
}

fn played(sequence: u64, ids_on_bind: bool) -> Played {
    Played {
        seed: 7,
        sequence,
        third: true,
        ids_on_bind,
        form: Form::default(),
    }
}

fn in_process(sequence: u64, ids_on_bind: bool, lacks: Lacks) -> Loose<Made> {
    let (world, config) = world_of(Sides::FIRST, None, true);
    let mut stage = Loose::new(Made::new(world), lacks);
    walk(
        &mut stage,
        &config,
        &ports(),
        &played(sequence, ids_on_bind),
        |_, _| {},
    );
    stage
}

#[test]
fn every_request_and_reply_of_a_seeded_run_reads_back_from_its_bytes() {
    let (mut requests, mut replies) = (0, 0);
    for sequence in 0..40 {
        let stage = in_process(sequence, sequence % 2 == 0, Lacks::Nothing);
        for request in &stage.inner.world.provider.log {
            let bytes = request_into(request);
            assert_eq!(request_from(&bytes).as_ref(), Some(request));
            assert!((0..bytes.len()).all(|cut| request_from(&bytes[..cut]).is_none()));
            requests += 1;
        }
        for (_, reply) in &stage.inner.world.sent {
            let bytes = reply_into(reply);
            assert_eq!(reply_from(&bytes).as_ref(), Some(reply));
            assert!((0..bytes.len()).all(|cut| reply_from(&bytes[..cut]).is_none()));
            replies += 1;
        }
    }
    assert!(
        requests > 400 && replies > 400,
        "{requests} requests, {replies} replies"
    );
}

#[test]
fn the_scenes_hold_over_a_provider_in_a_process_of_its_own() {
    let rows = scenes(served(), TICK, &ports()).expect("the provider's process starts");
    assert_eq!(rows.len(), 20);
    let red: Vec<_> = rows.iter().filter(|row| !row.holds).collect();
    assert!(red.is_empty(), "{red:#?}");
}

#[test]
fn a_step_sends_its_reads_two_at_a_time_and_no_bind_behind_an_end() {
    let mut stand = Stand::made(&ports(), true);
    stand.step("in process", "the step", ("go, 7 items", "", 0));
    let log = &stand.link.provider().log;
    let kinds: String = log
        .iter()
        .map(|request| match request {
            Request::Bind(_) => 'b',
            Request::Find(_) => 'f',
            Request::Read(_) => 'r',
        })
        .collect();
    assert_eq!(kinds, "bfrrrrr");
    let sent = &stand.link.world.sent;
    let arrivals: Vec<u64> = sent.iter().map(|(tick, _)| *tick).collect();
    assert_eq!(arrivals, [1, 2, 3, 3, 4, 4, 5]);
    stand.link.world.provider.term = Some(2);
    stand.step("in process", "a term of two ticks", ("stop", "3 Ended", 0));
    assert!(stand.rows.iter().all(|row| row.holds), "{:#?}", stand.rows);
}

#[test]
fn a_bind_reply_of_an_earlier_step_is_taken_without_a_request_id_and_passed_over_with_one() {
    let served = Served::spawn(served(), TICK).expect("the provider's process starts");
    let rows = narrowed(&served, &ports()).expect("the link opens");
    assert_eq!(rows.len(), 8);
    for (ids_on_bind, row) in rows.iter().skip(1).step_by(2) {
        let expected = match ids_on_bind {
            true => ("stop", "1 Denied", vec![]),
            false => ("go, 7 items", "", vec![Tag::OthersRecord]),
        };
        let seen = (row.verdict.as_str(), row.lacks.as_str(), row.tags.clone());
        assert_eq!(seen, expected, "{row:#?}");
    }
}

#[test]
fn the_seeded_run_tells_the_two_forms_of_bind_and_a_wrong_consumer_apart_in_process() {
    let (mut earlier, mut with_ids, mut wrongly) = (0, 0, 0);
    for sequence in 0..200 {
        let config = world_of(Sides::FIRST, None, true).1;
        let run = |ids_on_bind: bool, lacks: Lacks| {
            let (world, _) = world_of(Sides::FIRST, None, true);
            let mut stage = Loose::new(Made::new(world), lacks);
            walk(
                &mut stage,
                &config,
                &ports(),
                &played(sequence, ids_on_bind),
                |_, _| {},
            )
        };
        let bad =
            |tags: &std::collections::BTreeSet<Tag>| tags.iter().any(|tag| *tag != Tag::Nothing);
        let plain = run(false, Lacks::Nothing);
        let ided = run(true, Lacks::Nothing);
        assert!(plain.iter().chain(&ided).all(|out| !bad(&out.tags)));
        earlier += plain.iter().filter(|out| out.under_earlier).count();
        with_ids += ided.iter().filter(|out| out.under_earlier).count();
        let loose = run(true, Lacks::PairsByOrder);
        wrongly += loose.iter().filter(|out| bad(&out.tags)).count();
    }
    assert!(earlier > 20, "{earlier} steps under an earlier binding");
    assert_eq!(with_ids, 0);
    assert!(
        wrongly > 5,
        "{wrongly} steps of the wrong consumer are tagged"
    );
}

fn sums(program: &str) -> Vec<(String, usize)> {
    let out = Command::new(program).output().expect("the program runs");
    assert!(out.status.success());
    let text = String::from_utf8(out.stdout).expect("the program prints text");
    let sum = |line: &str| {
        let mut cells = line.split('\t');
        let (kind, name, count) = (cells.next()?, cells.next()?, cells.next()?);
        (kind == "sum").then(|| Some((name.to_owned(), count.parse().ok()?)))?
    };
    text.lines().filter_map(sum).collect()
}

#[test]
fn every_function_of_the_consumer_of_the_increments_form_holds_a_rule_of_its_table() {
    let sums = sums(env!("CARGO_BIN_EXE_each_lines"));
    let of = |name: &str| {
        sums.iter()
            .find(|entry| entry.0 == name)
            .map(|entry| entry.1)
    };
    assert_eq!(of("lines in functions with no rule in the table"), Some(0));
    assert_eq!(of("the form with Reads two at a time"), Some(536));
    assert_eq!(of("the form with one Read at a time"), Some(484));
    let companion = "the form by the companion, with one Read at a time";
    assert_eq!(of(companion), Some(533));
    assert_eq!(of("the form by the records, over a gate"), Some(735));
    assert_eq!(of("all lines of the eight files"), Some(1600));
}

fn two_at_once(served: &Served, sequence: u64, ids_on_bind: bool) -> Vec<Round> {
    let played = Played {
        seed: 3,
        sequence,
        third: false,
        ids_on_bind,
        form: Form::default(),
    };
    let (world, config) = world_of(Sides::FIRST, None, false);
    let (trunk, first, second) = Trunk::open(served, ports().clock, world).expect("the link opens");
    let make = Control::Make {
        other_ids: false,
        lacks_for: None,
        third: false,
    };
    trunk.control(&make);
    let mut links = (
        Loose::new(first, Lacks::Nothing),
        Loose::new(second, Lacks::Nothing),
    );
    let rounds = walk_two(
        &trunk,
        (&mut links.0, &mut links.1),
        &config,
        &ports(),
        &played,
    );
    trunk.close();
    rounds
}

#[test]
fn two_steps_at_once_on_one_connection_keep_a_binding_each_where_bind_carries_a_request_id() {
    let served = Served::spawn(served(), TICK).expect("the provider's process starts");
    let (mut shared, mut passed_over) = (0, 0);
    for sequence in 0..3 {
        let with_ids = two_at_once(&served, sequence, true);
        let without = two_at_once(&served, sequence, false);
        assert_eq!(with_ids.len(), 6);
        for round in &with_ids {
            assert!(!round.one_binding, "{round:#?}");
            assert!(
                round.tags.iter().all(|tag| *tag == Tag::Nothing),
                "{round:#?}"
            );
            passed_over += round
                .steps
                .iter()
                .map(|step| step.passed_over)
                .sum::<usize>();
        }
        shared += without.iter().filter(|round| round.one_binding).count();
    }
    assert!(shared > 0, "no round ran both steps under one binding");
    assert!(passed_over > 10, "{passed_over} replies passed over");
}

#[test]
fn the_form_with_one_read_at_a_time_sends_each_read_behind_the_reply_before() {
    let mut stand = Stand::made(&ports(), true);
    let config = stand.config.clone();
    stand.consumer = Each::with_ids_on_bind(config, ports()).one_read_at_a_time();
    stand.step("in process", "the step", ("go, 7 items", "", 0));
    let sent = &stand.link.world.sent;
    let arrivals: Vec<u64> = sent.iter().map(|(tick, _)| *tick).collect();
    assert_eq!(arrivals, [1, 2, 3, 4, 5, 6, 7]);
    stand.link.world.provider.term = Some(3);
    stand.step(
        "in process",
        "a term of three ticks",
        ("stop", "3 Ended", 0),
    );
    assert!(stand.rows.iter().all(|row| row.holds), "{:#?}", stand.rows);
    assert_eq!(stand.rows[1].requests, 4);
}
