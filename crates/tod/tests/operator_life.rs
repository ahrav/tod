#![cfg(all(
    target_os = "linux",
    feature = "intake-spool",
    feature = "host-os",
    feature = "destination-file",
    feature = "listener-https"
))]

#[path = "service/support.rs"]
mod support;

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom, Write};
use std::os::unix::fs::MetadataExt;
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use tod::serve::Host;
use tod::serve::host::HostFns;
use tod::serve::layout::SPOOL;
use tod::serve::run::{Stepped, Wait, Woke};
use tod::serve::stop::Stop;
use tod::stores;
use tod_core::ports::blob_store::BlobStore;
use tod_core::ports::intake::Arrival;
use tod_core::records::{DeliveryKey, EventKind, EventStatus, TaskState};
use tod_intake_spool::IntakeSpool;
use tod_kernel::PassKind;

use support::{Case, Child, OUT};

const TOD: &str = env!("CARGO_BIN_EXE_tod");

const CHILD: &str = "child";

const UP: &str = "up";

const NOTES: &str = "TOD_LIFE_NOTES";

const BASE: &str = "TOD_LIFE_BASE";

const KEEP: &str = "TOD_LIFE_KEEP";

const TICK: Duration = Duration::from_millis(250);

const LIFE: Duration = Duration::from_secs(4 * 3_600);

const STALL: Duration = Duration::from_secs(300);

const CHUNK: u64 = 64;

const RANGE: u64 = 1 << 20;

const ABSENT: &str = "00000000000000000000000000000001";

const WHOLE: (&str, u64) = ("TOD_LIFE_WHOLE", 512);

const YOUNG: (&str, u64) = ("TOD_LIFE_YOUNG", 32);

const SLICE: (&str, u64) = ("TOD_LIFE_SLICE", 64);

const AHEAD: (&str, u64) = ("TOD_LIFE_AHEAD", 384);

const ROUNDS: (&str, u64) = ("TOD_LIFE_ROUNDS", 2);

const NEW: (&str, u64) = ("TOD_LIFE_NEW", 64);

const UNTIL: (&str, u64) = ("TOD_LIFE_UNTIL_MS", 0);

fn knob((name, default): (&str, u64)) -> u64 {
    let set = std::env::var(name).ok();
    set.and_then(|text| text.parse().ok()).unwrap_or(default)
}

fn now_ms() -> u64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    let since = since.expect("a clock behind 1970");
    u64::try_from(since.as_millis()).expect("a time in milliseconds")
}

fn micros(length: Duration) -> u64 {
    u64::try_from(length.as_micros()).expect("a length in microseconds")
}

fn note(file: &mut File, text: &str) {
    let line = format!("{} {text}\n", now_ms());
    let _ = file.write_all(line.as_bytes());
}

#[test]
fn child() {
    let Some((_, words)) = support::role() else {
        return;
    };
    let root = std::env::current_dir().expect("the child's working directory");
    let notes = std::env::var(NOTES).expect("the parent names the notes file");
    let base = std::env::var(BASE).ok().and_then(|text| text.parse().ok());
    let open = || {
        let mut options = File::options();
        let file = options.create(true).append(true).open(&notes);
        file.expect("the notes file opens")
    };
    let runs = Arc::new(AtomicU64::new(base.unwrap_or(0)));
    let others = Arc::new(AtomicU64::new(0));
    let (told, told_others) = (Arc::clone(&runs), Arc::clone(&others));
    let mut ticks = open();
    std::thread::spawn(move || {
        loop {
            let (runs, others) = (
                told.load(Ordering::SeqCst),
                told_others.load(Ordering::SeqCst),
            );
            note(&mut ticks, &format!("runs {runs} {others}"));
            std::thread::sleep(TICK);
        }
    });
    let (mut waits, mut waited) = (open(), false);
    let wait: Wait = Box::new(move |period| {
        if !waited {
            note(&mut waits, "first-wait");
            waited = true;
        }
        std::thread::sleep(period);
        Woke::Again
    });
    let stops = support::stops(move |stop| {
        if let Stop::Stepped(Stepped::Passed(pass)) = stop
            && let PassKind::Ended(cause) = &pass.did
        {
            let finished = format!("{cause:?}") == "Finished";
            let count = if finished { &runs } else { &others };
            count.fetch_add(1, Ordering::SeqCst);
        }
    });
    let host = Host {
        store_clock: tod::load::host_clock(),
        wait,
        stops,
        fns: HostFns::system(),
        read_deadline: tod::serve::READ_DEADLINE,
        read_wait: Box::new(tod_reference_reader::Ended::within),
    };
    let (references, client) = support::given();
    note(&mut open(), "entry");
    let status = tod::serve::entry(words, &root, host, references, &client);
    std::process::exit(i32::from(status));
}

#[derive(Default)]
struct Notes {
    path: PathBuf,
    offset: u64,
    cut: String,
    runs: u64,
    others: u64,
    at: u64,
    entry: Option<u64>,
    first_wait: Option<u64>,
    seen: Vec<(u64, u64)>,
}

impl Notes {
    fn of(path: PathBuf) -> Self {
        Self {
            path,
            ..Self::default()
        }
    }

    fn pull(&mut self) {
        let Ok(mut file) = File::open(&self.path) else {
            return;
        };
        let mut text = String::new();
        let sought = file.seek(SeekFrom::Start(self.offset)).is_ok();
        if !sought || file.read_to_string(&mut text).is_err() {
            return;
        }
        self.offset += text.len() as u64;
        let joined = std::mem::take(&mut self.cut) + &text;
        let whole = joined.rfind('\n').map_or(0, |end| end + 1);
        self.cut = joined[whole..].to_owned();
        for line in joined[..whole].lines() {
            self.line(line);
        }
    }

    fn line(&mut self, line: &str) {
        let mut words = line.split(' ');
        let Some(at) = words.next().and_then(|at| at.parse::<u64>().ok()) else {
            return;
        };
        let number = |word: Option<&str>| word.and_then(|word| word.parse::<u64>().ok());
        match words.next() {
            Some("runs") => {
                let (Some(runs), Some(others)) = (number(words.next()), number(words.next()))
                else {
                    return;
                };
                (self.runs, self.others, self.at) = (runs, others, at);
                self.seen.push((at, runs));
            }
            Some("entry") => self.entry = Some(at),
            Some("first-wait") => self.first_wait = Some(at),
            _ => {}
        }
    }

    fn until(&mut self, what: &str, live: &mut Live, found: impl Fn(&Self) -> bool) {
        let began = Instant::now();
        loop {
            self.pull();
            if found(self) {
                return;
            }
            assert!(live.child.running(), "{what}: the service ended");
            assert!(began.elapsed() < STALL, "{what}: not within {STALL:?}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}

struct Live {
    child: Child,
    spawned: u64,
    lined: u64,
    _stand_in: support::StandIn,
}

fn start(root: &Path, notes: &Path, base: u64) -> Live {
    let stand_in = support::StandIn::serving(&support::keys());
    let mut command = support::rerun(CHILD, UP, root, &support::LINE);
    support::give(&mut command, &stand_in, &support::references());
    command
        .env(NOTES, notes)
        .env(BASE, base.to_string())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let spawned = now_ms();
    let mut child = Child::within(command, UP, LIFE);
    loop {
        let line = child.read_line(OUT, "");
        let line = line.unwrap_or_else(|stopped| panic!("the start: {}", stopped.why));
        if support::started(&line).is_some() {
            let lined = now_ms();
            return Live {
                child,
                spawned,
                lined,
                _stand_in: stand_in,
            };
        }
    }
}

fn stop(mut live: Live) -> u64 {
    let began = Instant::now();
    assert!(live.child.signal(support::SIGTERM), "the signal is sent");
    let ran = live.child.ended();
    let took = micros(began.elapsed());
    let (signal, code) = (ran.status.signal(), ran.status.code());
    assert_eq!(
        (signal, code),
        (Some(support::SIGTERM), None),
        "the stop: {}",
        ran.status
    );
    took
}

struct Said {
    code: Option<i32>,
    out: String,
    err: String,
    took: u64,
}

fn say(word: &str, data: &Path, rest: &[&str]) -> Said {
    let mut command = Command::new(TOD);
    command.arg(word).arg(data).args(rest).stdin(Stdio::null());
    let began = Instant::now();
    let output = command.output().expect("the built binary runs");
    let took = micros(began.elapsed());
    let shown = data.to_str().expect("a UTF-8 case path");
    let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).replace(shown, "<data>");
    Said {
        code: output.status.code(),
        out: text(&output.stdout),
        err: text(&output.stderr),
        took,
    }
}

fn field<'a>(text: &'a str, name: &str) -> &'a str {
    let found = text
        .split_whitespace()
        .find_map(|word| word.strip_prefix(name));
    found.unwrap_or("-")
}

fn files_of(dir: &Path, found: &mut Vec<PathBuf>) {
    let Ok(listing) = fs::read_dir(dir) else {
        return;
    };
    for entry in listing.flatten() {
        let path = entry.path();
        match fs::symlink_metadata(&path) {
            Ok(read) if read.is_dir() => files_of(&path, found),
            Ok(_) => found.push(path),
            Err(_) => {}
        }
    }
}

fn sizes(root: &Path) -> BTreeMap<String, (u64, u64)> {
    let mut found = Vec::new();
    files_of(root, &mut found);
    let mut sizes = BTreeMap::new();
    for path in found {
        let Ok(read) = fs::symlink_metadata(&path) else {
            continue;
        };
        let name = path.strip_prefix(root).unwrap_or(&path);
        let name = name.to_string_lossy().into_owned();
        sizes.insert(name, (read.len(), read.blocks() * 512));
    }
    sizes
}

fn totals(sizes: &BTreeMap<String, (u64, u64)>) -> String {
    let len: u64 = sizes.values().map(|(len, _)| len).sum();
    let alloc: u64 = sizes.values().map(|(_, alloc)| alloc).sum();
    format!("files={} len={len} alloc={alloc}", sizes.len())
}

fn listed(mark: u64, place: &str, root: &Path) {
    let sizes = sizes(root);
    for (name, (len, alloc)) in &sizes {
        println!("file: mark={mark} place={place} path={name} len={len} alloc={alloc}");
    }
    println!("bytes: mark={mark} place={place} {}", totals(&sizes));
}

fn proc_kb(text: &str, name: &str) -> u64 {
    let line = text.lines().find(|line| line.starts_with(name));
    let value = line.and_then(|line| line.split_whitespace().nth(1));
    value.and_then(|value| value.parse().ok()).unwrap_or(0)
}

fn process(pid: u32) -> String {
    let text = fs::read_to_string(format!("/proc/{pid}/status")).unwrap_or_default();
    let fds = fs::read_dir(format!("/proc/{pid}/fd")).map_or(0, Iterator::count);
    format!(
        "rss_kb={} anon_kb={} hwm_kb={} threads={} fds={fds}",
        proc_kb(&text, "VmRSS:"),
        proc_kb(&text, "RssAnon:"),
        proc_kb(&text, "VmHWM:"),
        proc_kb(&text, "Threads:"),
    )
}

fn arrival(id: &str) -> Arrival {
    let text = "b".repeat(64);
    let envelope = format!(
        r#"{{"v":1,"feed":"mail","port":"p","source":"s","id":"{id}","at":1,"body":"{text}"}}"#
    );
    let key = DeliveryKey::new(id).expect("a delivery key");
    let kind = EventKind::new("feed.mail").expect("an event kind");
    Arrival::new(key, kind, Vec::new(), envelope.into_bytes())
}

fn key(nth: u64) -> String {
    format!("k{nth:07}")
}

fn rows(mark: u64, place: &str, data: &Path, arrivals: u64, new: &[String]) -> bool {
    let began = Instant::now();
    let opened = stores::open_on(data, tod::load::host_clock()).expect("the stores open");
    let open_ms = began.elapsed().as_millis();
    let events = support::events(&opened.records);
    let tasks = support::tasks(&opened.records);
    let scan_ms = began.elapsed().as_millis();
    let done = |task: &&tod_core::records::Task| task.state == TaskState::Done;
    let done: BTreeSet<String> = tasks
        .iter()
        .filter(done)
        .map(|task| task.id.to_string())
        .collect();
    let mut keys: BTreeMap<&str, usize> = BTreeMap::new();
    let (mut unhandled, mut unbound, mut unheld) = (0, 0, 0);
    for event in &events {
        *keys.entry(event.delivery_id.key().as_str()).or_default() += 1;
        unhandled += usize::from(event.status != EventStatus::Handled);
        let task = event.task.map(|id| id.to_string());
        unbound += usize::from(!task.is_some_and(|id| done.contains(&id)));
        let stored = opened.blobs.get(event.compartment, &event.payload_hash);
        unheld += usize::from(!matches!(stored, Ok(Some(_))));
    }
    let doubled = keys.values().filter(|count| **count > 1).count();
    let fed = (0..arrivals).map(key).chain(new.iter().cloned());
    let missing = fed.filter(|id| !keys.contains_key(id.as_str())).count();
    let asked = usize::try_from(arrivals).expect("a count") + new.len();
    let (events, tasks, done) = (events.len(), tasks.len(), done.len());
    println!(
        "rows: mark={mark} place={place} arrivals={asked} events={events} tasks={tasks} done={done} \
         unhandled={unhandled} unbound={unbound} unheld={unheld} doubled={doubled} missing={missing} \
         open_ms={open_ms} scan_ms={scan_ms} read_ms={}",
        began.elapsed().as_millis()
    );
    let faults = [unhandled, unbound, unheld, doubled, missing];
    faults.iter().all(|count| *count == 0) && (events, tasks, done) == (asked, asked, asked)
}

struct Producer {
    dir: PathBuf,
    spool: Option<IntakeSpool>,
    fed: u64,
    spent: Duration,
    counted: u64,
}

impl Producer {
    fn handle(&mut self) -> &IntakeSpool {
        let dir = &self.dir;
        let open = || IntakeSpool::open(dir).expect("the case's spool handle");
        self.spool.get_or_insert_with(open)
    }

    fn append(&mut self, count: u64) {
        for _ in 0..count {
            let id = key(self.fed);
            let began = Instant::now();
            let appended = self.handle().append(&support::source(), &arrival(&id));
            self.spent += began.elapsed();
            if let Err(refused) = appended {
                panic!("the append of {id} is refused: {refused:?}");
            }
            self.fed += 1;
            self.counted += 1;
        }
    }

    fn left(&mut self) -> String {
        let left = self.handle().left(&support::source());
        left.map_or_else(|error| format!("{error:?}"), |left| left.to_string())
    }

    fn close(&mut self) {
        self.spool = None;
    }
}

struct Walk {
    root: PathBuf,
    data: PathBuf,
    side: PathBuf,
    notes: Notes,
    producer: Producer,
    live: Option<Live>,
    began: u64,
    slice: u64,
    next: u64,
    active: u64,
    from: u64,
    rounds: u64,
}

impl Walk {
    fn over(root: &Path, side: &Path) -> Self {
        let data = root.join("var/tod/data");
        let producer = Producer {
            dir: data.join(SPOOL),
            spool: None,
            fed: 0,
            spent: Duration::ZERO,
            counted: 0,
        };
        let slice = knob(SLICE).max(1);
        Self {
            root: root.to_path_buf(),
            data,
            side: side.to_path_buf(),
            notes: Notes::of(side.join("root.notes")),
            producer,
            live: None,
            began: now_ms(),
            slice,
            next: slice,
            active: 0,
            from: now_ms(),
            rounds: knob(ROUNDS).max(1),
        }
    }

    fn pid(&self) -> u32 {
        self.live.as_ref().map_or(0, |live| live.child.id())
    }

    fn begin(&mut self, mark: u64, place: &str, rested: bool) -> Live {
        self.notes.pull();
        (self.notes.entry, self.notes.first_wait) = (None, None);
        let mut live = start(&self.root, &self.notes.path, self.notes.runs);
        let entered = |notes: &Notes| notes.entry.is_some();
        self.notes.until("the entry's note", &mut live, entered);
        if rested {
            let waited = |notes: &Notes| notes.first_wait.is_some();
            self.notes.until("the first wait", &mut live, waited);
        }
        started(mark, place, &live, &self.notes);
        live
    }

    fn slices(&mut self) {
        for (at, runs) in std::mem::take(&mut self.notes.seen) {
            while runs >= self.next {
                let took = (self.active + at.saturating_sub(self.from)).max(1);
                let tenths = self.slice * 10_000 / took;
                let appends = self.producer.counted;
                println!(
                    "slice: nth={} ended={} at_s={} took_ms={took} a_second={}.{} appends={appends} \
                     append_us={} {} {}",
                    self.next / self.slice,
                    self.next,
                    at.saturating_sub(self.began) / 1_000,
                    tenths / 10,
                    tenths % 10,
                    micros(self.producer.spent) / appends.max(1),
                    process(self.pid()),
                    totals(&sizes(&self.root)),
                );
                (self.active, self.from, self.next) = (0, at, self.next + self.slice);
                (self.producer.spent, self.producer.counted) = (Duration::ZERO, 0);
            }
        }
    }

    fn feed_to(&mut self, mark: u64, until: u64) -> u64 {
        let ahead = knob(AHEAD).max(1);
        let mut target = mark;
        let mut moved = (self.notes.runs, Instant::now());
        loop {
            self.notes.pull();
            self.slices();
            let (fed, ended) = (self.producer.fed, self.notes.runs);
            if ended != moved.0 {
                moved = (ended, Instant::now());
            }
            if until != 0 && now_ms() >= until && fed < target {
                println!("cut: fed={fed} of={target} ended={ended}");
                target = fed;
            }
            if fed == target && ended >= target {
                self.active += self.notes.at.saturating_sub(self.from);
                self.from = self.notes.at;
                return target;
            }
            let live = self.live.as_mut().expect("a live service");
            assert!(
                live.child.running(),
                "the service ended by itself at {ended} of {fed}"
            );
            assert!(
                moved.1.elapsed() < STALL,
                "no run ended within {STALL:?} at {ended} of {fed}"
            );
            let room = ahead.saturating_sub(fed.saturating_sub(ended));
            let room = room.min(target - fed).min(CHUNK);
            if room == 0 {
                std::thread::sleep(Duration::from_millis(20));
            } else {
                self.producer.append(room);
            }
        }
    }

    fn words(&self, mark: u64) {
        let none: &[&str] = &[];
        let absent: &[&str] = &[ABSENT];
        let words = [
            ("status", none, 0),
            ("pause", none, 0),
            ("resume", none, 0),
            ("cancel", absent, 1),
        ];
        for nth in 0..self.rounds {
            for (word, rest, code) in words {
                let said = said(mark, "stopped", word, nth, &self.data, rest, code);
                if word == "status" && nth == 0 {
                    for line in said.out.lines() {
                        println!("status-line: mark={mark} {line}");
                    }
                }
            }
        }
    }

    fn copy(&self, mark: u64) {
        let case = Case::new("life-copy");
        let began = Instant::now();
        let mut command = Command::new("cp");
        command.arg("-a").arg(self.root.join(".")).arg(case.root());
        let copied = command.status().expect("cp runs");
        let took = began.elapsed().as_millis();
        assert!(copied.success(), "the copy at {mark}: {copied}");
        println!("copy: mark={mark} took_ms={took}");
        listed(mark, "copy", case.root());
        let data = case.root().join("var/tod/data");
        let mut notes = Notes::of(self.side.join(format!("copy-{mark}.notes")));
        let mut live = start(case.root(), &notes.path, 0);
        let waited = |notes: &Notes| notes.first_wait.is_some();
        notes.until("the copy's first wait", &mut live, waited);
        started(mark, "copy", &live, &notes);
        said(mark, "beside-copy", "status", 0, &data, &[], 3);
        let new = (0..knob(NEW)).map(|nth| format!("c{mark}-{nth:04}"));
        let new: Vec<String> = new.collect();
        let spool = IntakeSpool::open(&data.join(SPOOL)).expect("the copy's spool handle");
        let began = Instant::now();
        for id in &new {
            let appended = spool.append(&support::source(), &arrival(id));
            appended.expect("the copy's append returns");
        }
        drop(spool);
        let count = new.len() as u64;
        let handled = |notes: &Notes| notes.runs >= count;
        notes.until("the copy's new arrivals", &mut live, handled);
        let took = began.elapsed().as_millis();
        println!("copy-new: mark={mark} arrivals={count} handled_ms={took}");
        std::thread::sleep(Duration::from_millis(1_000));
        println!("stop: mark={mark} place=copy nth=0 took_us={}", stop(live));
        let said = said(mark, "stopped-copy", "status", 0, &data, &[], 0);
        let source = said.out.lines().find(|line| line.starts_with("source="));
        let source = source.unwrap_or("-");
        let (state, pending) = (field(source, "state="), field(source, "pending="));
        let position = field(source, "position=");
        println!("copy-status: mark={mark} state={state} pending={pending} position={position}");
        assert_eq!((state, pending), ("quiet", "0"), "the copy at {mark}");
        assert!(rows(mark, "copy", &data, mark, &new), "the copy's rows");
        case.finish();
    }

    fn read(&mut self, next: Option<u64>) {
        let mark = self.producer.fed;
        std::thread::sleep(Duration::from_millis(1_000));
        self.notes.pull();
        let (ended, others) = (self.notes.runs, self.notes.others);
        let left = self.producer.left();
        println!(
            "mark: arrivals={mark} at_s={} ended={ended} others={others} left={left} {}",
            now_ms().saturating_sub(self.began) / 1_000,
            process(self.pid()),
        );
        assert_eq!((ended, others), (mark, 0), "the runs at {mark}");
        assert_eq!(left, (RANGE - mark).to_string(), "the range at {mark}");
        for nth in 0..self.rounds {
            said(mark, "beside", "status", nth, &self.data, &[], 3);
        }
        listed(mark, "root", &self.root);
        self.producer.close();
        let live = self.live.take().expect("a live service");
        println!("stop: mark={mark} place=root nth=0 took_us={}", stop(live));
        self.words(mark);
        self.copy(mark);
        for nth in 1..self.rounds {
            let live = self.begin(mark, "rested", true);
            std::thread::sleep(Duration::from_millis(200));
            println!(
                "stop: mark={mark} place=root nth={nth} took_us={}",
                stop(live)
            );
        }
        listed(mark, "stopped", &self.root);
        let Some(next) = next else {
            return;
        };
        self.producer.append(knob(AHEAD).max(1).min(next - mark));
        let live = self.begin(mark, "backlog", false);
        self.from = live.lined;
        self.live = Some(live);
    }
}

fn started(mark: u64, place: &str, live: &Live, notes: &Notes) {
    let entry = notes.entry.unwrap_or(live.spawned);
    let waited = notes.first_wait.map(|at| at.saturating_sub(entry));
    let waited = waited.map_or_else(|| "-".to_owned(), |took| took.to_string());
    println!(
        "start: mark={mark} place={place} spawn_to_line_ms={} spawn_to_entry_ms={} \
         entry_to_line_ms={} entry_to_first_wait_ms={waited}",
        live.lined.saturating_sub(live.spawned),
        entry.saturating_sub(live.spawned),
        live.lined.saturating_sub(entry),
    );
}

fn said(
    mark: u64,
    place: &str,
    word: &str,
    nth: u64,
    data: &Path,
    rest: &[&str],
    code: i32,
) -> Said {
    let said = say(word, data, rest);
    println!(
        "word: mark={mark} place={place} word={word} nth={nth} code={:?} took_us={} out_lines={} err={:?}",
        said.code,
        said.took,
        said.out.lines().count(),
        said.err.trim_end(),
    );
    assert_eq!(said.code, Some(code), "tod {word}, {place}, at {mark}");
    said
}

#[test]
fn a_root_takes_its_planned_arrivals_and_answers_at_each_mark_as_a_young_root_does() {
    let whole = knob(WHOLE).max(8);
    let mut marks = vec![knob(YOUNG), whole / 8, whole / 4, whole / 2, whole];
    marks.retain(|mark| (1..=whole).contains(mark));
    marks.sort_unstable();
    marks.dedup();
    let until = knob(UNTIL);
    let (case, side) = (Case::new("life-root"), Case::new("life-notes"));
    let mut walk = Walk::over(case.root(), side.root());
    let profile = if cfg!(debug_assertions) {
        "debug"
    } else {
        "release"
    };
    println!(
        "life: root={} marks={marks:?} slice={} ahead={} rounds={} new={} until_ms={until} \
         profile={profile} began_ms={}",
        case.root().display(),
        walk.slice,
        knob(AHEAD),
        walk.rounds,
        knob(NEW),
        walk.began,
    );
    let live = walk.begin(0, "first", true);
    listed(0, "first", case.root());
    (walk.live, walk.from) = (Some(live), now_ms());
    for (nth, mark) in marks.iter().enumerate() {
        let reached = walk.feed_to(*mark, until);
        let next = marks.get(nth + 1).filter(|_| reached == *mark);
        walk.read(next.copied());
        if next.is_none() {
            break;
        }
    }
    let mark = walk.producer.fed;
    assert!(rows(mark, "root", &walk.data, mark, &[]), "the root's rows");
    println!(
        "life: ended arrivals={mark} of={whole} at_s={}",
        now_ms().saturating_sub(walk.began) / 1_000
    );
    if std::env::var_os(KEEP).is_none() {
        case.finish();
        side.finish();
    }
}

const KEPT: &str = "TOD_LIFE_KEPT";

const IDLE_S: (&str, u64) = ("TOD_LIFE_IDLE_S", 6);

const STARTS: (&str, u64) = ("TOD_LIFE_STARTS", 2);

fn cpu_ticks(pid: u32) -> (u64, u64) {
    let stat = fs::read_to_string(format!("/proc/{pid}/stat")).unwrap_or_default();
    let fields = stat.rsplit_once(')').map_or("", |(_, fields)| fields);
    let fields: Vec<&str> = fields.split_whitespace().collect();
    let ticks = |at: usize| fields.get(at).and_then(|field| field.parse().ok());
    (ticks(11).unwrap_or(0), ticks(12).unwrap_or(0))
}

fn wrote(pid: u32) -> u64 {
    let io = fs::read_to_string(format!("/proc/{pid}/io")).unwrap_or_default();
    proc_kb(&io, "write_bytes:")
}

fn idle(case: &Case, notes: &mut Notes) {
    (notes.entry, notes.first_wait) = (None, None);
    let mut live = start(case.root(), &notes.path, 0);
    let waited = |notes: &Notes| notes.first_wait.is_some();
    notes.until("the first wait", &mut live, waited);
    started(0, "idle", &live, notes);
    let pid = live.child.id();
    let (began, mut ticks, mut bytes) = (Instant::now(), cpu_ticks(pid), wrote(pid));
    for nth in 0..knob(IDLE_S).div_ceil(5) {
        std::thread::sleep(Duration::from_secs(5));
        let (now, written) = (cpu_ticks(pid), wrote(pid));
        println!(
            "idle: nth={nth} at_s={} user_ticks={} system_ticks={} wrote_bytes={} {} {}",
            began.elapsed().as_secs(),
            now.0 - ticks.0,
            now.1 - ticks.1,
            written.saturating_sub(bytes),
            process(pid),
            totals(&sizes(case.root())),
        );
        (ticks, bytes) = (now, written);
    }
    assert!(live.child.running(), "the idle service ended by itself");
    notes.pull();
    assert_eq!(notes.others, 0, "an idle service ends no run");
    println!("stop: mark=0 place=idle nth=0 took_us={}", stop(live));
}

#[test]
fn a_service_starts_stops_and_idles_on_a_fresh_root_or_on_a_copy_of_a_kept_root() {
    let (case, side) = (Case::new("life-kept"), Case::new("life-kept-notes"));
    if let Some(kept) = std::env::var_os(KEPT) {
        let began = Instant::now();
        let mut command = Command::new("cp");
        command.arg("-a").arg(Path::new(&kept).join("."));
        let copied = command.arg(case.root()).status().expect("cp runs");
        assert!(copied.success(), "the copy of the kept root: {copied}");
        println!("kept-copy: took_ms={}", began.elapsed().as_millis());
    }
    let data = case.root().join("var/tod/data");
    let mut notes = Notes::of(side.root().join("kept.notes"));
    let none: &[&str] = &[];
    let absent: &[&str] = &[ABSENT];
    for nth in 0..knob(STARTS) {
        (notes.entry, notes.first_wait) = (None, None);
        let mut live = start(case.root(), &notes.path, 0);
        let waited = |notes: &Notes| notes.first_wait.is_some();
        notes.until("the first wait", &mut live, waited);
        started(0, "kept", &live, &notes);
        std::thread::sleep(Duration::from_millis(200));
        println!("stop: mark=0 place=kept nth={nth} took_us={}", stop(live));
        said(0, "kept-behind-a-stop", "status", nth, &data, none, 0);
        said(0, "kept", "status", nth, &data, none, 0);
        said(0, "kept", "pause", nth, &data, none, 0);
        said(0, "kept", "resume", nth, &data, none, 0);
        said(0, "kept", "cancel", nth, &data, absent, 1);
    }
    listed(0, "kept", case.root());
    idle(&case, &mut notes);
    let said = said(0, "kept-behind-the-idle", "status", 0, &data, none, 0);
    let source = said.out.lines().find(|line| line.starts_with("source="));
    let source = source.unwrap_or("-");
    let (state, pending) = (field(source, "state="), field(source, "pending="));
    println!("kept-status: state={state} pending={pending}");
    assert_eq!((state, pending), ("quiet", "0"), "the root behind the idle");
    case.finish();
    side.finish();
}
