use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Barrier};
use std::time::Instant;

use retrieval_port::adapter::Wired;
use retrieval_port::flaw::Flaw;
use retrieval_port::frames::FIND;
use retrieval_port::seeded::principals;
use retrieval_socket::counted::Counted;
use retrieval_socket::desk::{Desk, list, wall};
use retrieval_socket::link::{Mend, Socket, Wait};
use retrieval_socket::remote::Remote;
use retrieval_socket::routed::Routed;
use retrieval_socket::scene::{entry, query, told};
use retrieval_socket::served::SILENT;
use retrieval_socket::spy::Spy;
use retrieval_socket::turn::Turns;
use tod_core::ports::record_store::RecordStore;
use tod_core::ports::retrieval::{Retrieval, Staging};
use tod_kernel::Retriever;
use tod_store_sqlite::SqliteStore;

fn main() {
    let mut args = std::env::args().skip(1);
    let dir = PathBuf::from(args.next().expect("a directory for the run"));
    let mode = args.next().unwrap_or_else(|| "shared".to_owned());
    let mut number = |default: u64| args.next().and_then(|n| n.parse().ok()).unwrap_or(default);
    let (deadline, calls, silent) = (number(100), number(200), number(0));
    std::fs::create_dir_all(&dir).expect("the run's directory");
    let program = std::env::current_exe().expect("the program's path");
    let remote = Remote::start(&program.with_file_name("provider"), &dir);
    let socket = Socket::new(remote.data(), Arc::new(wall), Wait::Clock, Mend::Fresh);
    let mut counted = None;
    let port: Arc<dyn Retrieval> = match mode.as_str() {
        "counted" => {
            let wired = Arc::new(Wired::new(Counted::new(socket), Flaw::None));
            counted = Some(wired.clone());
            wired
        }
        "turns" => Arc::new(Turns::new(Wired::new(socket, Flaw::None))),
        "routed" => {
            let routed = Routed::new(remote.data(), Arc::new(wall));
            Arc::new(Wired::new(routed, Flaw::None))
        }
        "spied" => {
            let routed = Routed::new(remote.data(), Arc::new(wall));
            Arc::new(Spy(Wired::new(routed, Flaw::None)))
        }
        _ => Arc::new(Wired::new(socket, Flaw::None)),
    };
    let people = [(principals()[0], "a"), (principals()[2], "b")];
    let mut desks = Vec::new();
    for (place, (identity, letter)) in people.iter().enumerate() {
        for number in 1..=2 {
            let made = entry(
                *identity,
                "notes",
                &format!("{letter}{number}"),
                "qzvkt text",
            );
            remote.lay(&Staging::Record(made));
        }
        let store = SqliteStore::create(&dir.join(format!("store{place}")), Arc::new(wall));
        let store: Arc<dyn RecordStore> = Arc::new(store.expect("the directory takes a store"));
        let retriever = Retriever::new(Some(port.clone()), list());
        retriever.enable();
        desks.push((
            Desk::new(Some(store), &[*identity], 7 + place as u64),
            retriever,
        ));
    }
    let asked = query("qzvkt", 8, deadline, &["notes"]);
    for (desk, retriever) in &mut desks {
        println!("alone\t{}", told(&desk.gather(retriever, 0, &asked)));
    }
    for _ in 0..silent {
        remote.arm(SILENT, FIND, 0);
    }
    let (barrier, began) = (Barrier::new(desks.len()), Instant::now());
    let rows: Vec<Vec<(String, u128)>> = std::thread::scope(|scope| {
        let threads = desks.iter_mut().map(|(desk, retriever)| {
            let (barrier, asked) = (&barrier, &asked);
            scope.spawn(move || {
                barrier.wait();
                let timed = |_| {
                    let began = Instant::now();
                    let result = desk.gather(retriever, 0, asked);
                    (told(&result), began.elapsed().as_micros())
                };
                (0..calls).map(timed).collect()
            })
        });
        let threads: Vec<_> = threads.collect();
        let joined = threads.into_iter().map(|thread| thread.join());
        joined.map(|row| row.expect("the thread ends")).collect()
    });
    let took = began.elapsed().as_millis();
    for (place, row) in rows.iter().enumerate() {
        let mut counts: BTreeMap<&str, u64> = BTreeMap::new();
        for (text, _) in row {
            *counts.entry(text).or_default() += 1;
        }
        let mut times: Vec<u128> = row.iter().map(|(_, micros)| *micros).collect();
        times.sort_unstable();
        let past = times
            .iter()
            .filter(|micros| **micros > u128::from(deadline) * 1_000);
        println!(
            "thread {place}\tcalls {}\tmedian us {}\tlongest us {}\tpast the deadline {}",
            row.len(),
            times[times.len() / 2],
            times[times.len() - 1],
            past.count()
        );
        for (text, count) in counts {
            println!("\t{count}\t{text}");
        }
        let odd = row
            .iter()
            .enumerate()
            .filter(|(_, (text, _))| !text.starts_with("whole"));
        let odd: Vec<String> = odd
            .take(12)
            .map(|(call, (_, micros))| format!("call {call} at {micros} us"))
            .collect();
        println!("\tnot whole: {}", odd.join(", "));
    }
    let requests = remote.log().len();
    let other = counted.map_or(0, |wired| wired.transport.other.load(Ordering::SeqCst));
    println!(
        "mode {mode}\tdeadline {deadline}\twall ms {took}\trequests at the provider {requests}\tframes read that named another call {other}"
    );
}
