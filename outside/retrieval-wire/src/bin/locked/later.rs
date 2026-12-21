//! The lease changes hands while `inside` is stalled in `run_tool`. The backend delays each `Start`.
//! `rebuilt` times another worker's claim into the span from a model turn's request entry to its adapter call.

use std::collections::BTreeMap;
use std::io::BufRead;
use std::os::unix::net::UnixListener;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::channel;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use job_wire::BOUND;
use job_wire::backend::{Backend, Id};
use job_wire::far::{Pace, serve_paced};
use retrieval_wire::cases::ANA;
use retrieval_wire::gate::kernel::{START, at};
use retrieval_wire::gate::shelf::Store;
use retrieval_wire::host::Ports;
use retrieval_wire::live::{Hands, hands, set};
use retrieval_wire::taps::MODEL_CALL;
use tod_blob_fs::{Durability, FsBlobStore};
use tod_core::ports::entropy::InMemoryEntropy;
use tod_core::ports::record_store::{PageLimit, Record, RecordKind, RecordStore};
use tod_core::ports::runner::{InMemoryRunner, PeerMove, Runner, ScriptedPeer};
use tod_core::ports::sandbox::COMMAND_V1;
use tod_core::records::{CorrelationId, Cost, EventId, Key as RowKey, RunId, WaitState, WorkerId};
use tod_core::run::{RunReply, RunRequest};
use tod_core::verbs::{Lease, Step, StepEnd, ToolRequest};
use tod_kernel::{Kernel, PassKind, RunLimits, Worker};

use super::crew::{
    AHEAD, SET_UP, Seat, ahead, field, jump, lay_jump, number, rest, roomy, seat, trace,
};
use super::crew::{begin, policy, wall_micros};
use super::inside::{BLOBS, PLACES, REBUILD, SOCKET, outcome};
use super::{LAY, cursor_on, second_lease};

struct Told {
    epoch: u64,
    calls: u64,
    made: AtomicU64,
    read: Mutex<Vec<CorrelationId>>,
}

impl Told {
    fn read(&self) -> std::sync::MutexGuard<'_, Vec<CorrelationId>> {
        self.read.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

struct Reads {
    told: Arc<Told>,
    pending: Vec<EventId>,
    job: Option<CorrelationId>,
    asked: &'static str,
}

impl Reads {
    fn ask(&mut self, asked: &'static str, request: RunRequest) -> PeerMove {
        self.asked = asked;
        PeerMove::Ask(request)
    }

    fn job_read(&mut self, asked: &'static str, job: CorrelationId, max: u32) -> PeerMove {
        self.job = Some(job);
        self.ask(asked, RunRequest::JobRead { job, from: 0, max })
    }

    fn step(&mut self, then: StepEnd) -> PeerMove {
        let step = Step::new(self.pending.clone(), Vec::new(), Vec::new(), then);
        self.ask("step", RunRequest::CommitStep(step))
    }

    fn call_or_finish(&mut self) -> PeerMove {
        let made = self.told.made.load(Ordering::SeqCst);
        if made >= self.told.calls {
            return self.step(StepEnd::Finish);
        }
        self.told.made.store(made + 1, Ordering::SeqCst);
        let tool = ToolRequest::new(vec![COMMAND_V1, 9]);
        self.ask("call", RunRequest::RunTool(tool))
    }
}

impl ScriptedPeer for Reads {
    fn next(&mut self, reply: Option<&RunReply>) -> PeerMove {
        let at = wall_micros().saturating_sub(self.told.epoch) / 1_000;
        let job = self.job.map_or("-".to_owned(), |job| job.to_string());
        let Some(reply) = reply else {
            return self.ask("context", RunRequest::WakeContext);
        };
        match reply {
            RunReply::WakeContext(context) => {
                self.pending.clone_from(&context.pending_events);
                let wait = |wait: &tod_core::records::Wait| {
                    let until = wait.deadline.as_millis().saturating_sub(START);
                    format!("{} {:?} until {until}", wait.correlation_id, wait.state)
                };
                let waits: Vec<String> = context.waits.iter().map(wait).collect();
                let pending = self.pending.len();
                println!("reply\t{at}\tcontext\t{pending}\t{}", waits.join(", "));
                let read = self.told.read().clone();
                let state = |state: WaitState| {
                    let mut waits = context.waits.iter();
                    let unread = waits
                        .find(|wait| wait.state == state && !read.contains(&wait.correlation_id));
                    unread.map(|wait| wait.correlation_id)
                };
                if let Some(done) = state(WaitState::Completed) {
                    return self.job_read("read", done, 64);
                }
                match state(WaitState::Open) {
                    Some(open) => self.job_read("probe", open, 0),
                    None => self.call_or_finish(),
                }
            }
            RunReply::Correlation(made) => {
                println!("reply\t{at}\tcall\t{made}");
                self.job_read("probe", *made, 0)
            }
            RunReply::Presence(presence) => {
                println!("reply\t{at}\tprobe\t{job}\t{presence:?}");
                self.step(StepEnd::Park)
            }
            RunReply::JobLog { bytes, next } => {
                println!("reply\t{at}\tread\t{job}\t{} bytes to {next}", bytes.len());
                self.told.read().extend(self.job);
                self.call_or_finish()
            }
            RunReply::Stepped => {
                println!("reply\t{at}\tstepped");
                PeerMove::Exit
            }
            RunReply::Refused(refusal) => {
                println!("reply\t{at}\t{} refused\t{job}\t{refusal:?}", self.asked);
                match self.asked {
                    "read" => {
                        self.told.read().extend(self.job);
                        self.call_or_finish()
                    }
                    "probe" => self.step(StepEnd::Park),
                    _ => PeerMove::Exit,
                }
            }
            _ => PeerMove::Exit,
        }
    }
}

fn hex(id: Id) -> String {
    format!("{:032x}", u128::from_be_bytes(id))
}

fn id_of(text: &str) -> Option<Id> {
    let number = u128::from_str_radix(text.trim(), 16).ok()?;
    Some(number.to_be_bytes())
}

pub fn follows(dir: &Path, [epoch, pause_micros, seed, calls, ..]: [u64; 7], ports: &Ports) {
    let (made, stop) = seat(dir, epoch, ports);
    let feed = cursor_on(&made, &format!("later-{seed}"));
    let (observer, mut wired) = {
        let backed = made.gate.backed().expect("a gate over the kernel");
        let world = backed.world();
        (world.shelf.open(), world.shelf.ports())
    };
    wired.entropy = Arc::new(InMemoryEntropy::new(seed));
    if let Some((compute, sandbox)) = super::inside::far(dir, epoch) {
        wired.compute = compute;
        wired.sandbox = sandbox;
    }
    if let Some(blobs) = super::inside::blobs(dir, Arc::clone(&wired.blob_store)) {
        wired.blob_store = blobs;
    }
    let told = Arc::new(Told {
        epoch,
        calls,
        made: AtomicU64::new(0),
        read: Mutex::default(),
    });
    let runner = InMemoryRunner::default();
    runner.on_submit(Box::new(move |_| -> Box<dyn ScriptedPeer> {
        Box::new(Reads {
            told: Arc::clone(&told),
            pending: Vec::new(),
            job: None,
            asked: "context",
        })
    }));
    let runner: Arc<dyn Runner> = Arc::new(runner);
    let page = PageLimit::new(64).expect("a page of 64 rows");
    let limits = RunLimits::new(200, 600_000, page);
    let mut worker = Worker::new(wired, runner, vec![feed.clone()], limits).expect("a worker");
    println!("ready");
    let mut line = String::new();
    let _ = std::io::stdin().read_line(&mut line);
    let (send, results) = channel::<Id>();
    let ending = Arc::clone(&stop);
    std::thread::spawn(move || {
        for line in std::io::stdin().lock().lines().map_while(Result::ok) {
            match line.strip_prefix("result ").and_then(id_of) {
                Some(id) => drop(send.send(id)),
                None => break,
            }
        }
        ending.store(true, Ordering::SeqCst);
    });
    let millis = || wall_micros().saturating_sub(epoch) / 1_000;
    while !stop.load(Ordering::SeqCst) {
        for id in results.try_iter() {
            let backed = made.gate.backed().expect("a gate over the kernel");
            let world = backed.world();
            let arrival = job_wire::arrival(id, b"done");
            let position = world.shelf.memory().intake().push(&feed, arrival);
            println!("pushed\t{}\t{}\t{position:?}", millis(), hex(id));
        }
        let pass = worker.pass();
        match pass.did {
            PassKind::Claimed => println!("claimed\t{}", millis()),
            PassKind::Started => println!("started\t{}", millis()),
            PassKind::Ended(cause) => println!("ended\t{}\t{cause:?}", millis()),
            PassKind::Idle | PassKind::Quiet => rest(pause_micros, &stop),
            PassKind::Relayed(turn) => {
                let answer = turn
                    .refused
                    .map_or("served".to_owned(), |error| format!("{error:?}"));
                println!("relayed\t{}\t{answer}\t{:?}", millis(), turn.request);
            }
        }
    }
    println!("waits\t{}", super::inside::waits(&*observer));
    let events = observer.scan(RecordKind::Event).unwrap_or_default();
    let states = events.iter().filter_map(|row| match row.record() {
        Record::Event(event) => Some(format!("{:?}", event.status)),
        _ => None,
    });
    println!("events\t{}", states.collect::<Vec<_>>().join(" "));
    let task = {
        let backed = made.gate.backed().expect("a gate over the kernel");
        backed.world().tasks[ANA]
    };
    let row = observer.get(&RowKey::Task(task)).ok().flatten();
    if let Some(Record::Task(task)) = row.map(|row| row.into_record()) {
        println!("task\t{:?}\ttoken {}", task.state, task.fencing_token.get());
    }
    println!("done");
}

pub struct Lay {
    pub place: u64,
    pub seconds: u64,
    pub lag_micros: u64,
    pub ahead_millis: u64,
    pub behind_millis: u64,
    pub job_millis: u64,
    pub calls: u64,
    pub jump: (u64, u64),
    pub held_job: usize,
}

struct Job {
    seen: u64,
    ended: Option<(u64, &'static str)>,
}

pub const HEAD: &str = "later\tthe place of the old holder's stall\tits lag behind the taking, microseconds\ta Start held ahead, milliseconds\ta Start held behind\ta job's length\ttool calls of the next holder's runs\tthe clocks' step: at and by, milliseconds\tthe old holder claimed at, milliseconds\tits stall began\tits stall ended\tits verb's answer\tits verb ended\tits port calls: the port, its start, its end, the task row's token state at its start, its answer\tof them under another token\tthe next holder claimed at\tinstances at the backend\tof them with no job\tjobs at the backend\tof them finished\tresults pushed\truns of the next holder\tits runs' replies\tits port calls\tthe store's waits at the end\tits events\tthe task row\tthe backend's requests in order";

fn ports_of(lines: &[String]) -> Vec<String> {
    let ports = lines.iter().filter(|line| line.starts_with("port\t"));
    let cells = ports.map(|line| {
        line.split('\t')
            .skip(1)
            .take(5)
            .collect::<Vec<_>>()
            .join(" | ")
    });
    cells.collect()
}

fn first(lines: &[String], word: &str) -> String {
    let found = lines.iter().find(|line| line.starts_with(word));
    found.cloned().unwrap_or_default()
}

fn after(line: &str) -> String {
    line.split('\t').skip(1).collect::<Vec<_>>().join(" ")
}

pub fn later(root: &Path, lay: &Lay, ports: &Ports) -> String {
    let dir = root.join(format!("later-{}-{}", std::process::id(), wall_micros()));
    {
        let made = set(LAY, &Store::Kept(dir.clone()), ports);
        let Hands { peer, .. } = hands(&made.gate);
        let (second, _) = second_lease(&made);
        peer.cancel_task(second.task)
            .expect("the second task is cancelled");
        roomy(&made);
    }
    if lay.jump.1 > 0 {
        lay_jump(&dir, lay.jump);
    }
    let step = jump(&dir);
    let epoch = wall_micros();
    let made = FsBlobStore::create(&dir.join(BLOBS), Durability::Full);
    drop(made.expect("the blob store is made"));
    let backend = Arc::new(Backend::start());
    let listener = UnixListener::bind(dir.join(SOCKET)).expect("the backend's socket binds");
    let pace = Pace {
        ahead: Duration::from_millis(lay.ahead_millis),
        behind: Duration::from_millis(lay.behind_millis),
    };
    serve_paced(&backend, listener, BOUND, pace);
    let (ticking, over) = (Arc::clone(&backend), Arc::new(AtomicBool::new(false)));
    let ticks_end = Arc::clone(&over);
    let millis = move || wall_micros().saturating_sub(epoch) / 1_000;
    std::thread::spawn(move || {
        while !ticks_end.load(Ordering::SeqCst) {
            ticking.set_clock(START + ahead(millis(), step));
            std::thread::sleep(Duration::from_millis(1));
        }
    });
    let stall_bound = lay.seconds * 1_000;
    let numbers = [epoch, 2, lay.place, stall_bound, 2, lay.lag_micros, 0];
    let mut holder = Seat::spawn("inside", &dir, numbers);
    let mut seeker = Seat::spawn("later", &dir, [epoch, 20_000, 2, lay.calls, 0, 0, 0]);
    holder.tell("go");
    let claimed = holder.until("claimed", SET_UP);
    seeker.tell("go");
    let began = Instant::now();
    let bound = Duration::from_secs(lay.seconds + 45);
    let (mut verb, mut finished) = (None, None);
    let mut jobs: BTreeMap<Id, Job> = BTreeMap::new();
    let mut downs: BTreeMap<u64, (u64, u64)> = BTreeMap::new();
    let mut pushed = 0_u64;
    while began.elapsed() < bound {
        if verb.is_none() {
            verb = holder.until("verb", Duration::from_millis(2));
        }
        if let Some(line) = seeker.until("ended", Duration::from_millis(2)) {
            if line.contains("Finished") {
                finished = Some(Instant::now());
            }
            seeker.kept.push(line);
        }
        let now = millis();
        for (place, row) in backend.jobs().iter().enumerate() {
            let seen = Job {
                seen: now,
                ended: None,
            };
            let job = jobs.entry(row.id).or_insert(seen);
            let held_back = lay.held_job == place + 1 && now < lay.jump.0.saturating_add(1_000);
            if job.ended.is_some() || now < job.seen + lay.job_millis || held_back {
                continue;
            }
            if !row.held {
                job.ended = Some((now, "lost with its instance"));
                continue;
            }
            backend.append(row.id, b"the job's output\n");
            job.ended = Some((now, "not finished"));
            if backend.finish(row.id, b"done") {
                let _told_below = backend.results();
                seeker.tell(&format!("result {}", hex(row.id)));
                job.ended = Some((now, "finished"));
                pushed += 1;
            }
        }
        for row in backend.instances() {
            if !row.live {
                let clock = backend.clock().saturating_sub(START);
                downs.entry(row.handle).or_insert((now, clock));
            }
        }
        let settled = finished.is_some_and(|at| at.elapsed() > Duration::from_millis(1_500));
        if verb.is_some() && settled {
            break;
        }
    }
    let (instances, rows) = (backend.instances(), backend.jobs());
    let asked = backend.asked();
    over.store(true, Ordering::SeqCst);
    let (_, mut kept) = holder.end();
    kept.extend(claimed.iter().cloned());
    kept.extend(verb.iter().cloned());
    trace("holder", &kept);
    let (_, sought) = seeker.end();
    trace("seeker", &sought);
    let mut out = Vec::new();
    let mut spare = 0;
    for row in &instances {
        let on: Vec<String> = rows
            .iter()
            .filter(|job| job.handle == row.handle)
            .map(|job| hex(job.id))
            .collect();
        spare += usize::from(on.is_empty());
        let until = row.until.saturating_sub(START);
        let state = match downs.get(&row.handle) {
            Some((at, clock)) => format!("ended by {at}, the backend's clock at {clock}"),
            None => "live".to_owned(),
        };
        out.push(format!(
            "instance\t{}\tuntil {until}\t{state}\tjobs: {}",
            row.handle,
            on.join(" ")
        ));
    }
    for row in &rows {
        let job = jobs.get(&row.id);
        let seen = job.map_or(0, |job| job.seen);
        let ended = job.and_then(|job| job.ended);
        let ended = ended.map_or("running".to_owned(), |(at, how)| format!("{how} at {at}"));
        out.push(format!(
            "job\t{}\ton {}\tseen at {seen}\t{ended}\t{} bytes of output",
            hex(row.id),
            row.handle,
            row.output
        ));
    }
    let stall = first(&kept, "stall");
    let verb = verb.unwrap_or_default();
    let old = ports_of(&kept);
    let stale = old.iter().filter(|call| call.contains("| taken |")).count();
    let replies: Vec<String> = sought
        .iter()
        .filter(|line| line.starts_with("reply\t"))
        .map(|line| after(line))
        .collect();
    let runs = sought
        .iter()
        .filter(|line| line.starts_with("started"))
        .count();
    let done = rows.iter().filter(|job| job.finished).count();
    out.push(format!(
        "later\t{}\t{}\t{}\t{}\t{}\t{}\t{} {}\t{}\t{}\t{}\t{}\t{}\t{}\t{stale}\t{}\t{}\t{spare}\t{}\t{done}\t{pushed}\t{runs}\t{}\t{}\t{}\t{}\t{}\t{asked:?}",
        PLACES[lay.place as usize % PLACES.len()],
        lay.lag_micros,
        lay.ahead_millis,
        lay.behind_millis,
        lay.job_millis,
        lay.calls,
        lay.jump.0,
        lay.jump.1,
        claimed.map_or(0, |line| number(&line, 1)),
        number(&stall, 2),
        number(&stall, 3),
        field(&verb, 1),
        number(&verb, 3),
        old.join("; "),
        number(&first(&sought, "claimed"), 1),
        instances.len(),
        rows.len(),
        replies.join("; "),
        ports_of(&sought).join("; "),
        after(&first(&sought, "waits")),
        after(&first(&sought, "events")),
        after(&first(&sought, "task")),
    ));
    out.join("\n")
}

fn entries(observer: &Arc<dyn RecordStore>, label: &str) {
    let rows = observer.scan(RecordKind::TraceEntry).unwrap_or_default();
    let mut all: Vec<_> = rows
        .iter()
        .filter_map(|row| match row.record() {
            Record::TraceEntry(entry) => Some(entry.clone()),
            _ => None,
        })
        .collect();
    all.sort_by_key(|entry| (entry.created_at, format!("{:?}", entry.id)));
    let cell = |entry: &tod_core::records::TraceEntry| {
        let cost = entry.cost.billionths();
        format!("{:?} of run {:?}, cost {cost}", entry.kind, entry.run)
    };
    let last: Vec<String> = all.iter().rev().take(5).rev().map(cell).collect();
    println!("{label}\t{}\t{}", all.len(), last.join("; "));
}

/// With `follow` nonzero, the worker begins a run of its own half a second after its claim and makes one model call.
fn follows_on(kernel: &Kernel, lease: &Lease, observer: &Arc<dyn RecordStore>) {
    std::thread::sleep(Duration::from_millis(500));
    entries(observer, "found");
    let run = RunId::mint(at(), 0x931).expect("the start lies inside the id range");
    let begun = kernel.begin_run(lease, run, &[]).is_ok();
    let limit = Cost::from_billionths(u64::MAX);
    let asked = kernel.model_call(lease, run, &policy(), b"Answer in one line.\n", limit);
    println!("next\t{begun}\t{}", outcome(asked));
    entries(observer, "left");
}

pub fn takes(
    dir: &Path,
    [epoch, poll_micros, past_micros, follow, early, ..]: [u64; 7],
    ports: &Ports,
) {
    let (made, stop) = seat(dir, epoch, ports);
    let (task, scope, observer, wired) = {
        let backed = made.gate.backed().expect("a gate over the kernel");
        let world = backed.world();
        let (task, scope) = (world.tasks[ANA], world.scopes[ANA]);
        (task, scope, world.shelf.open(), world.shelf.ports())
    };
    let worker = WorkerId::mint(at(), 0x930).expect("the start lies inside the id range");
    let kernel = Kernel::new(wired, worker);
    begin(&stop);
    let held = observer.get(&RowKey::Task(task)).ok().flatten();
    let term = match held.map(|row| row.into_record()) {
        Some(Record::Task(row)) => row.lease_expires_at.map_or(0, |at| at.as_millis()),
        _ => 0,
    };
    let first = if early == 0 {
        term.saturating_sub(START + AHEAD) * 1_000 + past_micros
    } else {
        0
    };
    let micros = || wall_micros().saturating_sub(epoch);
    while micros() + 2_000 < first && !stop.load(Ordering::SeqCst) {
        std::thread::sleep(Duration::from_micros(500));
    }
    while micros() < first {
        std::hint::spin_loop();
    }
    let began = micros();
    let mut tries = 0_u64;
    while !stop.load(Ordering::SeqCst) {
        if let Ok(lease) = kernel.claim(task) {
            let token = lease.token.get();
            println!("claimed\t{}\t{token}\t{tries}\t{began}\t{first}", micros());
            if follow != 0 {
                follows_on(&kernel, &lease, &observer);
            }
            break;
        }
        tries += 1;
        std::thread::sleep(Duration::from_micros(poll_micros));
    }
    while !stop.load(Ordering::SeqCst) {
        std::thread::sleep(Duration::from_millis(20));
    }
    println!("rows\t{}", super::inside::rows(&observer, task, scope));
    println!("done");
}

pub const REBUILT_HEAD: &str = "rebuild\tturns of the run ahead of the call\tmicroseconds from the lease's term to the other worker's first try\tmicroseconds its claim is taken to last\tturns answered\tthe turn ahead of the call: microseconds from its start to the entry's commit\tfrom that commit to the adapter call\tthe call was due at, microseconds\tthe lease's term\tthe request entry's commit returned at\tthe adapter call began at\tthe other worker's first try began at\tits claim returned at\tits tries with no grant\tthe claim against the span from the entry's commit to the call\tthe task row's token state at the call's start\tthe adapter's answer\tthe verb's answer\tthe verb ended at, milliseconds\tbehind the verb: the task row\tthe spend row\ttrace entries\toperations\twaits\tnotes\tat the play's end, by the other worker: the task row\tthe spend row\ttrace entries\toperations\twaits\tnotes\tthe first and the last turn ahead of the call: the verb's answer\twith a call of the other worker's own: trace entries it found and the last five\twhether its run began, and its call's answer\ttrace entries behind its call and the last five\tthe turns ahead of the call: gets\tmicroseconds in gets\tin page reads\tcommits\tmicroseconds in commits";

pub fn rebuilt(
    root: &Path,
    [turns, past_micros, claim_micros, follow, early]: [u64; 5],
    ports: &Ports,
) -> String {
    let dir = root.join(format!("rebuilt-{}-{}", std::process::id(), wall_micros()));
    {
        let made = set(LAY, &Store::Kept(dir.clone()), ports);
        let Hands { peer, .. } = hands(&made.gate);
        let (second, _) = second_lease(&made);
        peer.cancel_task(second.task)
            .expect("the second task is cancelled");
        roomy(&made);
    }
    let epoch = wall_micros();
    let numbers = [epoch, 0, REBUILD, past_micros, 0, claim_micros, turns];
    let mut holder = Seat::spawn("inside", &dir, numbers);
    let poll = if early == 0 { 100 } else { 200 };
    let mut taker = Seat::spawn(
        "taker",
        &dir,
        [epoch, poll, past_micros, follow, early, 0, 0],
    );
    holder.tell("go");
    let claimed = holder.until("claimed", SET_UP);
    taker.tell("go");
    let verb = holder.until("verb", Duration::from_secs(90));
    std::thread::sleep(Duration::from_secs(1));
    let (_, mut kept) = holder.end();
    kept.extend(claimed.iter().cloned());
    let (_, took) = taker.end();
    let quiet: Vec<String> = kept
        .iter()
        .filter(|line| !line.starts_with("port\t"))
        .cloned()
        .collect();
    trace("holder", &quiet);
    trace("taker", &took);
    let marks = first(&kept, "entry");
    let (entry, called) = (number(&marks, 1), number(&marks, 2));
    let began = if entry > 0 && called >= entry {
        called
    } else {
        0
    };
    let mut calls = kept.iter().filter(|line| {
        line.starts_with("port\t") && field(line, 1) == MODEL_CALL && number(line, 6) == began
    });
    let call = calls.next_back().cloned().unwrap_or_default();
    let claim = first(&took, "claimed");
    let (taken, tries, tried) = (number(&claim, 1), number(&claim, 3), number(&claim, 4));
    let place = match (entry, began, taken) {
        (0, ..) => "no entry",
        (_, _, 0) => "no claim",
        (entry, _, taken) if taken < entry => "ahead of the entry",
        (_, 0, _) => "behind the entry, and no call began",
        (_, began, taken) if taken < began => "inside the span",
        _ => "behind the call's start",
    };
    let verb = verb.unwrap_or_default();
    let (turned, due) = (first(&kept, "turns"), first(&kept, "due"));
    format!(
        "rebuild\t{turns}\t{past_micros}\t{claim_micros}\t{}\t{}\t{}\t{}\t{}\t{entry}\t{began}\t{tried}\t{taken}\t{tries}\t{place}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
        number(&turned, 1),
        number(&turned, 3),
        number(&turned, 4),
        number(&due, 1),
        number(&due, 3),
        field(&call, 4),
        field(&call, 5),
        field(&verb, 1),
        number(&verb, 3),
        after_tabs(&first(&kept, "rows")),
        after_tabs(&first(&took, "rows")),
        turn_lines(&kept),
        after_tabs(&first(&took, "found")).replace('\t', ": "),
        after_tabs(&first(&took, "next")).replace('\t', ": "),
        after_tabs(&first(&took, "left")).replace('\t', ": "),
        after_tabs(&first(&kept, "spent")),
    )
}

fn after_tabs(line: &str) -> String {
    line.split('\t').skip(1).collect::<Vec<_>>().join("\t")
}

fn turn_lines(kept: &[String]) -> String {
    let turns = kept.iter().filter(|line| line.starts_with("turn\t"));
    let cells = turns.map(|line| after_tabs(line).replace('\t', ": "));
    cells.collect::<Vec<_>>().join("; ")
}
