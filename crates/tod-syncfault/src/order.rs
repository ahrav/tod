use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, OpenOptions};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::ports::clock::InMemoryClock;
use tod_core::ports::compute::InMemoryCompute;
use tod_core::ports::destination::InMemoryDestination;
use tod_core::ports::entropy::InMemoryEntropy;
use tod_core::ports::intake::Arrival;
use tod_core::ports::model_access::InMemoryModelAccess;
use tod_core::ports::record_store::{
    Expect, IndexEntry, PageLimit, Record, RecordKind, Transaction,
};
use tod_core::ports::sandbox::InMemorySandbox;
use tod_core::ports::wiring::Ports;
use tod_core::records::{
    CompartmentId, DeliveryId, DeliveryKey, EventId, EventKind, Key, Position, ScopeId,
    SourceCursor, SourceId, Timestamp, WorkerId,
};
use tod_intake_spool::{EXHAUSTED, FILE_FULL, IntakeSpool};
use tod_kernel::Kernel;

const AT: u64 = 1_700_000_000_000;
const SOURCES: usize = 4;
const HOUR: u64 = 3_600_000;

thread_local! {
    /// `THREAD` identifies the calling thread by its kernel TID, or holds `?` if lookup fails.
    static THREAD: String = fs::read_link("/proc/thread-self").map_or_else(
        |_| "?".to_owned(),
        |path| path.file_name().map_or_else(|| "?".to_owned(), |name| name.to_string_lossy().into_owned()),
    );
}

struct Plan {
    totals: [u64; SOURCES],
    fill: u64,
    payload: usize,
    hold: bool,
}

struct Shared {
    dir: PathBuf,
    log: Mutex<fs::File>,
    step: Option<PathBuf>,
    current: AtomicUsize,
    routed: [AtomicUsize; SOURCES],
    exhausted: AtomicUsize,
    full: AtomicU64,
    window: AtomicBool,
    stop: AtomicBool,
    taken: AtomicU64,
    trace: bool,
    /// After writing each `A\t` line, the logger holds the log lock until `mark` exits. It passes the
    /// updated log length in bytes as the sole argument.
    mark: Option<PathBuf>,
}

fn source(index: usize) -> SourceId {
    SourceId::new(&format!("feed-{index}")).expect("a valid source")
}

fn spool_dir(dir: &Path, index: usize) -> PathBuf {
    dir.join(format!("spool-{index}"))
}

impl Shared {
    fn line(&self, text: &str) {
        let thread = if self.trace {
            THREAD.with(|thread| format!("\t@{thread}"))
        } else {
            String::new()
        };
        let mut file = self.log.lock().expect("the log's lock");
        file.write_all(format!("{text}{thread}\n").as_bytes())
            .expect("write a line of the log");
        if let (Some(program), true) = (&self.mark, text.starts_with("A\t")) {
            let length = file.metadata().expect("read the log's length").len();
            let ran = std::process::Command::new(program)
                .arg(length.to_string())
                .status();
            assert!(ran.is_ok_and(|status| status.success()), "the mark program");
        }
    }

    fn fatal(&self, who: &str, error: &dyn std::fmt::Debug) -> ! {
        let text = format!("{error:?}").replace(['\t', '\n'], " ");
        self.line(&format!("E\t{who}\t{text}"));
        std::process::exit(1);
    }

    fn step(&self, word: &str) {
        if let Some(path) = &self.step {
            fs::write(path, word).expect("write the step");
        }
    }

    fn opening(&self, word: &str) {
        if self.trace {
            self.step(word);
        }
    }
}

fn ports(dir: &Path, intake: Arc<IntakeSpool>, fresh: bool) -> Result<Ports, String> {
    let root = dir.join("stores");
    let stores = if fresh {
        tod::stores::create(&root)
    } else {
        tod::stores::open(&root)
    };
    let stores = stores.map_err(|error| format!("{error:?}"))?;
    let compute = Arc::new(InMemoryCompute::default());
    let now = tod_store_sqlite::system_clock();
    Ok(Ports {
        record_store: Arc::new(stores.records),
        blob_store: Arc::new(stores.blobs),
        clock: Arc::new(InMemoryClock::new(now)),
        entropy: Arc::new(InMemoryEntropy::new(u64::from(std::process::id()))),
        intake: intake as _,
        destination: Arc::new(InMemoryDestination::new()),
        sandbox: Arc::new(InMemorySandbox::new(compute.clone())),
        compute,
        model_access: Arc::new(InMemoryModelAccess::default()),
    })
}

fn register(ports: &Ports) -> Result<(), String> {
    let created = ports
        .record_store
        .now()
        .map_err(|error| format!("{error:?}"))?;
    let mut cursors = Transaction::new();
    for index in 0..SOURCES {
        let scope =
            ScopeId::mint(Timestamp::from_millis(AT), index as u128 + 1).expect("a scope id");
        let compartment = CompartmentId::of(scope);
        let cursor = SourceCursor::new(source(index), HOUR, scope, compartment, created);
        cursors = cursors.put(Record::SourceCursor(cursor), Expect::Absent);
    }
    ports
        .record_store
        .commit(cursors)
        .map_err(|error| format!("{error:?}"))
}

fn kernel_over(ports: &Ports, spool: Arc<IntakeSpool>) -> Kernel {
    let mut ports = ports.clone();
    ports.intake = spool as _;
    let draw = u128::from(std::process::id());
    let worker = WorkerId::mint(Timestamp::from_millis(AT), draw).expect("a worker id");
    Kernel::new(ports, worker)
}

fn arrival(plan: &Plan, index: usize, n: u64) -> Arrival {
    let key = DeliveryKey::new(&format!("feed-{index}/{n:08}")).expect("a valid key");
    let kind = EventKind::new("note").expect("a valid kind");
    let mut payload = vec![b'p'; plan.payload];
    if plan.payload <= 4096 && (index > 0 || n >= plan.fill) {
        let text = format!("{index}/{n:08} ");
        let len = text.len().min(payload.len());
        payload[..len].copy_from_slice(&text.as_bytes()[..len]);
    }
    Arrival::new(key, kind, Vec::new(), payload)
}

fn busy(error: &PortError) -> bool {
    error.kind() == PortErrorKind::Unavailable && error.detail().ends_with("code 5")
}

fn produce(shared: &Arc<Shared>, plan: &Arc<Plan>, index: usize, from: u64) {
    let name = source(index);
    let who = format!("producer-{index}");
    let mut held: Option<(usize, IntakeSpool)> = None;
    for n in from..plan.totals[index] {
        if index == 0 && n == plan.fill && !shared.window.swap(true, Ordering::SeqCst) {
            shared.line(&format!("P\t{index}\t{n}"));
            shared.step("window");
        }
        while index > 0 && !shared.window.load(Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(1));
        }
        let arrival = arrival(plan, index, n);
        loop {
            let at = shared.current.load(Ordering::SeqCst);
            shared.routed[index].store(at, Ordering::SeqCst);
            if shared.current.load(Ordering::SeqCst) != at {
                continue;
            }
            if held.as_ref().is_none_or(|(open, _)| *open != at) {
                drop(held.take());
                let opened = IntakeSpool::open(&spool_dir(&shared.dir, at));
                held = Some((
                    at,
                    opened.unwrap_or_else(|error| shared.fatal(&who, &error)),
                ));
            }
            let (_, spool) = held.as_ref().expect("a held handle");
            match spool.append(&name, &arrival) {
                Ok(position) => {
                    if shared.window.load(Ordering::SeqCst) {
                        shared.line(&format!("A\t{index}\t{n}\t{at}\t{}", position.get()));
                    }
                    break;
                }
                Err(error)
                    if error.kind() == PortErrorKind::Refused && error.detail() == EXHAUSTED =>
                {
                    shared.exhausted.fetch_max(at + 1, Ordering::SeqCst);
                    while shared.current.load(Ordering::SeqCst) == at {
                        std::thread::sleep(Duration::from_micros(200));
                    }
                }
                Err(error) if error.detail() == FILE_FULL => {
                    shared.full.fetch_add(1, Ordering::SeqCst);
                    std::thread::sleep(Duration::from_millis(2));
                }
                Err(error) if busy(&error) => {}
                Err(error) => shared.fatal(&who, &error),
            }
        }
    }
    if index == 0 && from < plan.totals[0] && plan.totals[0] <= plan.fill {
        shared.line(&format!("P\t{index}\t{}", plan.totals[0]));
    }
    shared.routed[index].store(usize::MAX, Ordering::SeqCst);
}

fn refused(shared: &Shared, ports: &Ports, index: usize) -> Option<String> {
    let key = Key::SourceCursor(source(index));
    let found = ports.record_store.get(&key);
    let found = found.unwrap_or_else(|error| shared.fatal("cursor", &error));
    let Some(Record::SourceCursor(cursor)) =
        found.map(tod_core::ports::record_store::Versioned::into_record)
    else {
        return None;
    };
    let reason = cursor.last_failure.as_ref()?.reason().clone();
    (reason.kind() == PortErrorKind::Refused).then(|| reason.detail().to_owned())
}

fn take(shared: &Arc<Shared>, ports: &Ports, kernel: &Kernel) {
    let mut unreadable = [false; SOURCES];
    while !shared.stop.load(Ordering::SeqCst) {
        let mut consumed = 0;
        for (index, unreadable) in unreadable.iter_mut().enumerate() {
            let outcome = match kernel.intake(&source(index), 300) {
                Ok(outcome) => outcome,
                Err(error) => {
                    let Some(detail) = refused(shared, ports, index) else {
                        shared.fatal("kernel", &error);
                    };
                    if !*unreadable {
                        shared.line(&format!("H\tunreadable\t{index}\t{error:?}\t{detail}"));
                    }
                    *unreadable = true;
                    continue;
                }
            };
            if *unreadable {
                shared.line(&format!("H\treadable\t{index}\t{}", outcome.position.get()));
                *unreadable = false;
            }
            consumed += outcome.stored.len() + outcome.duplicates;
            shared
                .taken
                .fetch_add(outcome.stored.len() as u64, Ordering::SeqCst);
            if shared.window.load(Ordering::SeqCst) {
                for id in &outcome.stored {
                    shared.line(&format!("T\t{index}\t{id}"));
                }
                if outcome.duplicates > 0 {
                    shared.line(&format!("D\t{index}\t{}", outcome.duplicates));
                }
            }
        }
        if consumed == 0 {
            std::thread::sleep(Duration::from_micros(500));
        }
    }
}

fn cursor(shared: &Shared, ports: &Ports, index: usize) -> Position {
    let key = Key::SourceCursor(source(index));
    let found = ports.record_store.get(&key);
    let found = found.unwrap_or_else(|error| shared.fatal("cursor", &error));
    match found.map(tod_core::ports::record_store::Versioned::into_record) {
        Some(Record::SourceCursor(cursor)) => cursor.position,
        other => shared.fatal("cursor", &other),
    }
}

fn drained(shared: &Shared, ports: &Ports, spool: &IntakeSpool, at: usize) -> bool {
    for index in 0..SOURCES {
        let name = source(index);
        let acked = spool.acked(&name);
        let acked = acked.unwrap_or_else(|error| shared.fatal("reading", &error));
        let last = spool.last(&name);
        let last = last.unwrap_or_else(|error| shared.fatal("reading", &error));
        if acked == last {
            continue;
        }
        let cursor = cursor(shared, ports, index);
        if cursor <= last || std::env::var_os("ORDER_STRICT").is_some() {
            return false;
        }
        let (cursor, last, acked) = (cursor.get(), last.get(), acked.get());
        shared.line(&format!(
            "H\tpast\t{at}\t{index}\t{cursor}\t{last}\t{acked}"
        ));
    }
    true
}

fn resume(log: &str) -> ([u64; SOURCES], bool) {
    let mut from = [0; SOURCES];
    let mut window = false;
    for line in log.lines() {
        let fields: Vec<&str> = line.split('\t').collect();
        let number = |text: &str| text.parse::<u64>().expect("a number of the log");
        match fields.as_slice() {
            ["P", index, count, ..] => {
                window = true;
                let index = number(index) as usize;
                from[index] = from[index].max(number(count));
            }
            ["A", index, n, ..] => {
                let index = number(index) as usize;
                from[index] = from[index].max(number(n) + 1);
            }
            _ => {}
        }
    }
    (from, window)
}

fn start(shared: &Arc<Shared>, ports: &Ports, at: usize) -> std::thread::JoinHandle<()> {
    let opened = IntakeSpool::open(&spool_dir(&shared.dir, at));
    let spool = Arc::new(opened.unwrap_or_else(|error| shared.fatal("kernel-open", &error)));
    let kernel = kernel_over(ports, spool);
    shared.stop.store(false, Ordering::SeqCst);
    shared.line(&format!("H\tkernel\t{at}"));
    let (shared, ports) = (Arc::clone(shared), ports.clone());
    std::thread::spawn(move || take(&shared, &ports, &kernel))
}

fn host(dir: &Path, acks: &Path, plan: Plan, append: bool) -> Ports {
    let log = OpenOptions::new().append(true).create(true).open(acks);
    let (mut from, window) = resume(&fs::read_to_string(acks).unwrap_or_default());
    let plan = if append {
        plan
    } else {
        Plan {
            totals: from,
            ..plan
        }
    };
    for index in 0..SOURCES {
        from[index] = from[index].min(plan.totals[index]);
    }
    let shared = Arc::new(Shared {
        dir: dir.to_owned(),
        log: Mutex::new(log.expect("open the log")),
        step: std::env::var_os("SYNCFAULT_STEP").map(PathBuf::from),
        current: AtomicUsize::new(0),
        routed: [const { AtomicUsize::new(0) }; SOURCES],
        exhausted: AtomicUsize::new(0),
        full: AtomicU64::new(0),
        window: AtomicBool::new(window || plan.fill == 0),
        stop: AtomicBool::new(false),
        taken: AtomicU64::new(0),
        trace: std::env::var_os("ORDER_TRACE").is_some(),
        mark: std::env::var_os("ORDER_MARK").map(PathBuf::from),
    });
    let base = if shared.window.load(Ordering::SeqCst) {
        "window"
    } else {
        "fill"
    };
    shared.step(base);
    shared.opening("spool");
    let fresh = !dir.join("stores").exists();
    let parts = std::env::var_os("ORDER_OPEN").is_some();
    let fresh_spool = if parts {
        !spool_dir(dir, 0).exists()
    } else {
        fresh
    };
    let mut spools: Vec<Option<Arc<IntakeSpool>>> = Vec::new();
    if fresh_spool {
        let made = IntakeSpool::create(&spool_dir(dir, 0), Timestamp::from_millis(AT));
        spools.push(Some(Arc::new(
            made.unwrap_or_else(|error| shared.fatal("create", &error)),
        )));
    }
    while !fresh_spool && spool_dir(dir, spools.len()).exists() {
        let at = spools.len();
        match IntakeSpool::open(&spool_dir(dir, at)) {
            Ok(spool) => spools.push(Some(Arc::new(spool))),
            Err(error) => {
                shared.line(&format!("H\tunused\t{at}\t{error:?}"));
                spools.push(None);
            }
        }
    }
    let newest = |spools: &[Option<Arc<IntakeSpool>>]| {
        let found = spools.iter().rposition(Option::is_some);
        found.unwrap_or_else(|| shared.fatal("start", &"no spool opens"))
    };
    let mut current = newest(&spools);
    shared.current.store(current, Ordering::SeqCst);
    let first = spools[current].clone().expect("the newest spool");
    shared.opening("stores");
    let ports = ports(dir, first, fresh).unwrap_or_else(|error| shared.fatal("stores", &error));
    let bare = parts && !fresh && {
        let found = ports.record_store.get(&Key::SourceCursor(source(0)));
        found
            .unwrap_or_else(|error| shared.fatal("cursor", &error))
            .is_none()
    };
    if parts {
        shared.line(&format!(
            "H\tparts\tspool={}\tstores={}\tcursors={}",
            if fresh_spool { "made" } else { "opened" },
            if fresh { "made" } else { "opened" },
            if fresh || bare { "made" } else { "found" },
        ));
    }
    if fresh || bare {
        shared.opening("register");
        register(&ports).unwrap_or_else(|error| shared.fatal("register", &error));
    }
    shared.opening(base);
    let usable = |spools: &[Option<Arc<IntakeSpool>>], above: usize| {
        (above..spools.len()).find(|&at| spools[at].is_some())
    };
    if std::env::var_os("ORDER_GUARD").is_some() {
        let here = spools[current].clone().expect("the newest spool");
        let behind = (0..SOURCES).any(|index| {
            let last = here.last(&source(index));
            let last = last.unwrap_or_else(|error| shared.fatal("reading", &error));
            cursor(&shared, &ports, index) > last
        });
        if behind {
            let at = spools.len();
            shared.line(&format!("H\tguard\t{at}"));
            let now = Timestamp::from_millis(AT + 2 * at as u64);
            let made = here.replacement(&spool_dir(dir, at), now);
            let made = made.unwrap_or_else(|error| shared.fatal("replacement", &error));
            spools.push(Some(Arc::new(made)));
            current = at;
            shared.current.store(current, Ordering::SeqCst);
        }
    }
    let mut kernel_at = usable(&spools, 0).expect("a usable spool");
    while kernel_at < current
        && drained(
            &shared,
            &ports,
            spools[kernel_at].as_ref().expect("usable"),
            kernel_at,
        )
    {
        kernel_at = usable(&spools, kernel_at + 1).expect("a later usable spool");
    }
    shared.line(&format!("H\tstart\t{current}\t{kernel_at}\t{from:?}"));
    for index in 0..SOURCES {
        let spool = spools[kernel_at].as_ref().expect("the kernel's spool");
        let acked = spool.acked(&source(index));
        let acked = acked.unwrap_or_else(|error| shared.fatal("reading", &error));
        let cursor = cursor(&shared, &ports, index);
        let base = (AT + 2 * kernel_at as u64) << 20;
        if acked.get() > base && cursor < acked {
            let (cursor, acked) = (cursor.get(), acked.get());
            shared.line(&format!(
                "H\tbehind\t{kernel_at}\t{index}\t{cursor}\t{acked}"
            ));
        }
    }
    let plan = Arc::new(plan);
    for (index, &start) in from.iter().enumerate() {
        let (shared, plan) = (Arc::clone(&shared), Arc::clone(&plan));
        std::thread::spawn(move || produce(&shared, &plan, index, start));
    }
    let mut kernel = (!plan.hold).then(|| start(&shared, &ports, kernel_at));
    let mut armed: Option<u64> = None;
    let began = Instant::now();
    loop {
        let full = shared.full.load(Ordering::SeqCst);
        if kernel.is_none() && (full > 0 || !append) {
            let size = |name: &str| {
                let found = fs::metadata(spool_dir(dir, current).join(name));
                found.map_or(0, |found| found.len())
            };
            let (main, wal, ms) = (
                size("spool.db"),
                size("spool.db-wal"),
                began.elapsed().as_millis(),
            );
            shared.line(&format!("H\tfull\tms={ms}\tmain={main}\tlog={wal}"));
            kernel = Some(start(&shared, &ports, kernel_at));
        }
        let here = spools[current].clone().expect("the newest spool");
        let mut replace = shared.exhausted.load(Ordering::SeqCst) == current + 1;
        if full > 0 && kernel_at == current {
            if !drained(&shared, &ports, &here, current) {
                armed = None;
            } else if armed.is_none() {
                armed = Some(full);
            } else if armed.is_some_and(|mark| full > mark + SOURCES as u64) {
                replace = true;
            }
        }
        if replace {
            let at = spools.len();
            shared.line(&format!("H\treplacement\t{at}"));
            let now = Timestamp::from_millis(AT + 2 * at as u64);
            let made = here.replacement(&spool_dir(dir, at), now);
            let made = made.unwrap_or_else(|error| shared.fatal("replacement", &error));
            spools.push(Some(Arc::new(made)));
            current = at;
            armed = None;
            shared.current.store(current, Ordering::SeqCst);
            shared.line(&format!("H\tmoved\t{at}"));
        }
        let routed = |index: usize| shared.routed[index].load(Ordering::SeqCst);
        if kernel_at < current && (0..SOURCES).all(|index| routed(index) > kernel_at) {
            let old = spools[kernel_at].clone().expect("the kernel's spool");
            if drained(&shared, &ports, &old, kernel_at) {
                shared.stop.store(true, Ordering::SeqCst);
                if let Some(thread) = kernel.take() {
                    thread.join().expect("the kernel thread ends");
                }
                shared.line(&format!("H\tdrained\t{kernel_at}"));
                kernel_at = usable(&spools, kernel_at + 1).expect("a later usable spool");
                kernel = Some(start(&shared, &ports, kernel_at));
            }
        }
        let done = (0..SOURCES).all(|index| routed(index) == usize::MAX);
        if done
            && kernel_at == current
            && kernel.is_some()
            && drained(&shared, &ports, &here, current)
        {
            break;
        }
        std::thread::sleep(Duration::from_micros(500));
    }
    shared.stop.store(true, Ordering::SeqCst);
    if let Some(thread) = kernel.take() {
        thread.join().expect("the kernel thread ends");
    }
    let (full, taken) = (
        shared.full.load(Ordering::SeqCst),
        shared.taken.load(Ordering::SeqCst),
    );
    let millis = began.elapsed().as_millis();
    shared.line(&format!(
        "H\tdone\t{current}\tfull={full}\ttaken={taken}\tms={millis}"
    ));
    if append && std::env::var_os("ORDER_NO_CLOSE").is_some() {
        std::process::exit(0);
    }
    ports
}

fn key_of(text: &str) -> Option<(usize, u64)> {
    let (feed, n) = text.strip_prefix("feed-")?.split_once('/')?;
    Some((feed.parse().ok()?, n.parse().ok()?))
}

fn check(dir: &Path, acks: &Path) {
    let side = acks.with_extension("check");
    fs::copy(acks, &side).expect("copy the log for the check");
    let plan = Plan {
        totals: [0; SOURCES],
        fill: 0,
        payload: 0,
        hold: true,
    };
    let ports = host(dir, &side, plan, false);
    let mut at = 0;
    while spool_dir(dir, at).exists() {
        if let Ok(spool) = IntakeSpool::open(&spool_dir(dir, at)) {
            for index in 0..SOURCES {
                let name = source(index);
                let read = |answer: Result<Position, PortError>| {
                    answer.map_or_else(|error| format!("{error:?}"), |at| at.get().to_string())
                };
                let (acked, last) = (read(spool.acked(&name)), read(spool.last(&name)));
                let key = Key::SourceCursor(name);
                let cursor = match ports.record_store.get(&key) {
                    Ok(Some(row)) => match row.into_record() {
                        Record::SourceCursor(cursor) => cursor.position.get().to_string(),
                        _ => "-".to_owned(),
                    },
                    other => format!("{other:?}"),
                };
                println!("SPOOL\t{at}\t{index}\tacked={acked}\tlast={last}\tcursor={cursor}");
            }
        }
        at += 1;
    }
    let log = fs::read_to_string(&side).expect("read the check's log");
    let mut acked: Vec<BTreeSet<u64>> = vec![BTreeSet::new(); SOURCES];
    let mut prefix = 0;
    let mut taken: Vec<(usize, EventId)> = Vec::new();
    for line in log.lines() {
        let fields: Vec<&str> = line.split('\t').collect();
        match fields.as_slice() {
            ["P", _, count, ..] => prefix = count.parse().expect("a count"),
            ["A", index, n, ..] => {
                let index: usize = index.parse().expect("a source");
                acked[index].insert(n.parse().expect("a number"));
            }
            ["T", index, id, ..] => {
                taken.push((index.parse().expect("a source"), id.parse().expect("an id")));
            }
            _ => {}
        }
    }
    let store = &ports.record_store;
    let failed = |error: PortError| -> ! {
        println!("READ\tERR\t{error:?}");
        std::process::exit(1);
    };
    let mut counts: Vec<BTreeMap<u64, u32>> = vec![BTreeMap::new(); SOURCES];
    let mut ids: BTreeMap<EventId, (usize, u64)> = BTreeMap::new();
    let whole = std::env::var_os("ORDER_SCAN").is_some();
    if whole {
        for row in store
            .scan(RecordKind::Event)
            .unwrap_or_else(|error| failed(error))
        {
            let Record::Event(event) = row.into_record() else {
                continue;
            };
            let delivery: &DeliveryId = &event.delivery_id;
            if let Some((index, n)) = key_of(delivery.key().as_str()) {
                *counts[index].entry(n).or_insert(0) += 1;
                ids.insert(event.id, (index, n));
            }
        }
    }
    let (mut lost, mut twice, mut order, mut total, mut bare) = (0, 0, 0, 0, 0);
    for index in 0..SOURCES {
        let low = if index == 0 { prefix } else { 0 };
        let high = acked[index].last().map_or(low, |last| last + 1);
        let mut n = low;
        let mut absent = 0;
        while !whole && (n < high || absent < 4) {
            let key = DeliveryKey::new(&format!("feed-{index}/{n:08}")).expect("a valid key");
            let found = store.records_with(
                &IndexEntry::Delivery(DeliveryId::new(source(index), key)),
                None,
                PageLimit::MAX,
            );
            let found = found.unwrap_or_else(|error| failed(error));
            for row in &found {
                let Record::Event(event) = row.record() else {
                    continue;
                };
                let held = ports.blob_store.get(event.compartment, &event.payload_hash);
                if !matches!(held, Ok(Some(_))) {
                    bare += 1;
                    let state = held.map(|_| "absent").unwrap_or("unreadable");
                    println!("PAYLOAD\t{index}\t{n}\t{state}");
                }
            }
            match found.len() {
                0 => absent += 1,
                count => {
                    counts[index].insert(n, count as u32);
                    absent = 0;
                }
            }
            n += 1;
        }
        let first = if index == 0 && whole { 0..prefix } else { 0..0 };
        for n in first.chain(acked[index].iter().copied()) {
            total += 1;
            if !counts[index].contains_key(&n) {
                lost += 1;
                println!("LOST\t{index}\t{n}");
            }
        }
        for (n, count) in &counts[index] {
            if *count > 1 {
                twice += 1;
                println!("TWICE\t{index}\t{n}\t{count}");
            }
        }
        let known = counts[index].len() as u64;
        let stored = if whole {
            let stored = store.pending_event_summary(&source(index));
            stored.unwrap_or_else(|error| failed(error)).count() as u64
        } else {
            known
        };
        if stored != known {
            twice += 1;
            println!("COUNT\t{index}\tstored={stored}\tkeys={known}");
        }
        let mut before: Option<u64> = None;
        for (_, id) in taken.iter().filter(|(feed, _)| *feed == index) {
            let n = if whole {
                ids.get(id).map(|&(_, n)| n)
            } else {
                let row = store
                    .get(&Key::Event(*id))
                    .unwrap_or_else(|error| failed(error));
                match row.map(tod_core::ports::record_store::Versioned::into_record) {
                    Some(Record::Event(event)) => {
                        key_of(event.delivery_id.key().as_str()).map(|(_, n)| n)
                    }
                    _ => None,
                }
            };
            let Some(n) = n else {
                continue;
            };
            if before.is_some_and(|before| before >= n) {
                order += 1;
                println!("ORDER\t{index}\t{}\t{n}", before.unwrap_or(0));
            }
            before = Some(n);
        }
        println!("EVENTS\t{index}\t{stored}");
    }
    println!("SUM\tacked={total}\tlost={lost}\ttwice={twice}\torder={order}\tpayload={bare}");
}

fn enroll(case: &Path) {
    use std::os::unix::fs::MetadataExt;
    let shadow = case.join("shadow");
    let ids = shadow.join("ids");
    for entry in fs::read_dir(&ids).expect("list the ids").flatten() {
        fs::remove_file(entry.path()).expect("remove an id");
    }
    let mut waiting = vec![(case.join("world"), "1".to_owned())];
    while let Some((at, fid)) = waiting.pop() {
        let found = fs::symlink_metadata(&at).expect("read an entry");
        let id = ids.join(format!("{}-{}", found.dev(), found.ino()));
        fs::write(id, &fid).expect("write an id");
        let names = fs::read_to_string(shadow.join(format!("names/{fid}"))).unwrap_or_default();
        for line in names.lines() {
            let fields: Vec<&str> = line.split('\t').collect();
            let [entry, _, name] = fields.as_slice() else {
                panic!("a durable name reads {line:?}");
            };
            if at.join(name).exists() {
                waiting.push((at.join(name), (*entry).to_owned()));
            }
        }
    }
}

pub fn run(args: &[&str]) -> std::process::ExitCode {
    let count = |text: &str| text.parse::<u64>().expect("a count");
    match args {
        ["host", dir, acks, first, others, fill, payload, hold] => {
            let others = count(others);
            let plan = Plan {
                totals: [count(first), others, others, others],
                fill: count(fill),
                payload: count(payload) as usize,
                hold: *hold == "hold",
            };
            host(&PathBuf::from(dir), &PathBuf::from(acks), plan, true);
        }
        ["check", dir, acks] => check(&PathBuf::from(dir), &PathBuf::from(acks)),
        ["enroll", case] => enroll(&PathBuf::from(case)),
        _ => {
            eprintln!(
                "usage: tod-syncfault order host DIR LOG FIRST OTHERS FILL PAYLOAD hold|run | order check DIR LOG"
            );
            return std::process::ExitCode::from(2);
        }
    }
    std::process::ExitCode::SUCCESS
}
