//! A pushing process is killed at a drawn push. Every push it reported stands in the log at the position it
//! reported, and the log opens and takes further pushes.

use std::io::{BufRead, BufReader};
use std::process::{Command, Stdio};

use intake_log::scratch::Scratch;
use intake_log::sequence::Rng;
use intake_log::{Durability, IntakeLog};
use tod_core::ports::intake::Intake;
use tod_core::records::{Position, SourceId};

fn killed_at(mode: &str, durability: Durability, round: u64, rng: &mut Rng) {
    let scratch = Scratch::new("kill");
    let path = scratch.log();
    let source = SourceId::new("killed").expect("a valid source");
    drop(IntakeLog::create(&path, 0, durability).expect("a new log"));
    let mut child = Command::new(env!("CARGO_BIN_EXE_pusher"))
        .arg(&path)
        .args(["killed", "100000", mode])
        .stdout(Stdio::piped())
        .spawn()
        .expect("the pusher starts");
    let stop = 1 + rng.below(400);
    let mut reported = Vec::new();
    let lines = BufReader::new(child.stdout.take().expect("the pusher's reports")).lines();
    for line in lines {
        let line = line.expect("a report");
        let mut words = line.split(' ');
        let number: u64 = words.next().and_then(|n| n.parse().ok()).expect("a number");
        let position: u64 = words
            .next()
            .and_then(|n| n.parse().ok())
            .expect("a position");
        reported.push((number, position));
        if number == stop {
            break;
        }
    }
    child.kill().expect("the pusher is killed");
    child.wait().expect("the pusher ends");
    assert_eq!(
        reported.len() as u64,
        stop,
        "round {round}: the pusher reported {stop} pushes"
    );

    let log = IntakeLog::open(&path, durability).expect("the log opens behind a killed pusher");
    let batch = log
        .read(&source, Position::START, usize::MAX)
        .expect("read answers");
    let held = batch.arrivals();
    assert!(
        held.len() as u64 >= stop,
        "round {round}: every reported push stands"
    );
    for (number, position) in &reported {
        let arrival = &held[usize::try_from(*position).expect("a position") - 1];
        assert_eq!(
            arrival.key().as_str(),
            format!("pushed-{number}"),
            "round {round}: the push {number} stands at the position it reported"
        );
        let text = format!("{number} ");
        assert_eq!(
            arrival.payload(),
            text.repeat(600 / text.len() + 1).as_bytes(),
            "round {round}: the push {number} stands whole"
        );
    }
    let last = log.last(&source).expect("last answers");
    assert_eq!(
        last.get(),
        held.len() as u64,
        "round {round}: the positions have no gap"
    );
    let next = log
        .push(&source, held[0].clone())
        .expect("a push behind the kill");
    assert_eq!(
        next.get(),
        last.get() + 1,
        "round {round}: a further push takes the next position"
    );
}

#[test]
fn every_reported_push_survives_a_kill_of_the_pusher() {
    let mut rng = Rng::new(0x6b69_6c6c);
    for round in 1..=15 {
        killed_at("unsynced", Durability::Unsynced, round, &mut rng);
    }
    for round in 16..=30 {
        killed_at("synced", Durability::Synced, round, &mut rng);
    }
}
