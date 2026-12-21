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
use tod_core::ports::record_store::{PageLimit, Record, RecordKind};
use tod_core::ports::runner::{InMemoryRunner, PeerMove, Runner, ScriptedPeer};
use tod_core::ports::sandbox::COMMAND_V1;
use tod_core::records::{Budget, Cost, InstructionVersion, Key as RowKey, ModelVersion};
use tod_core::run::{RunReply, RunRequest};
use tod_core::verbs::{LEASE_TERM_MS, ModelPolicy, Step, StepEnd, ToolRequest};
use tod_kernel::{PassKind, RunLimits, Worker};
use tod_store_sqlite::FILE_NAME;

use super::crowd::touch;
use super::{LAY, cursor_on, micros, second_lease};

pub(super) const AHEAD: u64 = LEASE_TERM_MS + 1_000;
pub(super) const SET_UP: Duration = Duration::from_secs(60);

pub(super) fn wall_micros() -> u64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    since.map_or(0, |since| {
        u64::try_from(since.as_micros()).unwrap_or(u64::MAX)
    })
}

const JUMP: &str = "jump";

/// The play's one step of every clock: `(at, by)` in milliseconds, read from the file `jump` of `dir`. Where the
/// directory holds no such file, no clock steps.
pub(super) fn jump(dir: &Path) -> (u64, u64) {
    let text = std::fs::read_to_string(dir.join(JUMP)).unwrap_or_default();
    let mut numbers = text.split_whitespace().map(|word| word.parse().ok());
    match (numbers.next().flatten(), numbers.next().flatten()) {
        (Some(at), Some(by)) => (at, by),
        _ => (u64::MAX, 0),
    }
}

pub(super) fn lay_jump(dir: &Path, (at, by): (u64, u64)) {
    std::fs::write(dir.join(JUMP), format!("{at} {by}\n")).expect("the jump's file is written");
}

/// The milliseconds a clock of the play stands ahead of its start, `elapsed` wall milliseconds into the play.
pub(super) fn ahead(elapsed: u64, (at, by): (u64, u64)) -> u64 {
    AHEAD + elapsed + if elapsed >= at { by } else { 0 }
}

pub(super) fn seat(dir: &Path, epoch: u64, ports: &Ports) -> (Set, Arc<AtomicBool>) {
    let made = set(LAY, &Store::Kept(dir.to_path_buf()), ports);
    let backed = made.gate.backed().expect("a gate over the kernel");
    let clock = backed.world().shelf.clock();
    let stop = Arc::new(AtomicBool::new(false));
    let ticking = Arc::clone(&stop);
    let step = jump(dir);
    std::thread::spawn(move || {
        let mut told = 0_u64;
        while !ticking.load(Ordering::SeqCst) {
            let now = ahead(wall_micros().saturating_sub(epoch) / 1_000, step);
            if now > told {
                clock.advance(now - told);
                told = now;
            }
            std::thread::sleep(Duration::from_micros(200));
        }
    });
    (made, stop)
}

pub(super) fn begin(stop: &Arc<AtomicBool>) {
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

pub(super) fn rest(pause: u64, stop: &AtomicBool) {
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

struct Asks(Duration, u64);

fn reply_name(reply: &RunReply) -> String {
    match reply {
        RunReply::Stepped => "Stepped".to_owned(),
        RunReply::Model(_) => "Model".to_owned(),
        RunReply::WakeContext(_) => "WakeContext".to_owned(),
        RunReply::Correlation(id) => format!("Correlation {id}"),
        RunReply::Refused(refusal) => format!("Refused({refusal:?})"),
        _ => "another reply".to_owned(),
    }
}

impl ScriptedPeer for Asks {
    fn next(&mut self, reply: Option<&RunReply>) -> PeerMove {
        if let Some(reply) = reply {
            println!("reply\t{}", reply_name(reply));
        }
        std::thread::sleep(self.0);
        PeerMove::Ask(match self.1 {
            1 => {
                let step = Step::new(Vec::new(), Vec::new(), Vec::new(), StepEnd::Continue);
                RunRequest::CommitStep(step)
            }
            2 => RunRequest::ModelCall(b"Answer in one line.\n".to_vec()),
            _ => RunRequest::WakeContext,
        })
    }
}

struct Calls(Duration, bool);

impl ScriptedPeer for Calls {
    fn next(&mut self, reply: Option<&RunReply>) -> PeerMove {
        if let Some(reply) = reply {
            println!("reply\t{}", reply_name(reply));
        }
        if std::mem::replace(&mut self.1, true) {
            return PeerMove::Hang;
        }
        std::thread::sleep(self.0);
        PeerMove::Ask(RunRequest::RunTool(ToolRequest::new(vec![COMMAND_V1, 9])))
    }
}

pub(super) fn policy() -> ModelPolicy {
    let model = ModelVersion::new("model-1").expect("a model name inside its bound");
    let rules = InstructionVersion::new("rules-1").expect("a rules name inside its bound");
    ModelPolicy::new(model, rules, b"the host's rules".to_vec(), 16)
}

fn worker(made: &Set, dir: &Path, epoch: u64, seed: u64, asks: u64, kind: u64) -> Worker {
    let feed = cursor_on(made, &format!("crew-{seed}"));
    let backed = made.gate.backed().expect("a gate over the kernel");
    let mut ports = backed.world().shelf.ports();
    ports.entropy = Arc::new(InMemoryEntropy::new(seed));
    if let Some((compute, sandbox)) = super::inside::far(dir, epoch) {
        ports.compute = compute;
        ports.sandbox = sandbox;
    }
    if let Some(blobs) = super::inside::blobs(dir, Arc::clone(&ports.blob_store)) {
        ports.blob_store = blobs;
    }
    let runner = InMemoryRunner::default();
    runner.on_submit(Box::new(move |_| -> Box<dyn ScriptedPeer> {
        match (asks, kind) {
            (0, _) => Box::new(Hangs),
            (gap, 3) => Box::new(Calls(Duration::from_millis(gap - 1), false)),
            (gap, kind) => Box::new(Asks(Duration::from_millis(gap), kind)),
        }
    }));
    let runner: Arc<dyn Runner> = Arc::new(runner);
    let page = PageLimit::new(64).expect("a page of 64 rows");
    let limits = RunLimits::new(200, 600_000, page);
    let worker = Worker::new(ports, runner, vec![feed], limits).expect("a worker");
    match kind {
        2 => worker.with_model(policy(), Cost::from_billionths(0)),
        _ => worker,
    }
}

fn stand(made: &Set) -> (u64, u64, u64) {
    let backed = made.gate.backed().expect("a gate over the kernel");
    let (row, version) = backed.world().task_row(ANA);
    let expiry = row.lease_expires_at.map_or(0, |at| at.as_millis());
    (row.fencing_token.get(), expiry, version)
}

fn ledger(made: &Set) -> (u64, usize, usize) {
    let backed = made.gate.backed().expect("a gate over the kernel");
    let world = backed.world();
    let spend = world.observer.get(&RowKey::Spend(world.scopes[ANA]));
    let spend = spend.expect("the store reads").map(|row| row.into_record());
    let (settled, holds) = match spend {
        Some(Record::Spend(spend)) => (spend.settled.billionths(), spend.holds.len()),
        _ => (0, 0),
    };
    let entries = world.observer.scan(RecordKind::TraceEntry);
    (settled, holds, entries.map_or(0, |rows| rows.len()))
}

/// A renewal counts as granted where the run goes on and the task row's expiry moved under the token that the row
/// held when this worker's run started.
fn works(
    dir: &Path,
    [epoch, pause, seed, asks, kind, stall_at, stall_for]: [u64; 7],
    ports: &Ports,
) {
    let (made, stop) = seat(dir, epoch, ports);
    let mut worker = worker(&made, dir, epoch, seed, asks, kind);
    begin(&stop);
    let began = Instant::now();
    println!("wall\t{}", wall_micros().saturating_sub(epoch) / 1_000);
    let millis = || micros(began) / 1_000;
    let (mut passes, mut asked, mut granted, mut longest) = (0_u64, 0_u64, 0_u64, 0_u64);
    let mut own = None;
    let mut run_began = None;
    let mut stalled = stall_for == 0;
    while !stop.load(Ordering::SeqCst) {
        if !stalled && run_began.is_some_and(|at| micros(at) / 1_000 >= stall_at) {
            stalled = true;
            println!("stalled\t{}", millis());
            rest(stall_for * 1_000, &stop);
            println!("resumed\t{}", millis());
        }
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
        let behind = if Some(before.0) == own {
            "own"
        } else {
            "taken"
        };
        match pass.did {
            PassKind::Claimed => println!("claimed\t{}", millis()),
            PassKind::Started => {
                own = Some(stand(&made).0);
                run_began = Some(Instant::now());
                println!("started\t{}", millis());
            }
            PassKind::Ended(cause) => {
                println!("ended\t{}\t{cause:?}\t{behind}\t{took}", millis());
            }
            PassKind::Idle | PassKind::Quiet => rest(pause, &stop),
            PassKind::Relayed(turn) => {
                let answer = turn
                    .refused
                    .map_or("served".to_owned(), |error| format!("{error:?}"));
                let after = stand(&made);
                let (settled, holds, entries) = ledger(&made);
                println!(
                    "relayed\t{}\t{answer}\t{:?}\t{behind}\t{took}\t{}\t{}\t{settled}\t{holds}\t{entries}",
                    millis(),
                    turn.request,
                    before.2,
                    after.2
                );
            }
        }
    }
    let (token, _, version) = stand(&made);
    let (settled, holds, entries) = ledger(&made);
    println!("rows\t{token}\t{version}\t{settled}\t{holds}\t{entries}");
    let backed = made.gate.backed().expect("a gate over the kernel");
    println!("waits\t{}", super::inside::waits(&*backed.world().observer));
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

fn locks(dir: &Path, [_, at, hold, ..]: [u64; 7]) {
    let lock = rusqlite::Connection::open(dir.join(FILE_NAME)).expect("the store file opens");
    let waits = lock.busy_timeout(Duration::from_secs(5));
    waits.expect("the connection takes a busy timeout");
    let stop = Arc::new(AtomicBool::new(false));
    begin(&stop);
    let began = Instant::now();
    rest(at * 1_000, &stop);
    let millis = || micros(began) / 1_000;
    let asked = millis();
    let taken = lock.execute_batch("BEGIN IMMEDIATE").is_ok();
    let from = millis();
    rest(hold * 1_000, &stop);
    let ended = lock.execute_batch("ROLLBACK").is_ok();
    println!("locked\t{asked}\t{from}\t{}\t{taken}\t{ended}", millis());
    while !stop.load(Ordering::SeqCst) {
        std::thread::sleep(Duration::from_millis(20));
    }
    println!("done");
}

pub fn child(role: &str, dir: &Path, numbers: [u64; 7], ports: &Ports) {
    match role {
        "worker" => works(dir, numbers, ports),
        "locker" => locks(dir, numbers),
        "inside" => super::inside::acts(dir, numbers, ports),
        "next" => super::inside::follows(dir, numbers, ports),
        "later" => super::later::follows(dir, numbers, ports),
        "taker" => super::later::takes(dir, numbers, ports),
        _ => writes(dir, numbers[0], numbers[2], ports),
    }
}

pub struct Lay {
    pub writers: usize,
    pub seeker: Option<u64>,
    pub pause: u64,
    pub seconds: u64,
    pub asks: u64,
    pub kind: u64,
    pub stall: (u64, u64),
    pub seekers: usize,
    pub lock: (u64, u64),
}

pub(super) struct Seat {
    child: Child,
    stdin: ChildStdin,
    lines: Receiver<String>,
    pub(super) kept: Vec<String>,
}

impl Seat {
    pub(super) fn spawn(role: &str, dir: &Path, numbers: [u64; 7]) -> Self {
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

    pub(super) fn tell(&mut self, word: &str) {
        let _ = writeln!(self.stdin, "{word}");
        let _ = self.stdin.flush();
    }

    /// `until` keeps each earlier line in `kept` and returns `None` at the bound or at the pipe's end.
    pub(super) fn until(&mut self, first: &str, bound: Duration) -> Option<String> {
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

    pub(super) fn end(mut self) -> (Option<String>, Vec<String>) {
        self.tell("stop");
        let done = self.until("done", SET_UP);
        let _ = self.child.wait();
        (done, self.kept)
    }
}

pub const HEAD: &str = "crew\twriting processes beside the holder\tthe seeking worker's pause, microseconds\tthe holding worker's pause, microseconds\tseconds\tthe run started at, milliseconds\tthe run's end\tthe run ended at, milliseconds behind its start\trenewals asked\trenewals granted\tthe longest renewing pass, microseconds\tpasses of the holding worker\tthe first seeking worker claimed at, milliseconds behind the run's start\tpasses of each seeking worker\twrites of each writer\twrites with another answer than Ok\tthe longest write, microseconds\trequests relayed for the holder's run\tof them behind the seeking worker's claim\tof those served\tseeking workers\tthe request's kind\tthe stall: the run's age and the length, milliseconds\tthe holder resumed at, milliseconds behind the run's start\trequests relayed while the task row held another token\tof those with no refusal of a verb\tthe holder's last reading: the token, the row's version, the settled spend, the holds, the trace entries\tthe write lock held by a further connection: asked at, taken at, released at, milliseconds behind that connection's start, and whether each statement passed";

pub(super) fn field(line: &str, at: usize) -> String {
    line.split('\t').nth(at).unwrap_or("").to_owned()
}

pub(super) fn number(line: &str, at: usize) -> u64 {
    field(line, at).parse().unwrap_or(0)
}

pub(super) fn trace(name: &str, kept: &[String]) {
    for line in kept {
        eprintln!("{name}\t{line}");
    }
}

pub(super) fn roomy(made: &Set) {
    let backed = made.gate.backed().expect("a gate over the kernel");
    let world = backed.world();
    let row = world.observer.get(&RowKey::Scope(world.scopes[ANA]));
    let row = row.expect("the store reads").expect("the scope stands");
    if let Record::Scope(mut scope) = row.into_record() {
        scope.budget = Budget::capped_at(Cost::from_billionths(1 << 50));
        world.put(Record::Scope(scope));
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
        if lay.kind == 2 {
            roomy(&made);
        }
    }
    let epoch = wall_micros();
    let (at, length) = lay.stall;
    let numbers = [epoch, lay.pause, 1, lay.asks, lay.kind, at, length];
    let mut holder = Seat::spawn("worker", &dir, numbers);
    let mut writers: Vec<Seat> = (0..lay.writers)
        .map(|place| Seat::spawn("writer", &dir, [epoch, 0, 10 + place as u64, 0, 0, 0, 0]))
        .collect();
    let seeking = lay.seeker.map_or(0, |_| lay.seekers.max(1));
    let mut seekers: Vec<Seat> = (0..seeking)
        .map(|place| {
            let pause = lay.seeker.unwrap_or(0);
            Seat::spawn("worker", &dir, [epoch, pause, 2 + place as u64, 0, 0, 0, 0])
        })
        .collect();
    let (lock_at, lock_for) = lay.lock;
    let mut locker =
        (lock_for > 0).then(|| Seat::spawn("locker", &dir, [epoch, lock_at, lock_for, 0, 0, 0, 0]));
    holder.tell("go");
    let started = holder.until("started", SET_UP);
    let started = started.map_or(0, |line| number(&line, 1));
    let began = Instant::now();
    for seat in writers
        .iter_mut()
        .chain(seekers.iter_mut())
        .chain(locker.iter_mut())
    {
        seat.tell("go");
    }
    let ended = holder.until("ended", Duration::from_secs(lay.seconds));
    let played = micros(began) / 1_000;
    let (end, ended_at) = match &ended {
        Some(line) => (field(line, 2), number(line, 1).saturating_sub(started)),
        None => ("none".to_owned(), played),
    };
    let claims = seekers.iter_mut().filter_map(|seat| {
        let found = seat.kept.iter().find(|line| line.starts_with("claimed"));
        let found = found
            .cloned()
            .or_else(|| seat.until("claimed", Duration::ZERO));
        found.map(|line| number(&line, 1))
    });
    let taken = claims.min();
    let claimed = taken.map_or("never".to_owned(), |at| at.to_string());
    let (done, mut kept) = holder.end();
    if let Some(line) = ended {
        kept.push(line);
    }
    trace("holder", &kept);
    let relayed = kept.iter().filter(|line| line.starts_with("relayed"));
    let relayed: Vec<(u64, bool, bool)> = relayed
        .map(|line| {
            (
                number(line, 1).saturating_sub(started),
                field(line, 2) == "served",
                field(line, 4) == "taken",
            )
        })
        .collect();
    let behind = relayed
        .iter()
        .filter(|(at, _, _)| taken.is_some_and(|taken| *at > taken));
    let behind: Vec<bool> = behind.map(|(_, served, _)| *served).collect();
    let served = behind.iter().filter(|served| **served).count();
    let stale: Vec<bool> = relayed
        .iter()
        .filter(|(_, _, taken)| *taken)
        .map(|(_, served, _)| *served)
        .collect();
    let stale_served = stale.iter().filter(|served| **served).count();
    let resumed = kept.iter().find(|line| line.starts_with("resumed"));
    let resumed = resumed.map_or("no stall".to_owned(), |line| {
        number(line, 1).saturating_sub(started).to_string()
    });
    let rows = kept.iter().find(|line| line.starts_with("rows"));
    let rows = rows.map_or(String::new(), |line| {
        line.split('\t').skip(1).collect::<Vec<_>>().join(" ")
    });
    let done = done.unwrap_or_default();
    let sought: Vec<String> = seekers
        .into_iter()
        .enumerate()
        .map(|(place, seat)| {
            let (done, kept) = seat.end();
            trace(&format!("seeker-{place}"), &kept);
            field(&done.unwrap_or_default(), 1)
        })
        .collect();
    let sought = match sought.is_empty() {
        true => "no seeker".to_owned(),
        false => sought.join(" "),
    };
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
    let locked = locker.map_or(String::new(), |seat| {
        let (_, kept) = seat.end();
        let line = kept.iter().find(|line| line.starts_with("locked"));
        line.map_or(String::new(), |line| {
            line.split('\t').skip(1).collect::<Vec<_>>().join(" ")
        })
    });
    format!(
        "crew\t{}\t{pause}\t{}\t{}\t{started}\t{end}\t{ended_at}\t{}\t{}\t{}\t{}\t{claimed}\t{sought}\t{}\t{refused}\t{longest}\t{}\t{}\t{served}\t{seeking}\t{}\t{at} {length}\t{resumed}\t{}\t{stale_served}\t{rows}\t{locked}",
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
        lay.kind,
        stale.len(),
    )
}
