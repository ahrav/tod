//! `crew` runs each store handle in a separate process: one worker holds a run, writers commit continuously, and
//! another worker seeks. Each child prints `ready` before its first read of standard input and sets `stop` when
//! its second read returns.

use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use retrieval_wire::cases::ANA;
use retrieval_wire::gate::shelf::Store;
use retrieval_wire::host::Ports;
use retrieval_wire::live::{Hands, Set, hands, set};
use tod_core::ports::entropy::InMemoryEntropy;
use tod_core::ports::record_store::PageLimit;
use tod_core::ports::runner::{InMemoryRunner, PeerMove, Runner, ScriptedPeer};
use tod_core::records::Key as RowKey;
use tod_core::run::{RunReply, RunRequest};
use tod_core::verbs::LEASE_TERM_MS;
use tod_kernel::{PassKind, RunLimits, Worker};

use super::crowd::touch;
use super::{LAY, cursor_on, micros, second_lease};

const AHEAD: u64 = LEASE_TERM_MS + 1_000;
const SET_UP: Duration = Duration::from_secs(60);

fn wall_micros() -> u64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    since.map_or(0, |since| {
        u64::try_from(since.as_micros()).unwrap_or(u64::MAX)
    })
}

fn seat(dir: &Path, epoch: u64, ports: &Ports) -> (Set, Arc<AtomicBool>) {
    let made = set(LAY, &Store::Kept(dir.to_path_buf()), ports);
    let backed = made.gate.backed().expect("a gate over the kernel");
    let clock = backed.world().shelf.clock();
    let stop = Arc::new(AtomicBool::new(false));
    let ticking = Arc::clone(&stop);
    std::thread::spawn(move || {
        let mut told = 0_u64;
        while !ticking.load(Ordering::SeqCst) {
            let now = AHEAD + wall_micros().saturating_sub(epoch) / 1_000;
            if now > told {
                clock.advance(now - told);
                told = now;
            }
            std::thread::sleep(Duration::from_micros(200));
        }
    });
    (made, stop)
}

fn begin(stop: &Arc<AtomicBool>) {
    println!("ready");
    let mut line = String::new();
    let _ = std::io::stdin().read_line(&mut line);
    let stop = Arc::clone(stop);
    std::thread::spawn(move || {
        let mut line = String::new();
        let _ = std::io::stdin().read_line(&mut line);
        stop.store(true, Ordering::SeqCst);
    });
}

fn rest(pause: u64, stop: &AtomicBool) {
    let due = Instant::now() + Duration::from_micros(pause);
    while Instant::now() < due && !stop.load(Ordering::SeqCst) {
        let left = due.saturating_duration_since(Instant::now());
        std::thread::sleep(left.min(Duration::from_millis(20)));
    }
}

struct Hangs;

impl ScriptedPeer for Hangs {
    fn next(&mut self, _: Option<&RunReply>) -> PeerMove {
        PeerMove::Hang
    }
}

struct Asks(Duration);

impl ScriptedPeer for Asks {
    fn next(&mut self, _: Option<&RunReply>) -> PeerMove {
        std::thread::sleep(self.0);
        PeerMove::Ask(RunRequest::WakeContext)
    }
}

fn worker(made: &Set, seed: u64, asks: u64) -> Worker {
    let feed = cursor_on(made, &format!("crew-{seed}"));
    let backed = made.gate.backed().expect("a gate over the kernel");
    let mut ports = backed.world().shelf.ports();
    ports.entropy = Arc::new(InMemoryEntropy::new(seed));
    let runner = InMemoryRunner::default();
    runner.on_submit(Box::new(move |_| -> Box<dyn ScriptedPeer> {
        match asks {
            0 => Box::new(Hangs),
            gap => Box::new(Asks(Duration::from_millis(gap))),
        }
    }));
    let runner: Arc<dyn Runner> = Arc::new(runner);
    let page = PageLimit::new(64).expect("a page of 64 rows");
    let limits = RunLimits::new(200, 600_000, page);
    Worker::new(ports, runner, vec![feed], limits).expect("a worker")
}

fn stand(made: &Set) -> (u64, u64) {
    let backed = made.gate.backed().expect("a gate over the kernel");
    let (row, _) = backed.world().task_row(ANA);
    let expiry = row.lease_expires_at.map_or(0, |at| at.as_millis());
    (row.fencing_token.get(), expiry)
}

/// A renewal counts as granted where the run goes on and the task row's expiry moved under the token that the row
/// held when this worker's run started.
fn works(dir: &Path, [epoch, pause, seed, asks]: [u64; 4], ports: &Ports) {
    let (made, stop) = seat(dir, epoch, ports);
    let mut worker = worker(&made, seed, asks);
    begin(&stop);
    let began = Instant::now();
    let millis = || micros(began) / 1_000;
    let (mut passes, mut asked, mut granted, mut longest) = (0_u64, 0_u64, 0_u64, 0_u64);
    let mut own = None;
    while !stop.load(Ordering::SeqCst) {
        let before = stand(&made);
        let at = Instant::now();
        let pass = worker.pass();
        let took = micros(at);
        passes += 1;
        if pass.renewed {
            let after = stand(&made);
            let live = !matches!(pass.did, PassKind::Ended(_));
            let moved = live && after.1 != before.1 && Some(after.0) == own;
            (asked, granted, longest) = (asked + 1, granted + u64::from(moved), longest.max(took));
            let answer = if moved { "granted" } else { "not granted" };
            println!("renewal\t{}\t{took}\t{answer}", millis());
        }
        match pass.did {
            PassKind::Claimed => println!("claimed\t{}", millis()),
            PassKind::Started => {
                own = Some(stand(&made).0);
                println!("started\t{}", millis());
            }
            PassKind::Ended(cause) => println!("ended\t{}\t{cause:?}", millis()),
            PassKind::Idle | PassKind::Quiet => rest(pause, &stop),
            PassKind::Relayed(turn) => {
                let answer = turn
                    .refused
                    .map_or("served".to_owned(), |error| format!("{error:?}"));
                println!("relayed\t{}\t{answer}", millis());
            }
        }
    }
    println!("done\t{passes}\t{asked}\t{granted}\t{longest}");
}

fn writes(dir: &Path, epoch: u64, seed: u64, ports: &Ports) {
    let (made, stop) = seat(dir, epoch, ports);
    let key = RowKey::SourceCursor(cursor_on(&made, &format!("crew-{seed}")));
    let backed = made.gate.backed().expect("a gate over the kernel");
    let store = backed.world().shelf.open();
    begin(&stop);
    let (mut count, mut refused, mut longest) = (0_u64, 0_u64, 0_u64);
    while !stop.load(Ordering::SeqCst) {
        let (took, kind) = touch(&store, &key);
        (count, longest) = (count + 1, longest.max(took));
        refused += u64::from(kind != "Ok");
    }
    println!("done\t{count}\t{refused}\t{longest}");
}

pub fn child(role: &str, dir: &Path, numbers: [u64; 4], ports: &Ports) {
    match role {
        "worker" => works(dir, numbers, ports),
        _ => writes(dir, numbers[0], numbers[2], ports),
    }
}

pub struct Lay {
    pub writers: usize,
    pub seeker: Option<u64>,
    pub pause: u64,
    pub seconds: u64,
    pub asks: u64,
}

struct Seat {
    child: Child,
    stdin: ChildStdin,
    lines: Receiver<String>,
    kept: Vec<String>,
}

impl Seat {
    fn spawn(role: &str, dir: &Path, numbers: [u64; 4]) -> Self {
        let program = std::env::current_exe().expect("the program's own path");
        let mut command = Command::new(program);
        command.args(["crew-child", role]).arg(dir);
        command.args(numbers.map(|number| number.to_string()));
        command.stdin(Stdio::piped()).stdout(Stdio::piped());
        let mut child = command.spawn().expect("a child starts");
        let stdin = child.stdin.take().expect("the child's input is a pipe");
        let stdout = child.stdout.take().expect("the child's output is a pipe");
        let (send, lines) = channel();
        std::thread::spawn(move || {
            let read = BufReader::new(stdout).lines().map_while(Result::ok);
            for line in read {
                if send.send(line).is_err() {
                    break;
                }
            }
        });
        let mut seat = Self {
            child,
            stdin,
            lines,
            kept: Vec::new(),
        };
        let ready = seat.until("ready", SET_UP);
        assert!(ready.is_some(), "a {role} child reports ready");
        seat
    }

    fn tell(&mut self, word: &str) {
        let _ = writeln!(self.stdin, "{word}");
        let _ = self.stdin.flush();
    }

    /// `until` keeps each earlier line in `kept` and returns `None` at the bound or at the pipe's end.
    fn until(&mut self, first: &str, bound: Duration) -> Option<String> {
        let due = Instant::now() + bound;
        loop {
            let left = due.saturating_duration_since(Instant::now());
            match self
                .lines
                .recv_timeout(left.min(Duration::from_millis(100)))
            {
                Ok(line) if line.starts_with(first) => return Some(line),
                Ok(line) => self.kept.push(line),
                Err(RecvTimeoutError::Timeout) if Instant::now() < due => {}
                Err(_) => return None,
            }
        }
    }

    fn end(mut self) -> (Option<String>, Vec<String>) {
        self.tell("stop");
        let done = self.until("done", SET_UP);
        let _ = self.child.wait();
        (done, self.kept)
    }
}

pub const HEAD: &str = "crew\twriting processes beside the holder\tthe seeking worker's pause, microseconds\tthe holding worker's pause, microseconds\tseconds\tthe run started at, milliseconds\tthe run's end\tthe run ended at, milliseconds behind its start\trenewals asked\trenewals granted\tthe longest renewing pass, microseconds\tpasses of the holding worker\tthe seeking worker claimed at, milliseconds behind the run's start\tpasses of the seeking worker\twrites of each writer\twrites with another answer than Ok\tthe longest write, microseconds\trequests relayed for the holder's run\tof them behind the seeking worker's claim\tof those served";

fn field(line: &str, at: usize) -> String {
    line.split('\t').nth(at).unwrap_or("").to_owned()
}

fn number(line: &str, at: usize) -> u64 {
    field(line, at).parse().unwrap_or(0)
}

fn trace(name: &str, kept: &[String]) {
    for line in kept {
        eprintln!("{name}\t{line}");
    }
}

pub fn crew(root: &Path, lay: &Lay, ports: &Ports) -> String {
    let dir = root.join(format!("crew-{}-{}", std::process::id(), wall_micros()));
    {
        let made = set(LAY, &Store::Kept(dir.clone()), ports);
        let Hands { peer, .. } = hands(&made.gate);
        let (second, _) = second_lease(&made);
        peer.cancel_task(second.task)
            .expect("the second task is cancelled");
    }
    let epoch = wall_micros();
    let mut holder = Seat::spawn("worker", &dir, [epoch, lay.pause, 1, lay.asks]);
    let mut writers: Vec<Seat> = (0..lay.writers)
        .map(|place| Seat::spawn("writer", &dir, [epoch, 0, 10 + place as u64, 0]))
        .collect();
    let mut seeker = lay
        .seeker
        .map(|pause| Seat::spawn("worker", &dir, [epoch, pause, 2, 0]));
    holder.tell("go");
    let started = holder.until("started", SET_UP);
    let started = started.map_or(0, |line| number(&line, 1));
    let began = Instant::now();
    for seat in writers.iter_mut().chain(seeker.iter_mut()) {
        seat.tell("go");
    }
    let ended = holder.until("ended", Duration::from_secs(lay.seconds));
    let played = micros(began) / 1_000;
    let (end, ended_at) = match &ended {
        Some(line) => (field(line, 2), number(line, 1).saturating_sub(started)),
        None => ("none".to_owned(), played),
    };
    let claimed = seeker.as_mut().and_then(|seat| {
        let found = seat.kept.iter().find(|line| line.starts_with("claimed"));
        let found = found
            .cloned()
            .or_else(|| seat.until("claimed", Duration::ZERO));
        found.map(|line| number(&line, 1))
    });
    let taken = claimed;
    let claimed = claimed.map_or("never".to_owned(), |at| at.to_string());
    let (done, kept) = holder.end();
    trace("holder", &kept);
    let relayed = kept.iter().filter(|line| line.starts_with("relayed"));
    let relayed: Vec<(u64, bool)> = relayed
        .map(|line| {
            (
                number(line, 1).saturating_sub(started),
                field(line, 2) == "served",
            )
        })
        .collect();
    let behind = relayed
        .iter()
        .filter(|(at, _)| taken.is_some_and(|taken| *at > taken));
    let behind: Vec<bool> = behind.map(|(_, served)| *served).collect();
    let served = behind.iter().filter(|served| **served).count();
    let done = done.unwrap_or_default();
    let sought = seeker.map(|seat| {
        let (done, kept) = seat.end();
        trace("seeker", &kept);
        done.unwrap_or_default()
    });
    let sought = sought.map_or("no seeker".to_owned(), |line| field(&line, 1));
    let wrote: Vec<String> = writers
        .into_iter()
        .map(|seat| seat.end().0.unwrap_or_default())
        .collect();
    let each: Vec<String> = wrote.iter().map(|line| field(line, 1)).collect();
    let refused: u64 = wrote.iter().map(|line| number(line, 2)).sum();
    let longest = wrote.iter().map(|line| number(line, 3)).max().unwrap_or(0);
    let pause = lay
        .seeker
        .map_or("no seeker".to_owned(), |pause| pause.to_string());
    format!(
        "crew\t{}\t{pause}\t{}\t{}\t{started}\t{end}\t{ended_at}\t{}\t{}\t{}\t{}\t{claimed}\t{sought}\t{}\t{refused}\t{longest}\t{}\t{}\t{served}",
        lay.writers,
        lay.pause,
        lay.seconds,
        field(&done, 2),
        field(&done, 3),
        field(&done, 4),
        field(&done, 1),
        each.join(" "),
        relayed.len(),
        behind.len(),
    )
}
