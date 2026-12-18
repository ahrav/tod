use std::io::{BufRead, BufReader};
use std::process::{Command, Stdio};

use record_log::batch::{WIDTH, batch, keys};
use record_log::clock::system_clock;
use record_log::scratch::Scratch;
use record_log::{Durability, LogStore};
use tod_core::ports::record_store::RecordStore;

const KILLS: u64 = 30;

fn held(store: &LogStore, number: u64) -> usize {
    let found = |key| store.get(key).expect("get answers").is_some();
    keys(number).iter().filter(|key| found(key)).count()
}

/// `kills` returns the total reported batch count across `KILLS` writer kills.
fn kills(mode: &str, durability: Durability) -> u64 {
    let width = usize::try_from(WIDTH).expect("a small count");
    let mut reported = 0;
    for round in 0..KILLS {
        let scratch = Scratch::new("kill");
        let path = scratch.log();
        drop(LogStore::create(&path, system_clock(), durability).expect("a new log"));
        let mut writer = Command::new(env!("CARGO_BIN_EXE_writer"))
            .arg(&path)
            .arg(mode)
            .stdout(Stdio::piped())
            .spawn()
            .expect("the writing process");
        let mut lines = BufReader::new(writer.stdout.take().expect("the writer's output")).lines();
        let wanted = 3 + round * 11 % 60;
        let mut last = None;
        while last.is_none_or(|number| number < wanted) {
            let line = lines
                .next()
                .expect("a line before the kill")
                .expect("a read line");
            last = Some(line.parse::<u64>().expect("a batch's number"));
        }
        writer.kill().expect("the kill");
        writer.wait().expect("the killed process");
        for line in lines.map_while(Result::ok) {
            last = line.parse::<u64>().ok().or(last);
        }
        let last = last.expect("a reported batch");
        reported += last + 1;
        let store =
            LogStore::open(&path, system_clock(), durability).expect("the log after the kill");
        for number in 0..=last {
            assert_eq!(
                held(&store, number),
                width,
                "{mode}: reported batch {number} is whole"
            );
        }
        let next = held(&store, last + 1);
        assert!(
            next == 0 || next == width,
            "{mode}: the batch in flight is whole or absent"
        );
        assert_eq!(
            held(&store, last + 2),
            0,
            "{mode}: no batch behind the one in flight"
        );
        let follow = if next == 0 { last + 1 } else { last + 2 };
        assert_eq!(
            store.commit(batch(follow)),
            Ok(()),
            "{mode}: the log takes a commit after the kill"
        );
        assert_eq!(
            held(&store, follow),
            width,
            "{mode}: the commit after the kill is whole"
        );
    }
    reported
}

#[test]
fn a_killed_writer_leaves_whole_batches() {
    let synced = kills("synced", Durability::Synced);
    let unsynced = kills("unsynced", Durability::Unsynced);
    println!("{KILLS} kills a mode: {synced} batches reported with a sync, {unsynced} without");
}
