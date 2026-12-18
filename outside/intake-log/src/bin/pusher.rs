//! `pusher LOG SOURCE COUNT synced|unsynced` pushes COUNT deliveries into SOURCE of the log at LOG and prints,
//! behind each push that returned, its number and the position it took on one line.

use std::io::Write;
use std::path::Path;
use std::process::ExitCode;

use intake_log::{Durability, IntakeLog};
use tod_core::ports::intake::Arrival;
use tod_core::records::{DeliveryKey, EventKind, SourceId};

/// The delivery `n` of a pusher: its key holds `n`, and its payload is `n` in decimal repeated to 600 bytes or
/// more, so a frame is longer than one block of a pipe.
#[must_use]
fn numbered(n: u64) -> Arrival {
    let text = format!("{n} ");
    Arrival::new(
        DeliveryKey::new(&format!("pushed-{n}")).expect("a valid key"),
        EventKind::new("pushed").expect("a valid label"),
        Vec::new(),
        text.repeat(600 / text.len() + 1).into_bytes(),
    )
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().collect();
    let [_, log, source, count, mode] = args.as_slice() else {
        eprintln!("usage: pusher LOG SOURCE COUNT synced|unsynced");
        return ExitCode::from(2);
    };
    let durability = match mode.as_str() {
        "synced" => Durability::Synced,
        _ => Durability::Unsynced,
    };
    let log = IntakeLog::open(Path::new(log), durability).expect("the log");
    let source = SourceId::new(source).expect("a valid source");
    let count: u64 = count.parse().expect("a count");
    let mut out = std::io::stdout().lock();
    for n in 1..=count {
        let position = log.push(&source, numbered(n)).expect("push answers");
        writeln!(out, "{n} {}", position.get()).expect("the report");
        out.flush().expect("the report");
    }
    ExitCode::SUCCESS
}
