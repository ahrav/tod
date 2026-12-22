use std::collections::{BTreeMap, HashMap};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Barrier, Mutex, PoisonError, mpsc};
use std::thread::ThreadId;
use std::time::{Duration, Instant};

use retrieval_port::adapter::Wired;
use retrieval_port::flaw::Flaw;
use retrieval_port::made::identity;
use retrieval_socket::desk::{Desk, list, wall};
use retrieval_socket::link::Sending;
use retrieval_socket::relay::{DEAF, DEAF_ALL, Knob, Relay};
use retrieval_socket::remote::Remote;
use retrieval_socket::routed::Routed;
use retrieval_socket::scene::{entry, query, told};
use retrieval_socket::served::HOLD;
use tod_core::ports::record_store::RecordStore;
use tod_core::ports::retrieval::{
    BindAnswer, BindRequest, Call, FindAnswer, FindRequest, ReadAnswer, ReadRequest, Reply,
    Retrieval, Staging,
};
use tod_kernel::Retriever;
use tod_store_sqlite::SqliteStore;

const LETTERS: [&str; 4] = ["a", "b", "c", "d"];

fn threads() -> usize {
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let line = status
        .lines()
        .find_map(|line| line.strip_prefix("Threads:"));
    line.and_then(|count| count.trim().parse().ok())
        .unwrap_or(0)
}

type Row = (u64, usize, String, u128, usize, u64);

/// `past` tracks each thread's maximum port-call overrun in milliseconds. `taken()` resets that thread's maximum.
struct Timed {
    inner: Arc<dyn Retrieval>,
    past: Mutex<HashMap<ThreadId, u64>>,
}

impl Timed {
    fn noted<T>(&self, call: Call, reply: impl FnOnce() -> T) -> T {
        let began = wall().as_millis();
        let reply = reply();
        let from = began.max(call.deadline.as_millis());
        let own = wall().as_millis().saturating_sub(from);
        let mut past = self.past.lock().unwrap_or_else(PoisonError::into_inner);
        let greatest = past.entry(std::thread::current().id()).or_default();
        *greatest = (*greatest).max(own);
        reply
    }

    fn taken(&self) -> u64 {
        let mut past = self.past.lock().unwrap_or_else(PoisonError::into_inner);
        past.remove(&std::thread::current().id()).unwrap_or(0)
    }
}

impl Retrieval for Timed {
    fn bind(&self, request: &BindRequest) -> Reply<BindAnswer> {
        self.noted(request.call, || self.inner.bind(request))
    }

    fn find(&self, request: &FindRequest) -> Reply<FindAnswer> {
        self.noted(request.call, || self.inner.find(request))
    }

    fn read(&self, request: &ReadRequest) -> Reply<ReadAnswer> {
        self.noted(request.call, || self.inner.read(request))
    }
}

fn main() {
    let mut args = std::env::args().skip(1);
    let dir = PathBuf::from(args.next().expect("a directory for the play"));
    let mut number = |default: u64| args.next().and_then(|n| n.parse().ok()).unwrap_or(default);
    let (deadline, rounds, form, lay) = (number(20), number(400), number(0), number(0));
    let (margin, count) = (number(25), number(3) as usize);
    assert!(
        (1..=LETTERS.len()).contains(&count),
        "one to four calls at once"
    );
    let sending = [Sending::ByDeadline, Sending::Unbounded][usize::from(form == 1)];
    let connecting = [Sending::ByDeadline, Sending::Unbounded][usize::from(form == 2)];
    std::fs::create_dir_all(&dir).expect("the play's directory");
    let program = std::env::current_exe().expect("the program's path");
    let remote = Remote::start(&program.with_file_name("provider"), &dir);
    let relay = Relay::start(&program.with_file_name("relay"), &dir);
    let stalled = dir.join("stalled.sock");
    let listener = UnixListener::bind(&stalled).expect("the stalled socket binds");
    let (idle, full) = (
        Arc::new(Mutex::new(Vec::new())),
        Arc::new(AtomicBool::new(false)),
    );
    if lay == 5 {
        let (held, stop, path) = (idle.clone(), full.clone(), stalled.clone());
        std::thread::spawn(move || {
            while !stop.load(Ordering::SeqCst) {
                let Ok(stream) = UnixStream::connect(&path) else {
                    return;
                };
                held.lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .push(stream);
            }
        });
        let mut queued = 0;
        for _ in 0..100 {
            std::thread::sleep(Duration::from_millis(100));
            let now = idle.lock().unwrap_or_else(PoisonError::into_inner).len();
            if now == queued && now > 4_096 {
                break;
            }
            queued = now;
        }
        full.store(true, Ordering::SeqCst);
        println!("connections that the listener queued and did not accept\t{queued}");
    }
    let path = if lay == 5 {
        stalled
    } else if lay == 1 || lay == 4 {
        relay.path.clone()
    } else {
        remote.data()
    };
    let mut routed = Routed::new(path, Arc::new(wall));
    routed.sending = sending;
    routed.connecting = connecting;
    let timed = Arc::new(Timed {
        inner: Arc::new(Wired::new(routed, Flaw::None)),
        past: Mutex::default(),
    });
    let port: Arc<dyn Retrieval> = timed.clone();
    let workspace = 0x00a1_0000_0000_0000_0000_0000_0000_00a1_u128;
    let asked = query("qzvkt", 8, deadline, &["notes"]);
    let mut desks = Vec::new();
    for (place, letter) in LETTERS.iter().take(count).enumerate() {
        let person = identity(workspace, Some(workspace - 0xa1 + 0xc1 + place as u128));
        for number in 1..=2 {
            let key = format!("{letter}{number}");
            remote.lay(&Staging::Record(entry(person, "notes", &key, "qzvkt text")));
        }
        let store = SqliteStore::create(&dir.join(format!("store{place}")), Arc::new(wall));
        let store: Arc<dyn RecordStore> = Arc::new(store.expect("the directory takes a store"));
        let retriever = Retriever::new(Some(port.clone()), list());
        retriever.enable();
        let mut desk = Desk::new(Some(store), &[person], 7 + place as u64);
        if lay != 5 {
            println!(
                "alone\t{place}\t{}",
                told(&desk.gather(&retriever, 0, &asked))
            );
        }
        desks.push((desk, retriever));
    }
    match lay {
        1 => relay.arm(DEAF, 0, 0),
        2 => (0..rounds * count as u64 * 2).for_each(|_| {
            remote.arm(HOLD, 0, 3);
            (0..2).for_each(|_| remote.arm(0, 0, 0));
        }),
        4 => relay.arm(DEAF_ALL, 0, 0),
        _ => {}
    }
    let barrier = Arc::new(Barrier::new(desks.len()));
    let (row, rows) = mpsc::channel::<Row>();
    for (place, (mut desk, retriever)) in desks.into_iter().enumerate() {
        let (barrier, row, asked) = (barrier.clone(), row.clone(), asked.clone());
        let timed = timed.clone();
        std::thread::spawn(move || {
            for round in 0..rounds {
                barrier.wait();
                timed.taken();
                let began = Instant::now();
                let result = desk.gather(&retriever, 0, &asked);
                let micros = began.elapsed().as_micros();
                let sent = (
                    round,
                    place,
                    told(&result),
                    micros,
                    threads(),
                    timed.taken(),
                );
                if row.send(sent).is_err() {
                    return;
                }
            }
        });
    }
    drop(row);
    println!(
        "round\tthread\tms\tthreads\tresult\tdeadline {deadline} calls at once {count} form {form} lay {lay}"
    );
    let bound = Duration::from_millis(deadline + 3_000);
    let limit = (deadline + margin) as f64;
    let mut last = vec![String::new(); count];
    let mut counts = vec![BTreeMap::<String, u64>::new(); count];
    let (mut late, mut longest) = (vec![0_u64; count], vec![0.0_f64; count]);
    let (mut overran, mut furthest) = (vec![0_u64; count], vec![0_u64; count]);
    let (mut most, mut shown, mut heard, mut strange) = (0, 0, false, 0_u64);
    loop {
        match rows.recv_timeout(bound) {
            Ok((round, place, told, micros, standing, own)) => {
                let ms = micros as f64 / 1000.0;
                late[place] += u64::from(ms > limit);
                longest[place] = longest[place].max(ms);
                overran[place] += u64::from(own > margin);
                furthest[place] = furthest[place].max(own);
                most = most.max(standing);
                let other = |letter: &&str| told.contains(&format!("notes:{letter}"));
                let own = LETTERS[place];
                strange += u64::from(LETTERS.iter().filter(|letter| **letter != own).any(other));
                *counts[place].entry(told.clone()).or_default() += 1;
                let slow = ms > limit && shown < 40;
                if round < 1 || told != last[place] || slow {
                    shown += u64::from(slow);
                    println!("{round}\t{place}\t{ms:.1}\t{standing}\t{told}");
                }
                last[place] = told;
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
            Err(mpsc::RecvTimeoutError::Timeout) if !heard => {
                heard = true;
                let (waited, standing) = (bound.as_millis(), threads());
                println!("no return in {waited} ms; threads {standing}; the peer serves again");
                if lay == 5 {
                    let accepting = listener
                        .try_clone()
                        .expect("a second handle of the listener");
                    std::thread::spawn(move || accepting.incoming().for_each(drop));
                } else {
                    Knob::open(&dir).hear();
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {
                let waited = bound.as_millis();
                println!("no return in {waited} ms behind the peer's serving again");
                break;
            }
        }
    }
    for place in 0..count {
        println!(
            "thread {place}\tpast the deadline and {margin} ms: {}\tlongest ms {:.1}\tport calls past their \
             deadline and {margin} ms: {}\tfurthest ms {}",
            late[place], longest[place], overran[place], furthest[place]
        );
        for (told, count) in &counts[place] {
            println!("\t{count}\t{told}");
        }
    }
    let (standing, requests) = (threads(), remote.log().len());
    println!(
        "most threads {most}\tthreads at the end {standing}\trequests at the provider {requests}\tresults with another call's keys {strange}"
    );
}
