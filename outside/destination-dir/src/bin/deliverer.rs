//! `deliverer <root> <full|none> <first>` delivers the numbered records from `first` on through one handle and
//! prints each number once its receipt returned, until it is killed.

use std::io::Write;
use std::path::PathBuf;

use destination_dir::sequence::numbered;
use destination_dir::{DirDestination, Durability};
use tod_core::ports::destination::Destination;

fn main() {
    let mut arguments = std::env::args().skip(1);
    let root = PathBuf::from(arguments.next().expect("the directory"));
    let durability = match arguments.next().as_deref() {
        Some("full") => Durability::Full,
        Some("none") => Durability::None,
        other => panic!("full or none, not {other:?}"),
    };
    let first: u64 = arguments
        .next()
        .expect("the first number")
        .parse()
        .expect("a number");
    let handle = DirDestination::open(&root, durability).expect("the directory opens");
    let mut out = std::io::stdout().lock();
    for n in first..=u64::MAX {
        let (record, payload) = numbered(n);
        handle.deliver(&record, &payload).expect("deliver answers");
        writeln!(out, "{n}").expect("the number is written");
        out.flush().expect("the number leaves the process");
    }
}
