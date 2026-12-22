use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Barrier, mpsc};
use std::time::{Duration, Instant};

use retrieval_port::adapter::Wired;
use retrieval_port::flaw::Flaw;
use retrieval_port::frames::BIND;
use retrieval_port::seeded::principals;
use retrieval_socket::desk::{Desk, list, wall};
use retrieval_socket::link::Sending;
use retrieval_socket::relay::{DEAF, Knob, Relay};
use retrieval_socket::remote::Remote;
use retrieval_socket::routed::Routed;
use retrieval_socket::scene::{entry, query, told};
use retrieval_socket::served::{HOLD, SILENT};
use tod_core::ports::record_store::RecordStore;
use tod_core::ports::retrieval::{Retrieval, Staging};
use tod_kernel::Retriever;
use tod_store_sqlite::SqliteStore;

fn threads() -> usize {
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let line = status
        .lines()
        .find_map(|line| line.strip_prefix("Threads:"));
    line.and_then(|count| count.trim().parse().ok())
        .unwrap_or(0)
}

type Row = (u64, usize, String, u128, usize);

fn main() {
    let mut args = std::env::args().skip(1);
    let dir = PathBuf::from(args.next().expect("a directory for the play"));
    let mut number = |default: u64| args.next().and_then(|n| n.parse().ok()).unwrap_or(default);
    let (deadline, rounds, form, lay) = (number(20), number(400), number(0), number(0));
    let margin = number(25);
    let near = number(u64::MAX);
    let deadlines = [deadline, number(deadline)];
    let sending = [Sending::ByDeadline, Sending::Unbounded][usize::from(form == 1)];
    std::fs::create_dir_all(&dir).expect("the play's directory");
    let program = std::env::current_exe().expect("the program's path");
    let remote = Remote::start(&program.with_file_name("provider"), &dir);
    let relay = Relay::start(&program.with_file_name("relay"), &dir);
    let path = if lay == 1 {
        relay.path.clone()
    } else {
        remote.data()
    };
    let mut routed = Routed::new(path, Arc::new(wall));
    routed.sending = sending;
    let port: Arc<dyn Retrieval> = Arc::new(Wired::new(routed, Flaw::None));
    let people = [(principals()[0], "a"), (principals()[2], "b")];
    let asked = query("qzvkt", 8, deadline, &["notes"]);
    let mut desks = Vec::new();
    for (place, (identity, letter)) in people.iter().enumerate() {
        for number in 1..=2 {
            let key = format!("{letter}{number}");
            remote.lay(&Staging::Record(entry(
                *identity,
                "notes",
                &key,
                "qzvkt text",
            )));
        }
        let store = SqliteStore::create(&dir.join(format!("store{place}")), Arc::new(wall));
        let store: Arc<dyn RecordStore> = Arc::new(store.expect("the directory takes a store"));
        let retriever = Retriever::new(Some(port.clone()), list());
        retriever.enable();
        let mut desk = Desk::new(Some(store), &[*identity], 7 + place as u64);
        println!(
            "alone\t{place}\t{}",
            told(&desk.gather(&retriever, 0, &asked))
        );
        desks.push((desk, retriever));
    }
    match lay {
        1 => relay.arm(DEAF, 0, 0),
        2 => (0..rounds * 3).for_each(|_| {
            remote.arm(HOLD, 0, 3);
            (0..2).for_each(|_| remote.arm(0, 0, 0));
        }),
        3 => (0..rounds * 2).for_each(|_| remote.arm(SILENT, BIND, 0)),
        _ => {}
    }
    let barrier = Arc::new(Barrier::new(desks.len()));
    let (row, rows) = mpsc::channel::<Row>();
    for (place, (mut desk, retriever)) in desks.into_iter().enumerate() {
        let (barrier, row) = (barrier.clone(), row.clone());
        let asked = query("qzvkt", 8, deadlines[place], &["notes"]);
        std::thread::spawn(move || {
            for round in 0..rounds {
                barrier.wait();
                let began = Instant::now();
                let result = desk.gather(&retriever, 0, &asked);
                let micros = began.elapsed().as_micros();
                if row
                    .send((round, place, told(&result), micros, threads()))
                    .is_err()
                {
                    return;
                }
            }
        });
    }
    drop(row);
    println!("round\tthread\tms\tthreads\tresult\tdeadlines {deadlines:?} form {form} lay {lay}");
    let bound = Duration::from_millis(deadline.max(deadlines[1]) + 3_000);
    let limits = deadlines.map(|deadline| (deadline + margin) as f64);
    let mut last: [String; 2] = Default::default();
    let mut counts: [BTreeMap<String, u64>; 2] = Default::default();
    let (mut late, mut longest, mut heard) = ([0_u64; 2], [0.0_f64; 2], false);
    let (mut most, mut shown) = (0, 0);
    loop {
        match rows.recv_timeout(bound) {
            Ok((round, place, told, micros, count)) => {
                let ms = micros as f64 / 1000.0;
                late[place] += u64::from(ms > limits[place]);
                longest[place] = longest[place].max(ms);
                most = most.max(count);
                *counts[place].entry(told.clone()).or_default() += 1;
                let slow = ms > limits[place] && shown < 40;
                let close = round.abs_diff(near) <= 4;
                if round < 2 || told != last[place] || slow || close {
                    shown += u64::from(slow);
                    println!("{round}\t{place}\t{ms:.1}\t{count}\t{told}");
                }
                last[place] = told;
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
            Err(mpsc::RecvTimeoutError::Timeout) if !heard => {
                heard = true;
                let (waited, count) = (bound.as_millis(), threads());
                println!("no return in {waited} ms; threads {count}; the relay reads again");
                Knob::open(&dir).hear();
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {
                let waited = bound.as_millis();
                println!("no return in {waited} ms behind the relay's reading again");
                break;
            }
        }
    }
    for place in 0..2 {
        println!(
            "thread {place}\tpast the deadline and {margin} ms: {}\tlongest ms {:.1}",
            late[place], longest[place]
        );
        for (told, count) in &counts[place] {
            println!("\t{count}\t{told}");
        }
    }
    let (count, requests) = (threads(), remote.log().len());
    println!(
        "most threads {most}\tthreads at the end {count}\trequests at the provider {requests}"
    );
}
