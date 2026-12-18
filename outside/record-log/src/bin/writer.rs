//! `writer <log> <synced|unsynced>` exits with status 1 on a commit error. It prints a batch's number on a line
//! of its own once the batch's commit returned `Ok`.

use std::io::{self, Write};
use std::path::PathBuf;
use std::{env, process};

use record_log::batch::batch;
use record_log::clock::system_clock;
use record_log::{Durability, LogStore};
use tod_core::ports::record_store::RecordStore;

fn main() {
    let mut words = env::args().skip(1);
    let path = PathBuf::from(words.next().expect("the log's path"));
    let durability = match words.next().as_deref() {
        Some("synced") => Durability::Synced,
        Some("unsynced") => Durability::Unsynced,
        other => panic!("synced or unsynced, not {other:?}"),
    };
    let store = LogStore::open(&path, system_clock(), durability).expect("the log");
    let mut out = io::stdout().lock();
    for number in 0.. {
        if store.commit(batch(number)) != Ok(()) {
            process::exit(1);
        }
        writeln!(out, "{number}").expect("a line on the output");
        out.flush().expect("the output's flush");
    }
}
