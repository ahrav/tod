//! The host replaces spools while its worker drains them, and the producer follows `spool.at`.
//! The host follows the spool replacement sequence in
//! `docs/decisions/162-replace-a-spool-through-one-checked-call-on-its-handle.md`.
//!
//! `spool.at` lists the root's spool directory names oldest first, with the producers' spool last. A producer
//! holds `spool.lock` shared from its reading of that list to its append's return. The host holds the lock
//! alone while it writes the list, so each append through an older spool returns before the list names a
//! newer one. The kernel's spool is the oldest listed spool whose `acked` differs from its `last`, and the
//! newest where each older spool is drained.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::ports::intake::{Arrival, Batch, Intake};
use tod_core::ports::record_store::{Record, RecordStore};
use tod_core::records::{DeliveryId, DeliveryKey, Key, Position, SourceId};
use tod_intake_spool::{IntakeSpool, OpenError};

use crate::sites::Sites;
use crate::{Cut, HostEnd, SITE_LOG, SPOOL, Shape, source, sources};

/// The host replaces the newest spool when its append count for the source reaches `TOD_WHOLE_REPLACE`.
pub const REPLACE: &str = "TOD_WHOLE_REPLACE";
/// `newest`: a starting host builds its kernel over the newest spool.
pub const RESTART: &str = "TOD_WHOLE_RESTART";
/// `early`: the kernel moves to the next spool on its first seeking pass after the host writes `spool.at`.
/// `cursor`: on a seeking pass, the kernel moves to the next listed spool if one exists and the stored cursor
/// is at or beyond the current spool's last position.
pub const MOVE: &str = "TOD_WHOLE_MOVE";
/// The feeder sleeps `TOD_WHOLE_FEED_MS` milliseconds between two goals, 40 where unset.
pub const FEED_MS: &str = "TOD_WHOLE_FEED_MS";
pub const FEED_STALE: &str = "TOD_WHOLE_FEED_STALE";
/// The feeder appends its last goal again, under the same key, on each spool the pointer newly names.
pub const FEED_TWICE: &str = "TOD_WHOLE_FEED_TWICE";
/// When `TOD_WHOLE_FEED_UNLOCKED` is numeric, the feeder sleeps that many milliseconds between selecting
/// the spool handle and appending, leaving the shared producer lock available throughout.
pub const FEED_UNLOCKED: &str = "TOD_WHOLE_FEED_UNLOCKED";
pub const NEAR: &str = "TOD_WHOLE_NEAR";
/// `blind`: the host writes `spool.at` from the list it read at its start.
pub const POINT: &str = "TOD_WHOLE_POINT";
/// The driver waits `TOD_WHOLE_GAP_MS` milliseconds between a killed host's end and the next host's start,
/// 300 where unset.
const GAP_MS: &str = "TOD_WHOLE_GAP_MS";
const PAIR: &str = "TOD_WHOLE_PAIR";
/// The steps name all root sources when `TOD_WHOLE_NAMED` is unset. A value of zero selects the first source;
/// a positive value selects up to that many sources in order.
pub const NAMED: &str = "TOD_WHOLE_NAMED";
const NAMED_LATER: &str = "TOD_WHOLE_NAMED_LATER";
pub const NAMED_FIRST: &str = "TOD_WHOLE_NAMED_FIRST";
pub const EARLY_FIRST: &str = "TOD_WHOLE_EARLY_FIRST";
const CARRY_ROUNDS: &str = "TOD_WHOLE_CARRY_ROUNDS";
const STALL_FREE: &str = "TOD_WHOLE_STALL_FREE";
/// `TOD_WHOLE_WIDTH` overrides the replace sweep's worker count, with a minimum of 1.
const WIDTH: &str = "TOD_WHOLE_WIDTH";
const FIRST_LIMIT_MS: &str = "TOD_WHOLE_FIRST_LIMIT_MS";
const LATER_LIMIT_MS: &str = "TOD_WHOLE_LATER_LIMIT_MS";
const SAMPLE_MS: &str = "TOD_WHOLE_SAMPLE_MS";
const COPIES_TIMES: &str = "TOD_WHOLE_COPIES_TIMES";
const LOOP: &str = "TOD_WHOLE_LOOP";
const LOOP_MS: &str = "TOD_WHOLE_LOOP_MS";
const SAMPLES: &str = "samples.log";
const SCAN_EVERY: &str = "TOD_WHOLE_SCAN_EVERY";
const SCAN_UPTO: &str = "TOD_WHOLE_SCAN_UPTO";
const CARRY_LOOKS: &str = "TOD_WHOLE_CARRY_LOOKS";
const CARRY_READS_ON: &str = "TOD_WHOLE_CARRY_READS_ON";
const TIDY_OWN: &str = "TOD_WHOLE_TIDY_OWN";
pub const LATE_FEED: &str = "TOD_WHOLE_LATE_FEED";
const FEED_B_MS: &str = "TOD_WHOLE_FEED_B_MS";
const FEEDER: &str = "TOD_WHOLE_FEEDER";
pub const LOCK_WAIT: Duration = Duration::from_secs(2);
const TIDY_EVERY: Duration = Duration::from_secs(3);
const POINTER: &str = "spool.at";
const LOCK: &str = "spool.lock";
pub const GATE: &str = "TOD_WHOLE_GATE";
const FEED_WAIT_MS: &str = "TOD_WHOLE_FEED_WAIT_MS";
const HELD: &str = "the producers' lock stays held";
const GATE_FILE: &str = "spool.gate";
pub const TIDY: &str = "TOD_WHOLE_TIDY";
pub const NAMED_KERNEL: &str = "TOD_WHOLE_NAMED_KERNEL";
pub const FEED_LOG: &str = "feed.log";
pub const FEED_LOGS: [&str; 2] = [FEED_LOG, "feed-b.log"];

pub fn named() -> Vec<SourceId> {
    let mut all = sources();
    if let Some(count) = crate::number(NAMED) {
        all.truncate(count.max(1));
    }
    all
}

pub fn after() -> Option<u64> {
    std::env::var(REPLACE)
        .ok()
        .and_then(|text| text.parse().ok())
}

/// `chain` returns spool names oldest first. Under the rename form it defaults to `[SPOOL]` when `spool.at` is
/// unreadable or empty.
pub fn chain(root: &Path) -> Vec<String> {
    if crate::list::appends() {
        return crate::list::names(root);
    }
    let listed = fs::read_to_string(root.join(POINTER)).unwrap_or_default();
    let names: Vec<String> = listed.lines().map(str::to_owned).collect();
    if names.is_empty() {
        vec![SPOOL.to_owned()]
    } else {
        names
    }
}

pub fn lock_file(root: &Path) -> File {
    let opened = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(root.join(LOCK));
    opened.expect("the producers' lock file opens")
}

pub fn gate_file(root: &Path) -> Option<File> {
    std::env::var_os(GATE)?;
    let opened = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(root.join(GATE_FILE));
    Some(opened.expect("the gate file opens"))
}

pub fn write_chain(root: &Path, names: &[String]) {
    let beside = root.join(format!("{POINTER}.tmp"));
    let mut file = File::create(&beside).expect("the new list's file");
    for name in names {
        writeln!(file, "{name}").expect("the list takes a name");
    }
    file.sync_all().expect("the new list syncs");
    fs::rename(&beside, root.join(POINTER)).expect("the list takes its place");
    let dir = File::open(root).expect("the root opens");
    dir.sync_all().expect("the root syncs");
}

fn drained(spool: &IntakeSpool) -> bool {
    named().iter().all(|source| {
        let (acked, last) = (spool.acked(source), spool.last(source));
        matches!((acked, last), (Ok(acked), Ok(last)) if acked == last)
    })
}

fn passed(spool: &IntakeSpool, records: &dyn RecordStore) -> bool {
    named().iter().all(|source| {
        let (cursor, last) = (cursor_at(records, source), spool.last(source));
        matches!((cursor, last), (Some(cursor), Ok(last)) if cursor.get() >= last.get())
    })
}

fn acknowledge_whole(name: &str, spool: &IntakeSpool) {
    for source in named() {
        let answer = spool
            .last(&source)
            .and_then(|last| spool.ack(&source, last));
        if let Err(error) = answer {
            eprintln!(
                "host: the passed spool {name} keeps its deliveries of {}: {}",
                source.as_str(),
                error.detail()
            );
        }
    }
}

fn log_carried(root: &Path, source: &SourceId, newest: &str, at: Position, arrival: &Arrival) {
    let feeder = sources().iter().position(|listed| listed == source);
    let goal = arrival.key().as_str().strip_prefix("goal-");
    let goal = goal.and_then(|number| number.parse::<usize>().ok());
    if let (Some(feeder), Some(goal)) = (feeder, goal) {
        let mut log = OpenOptions::new()
            .create(true)
            .append(true)
            .open(root.join(FEED_LOGS[feeder]))
            .expect("the source's append log opens");
        writeln!(log, "{newest} {} {goal}", at.get()).expect("the append log takes a line");
    }
}

/// `unread` collects the delivery keys of `source` that the listed spools hold at positions greater than both the
/// stored cursor and the spool's acknowledged position.
fn unread(root: &Path, source: &SourceId, records: &dyn RecordStore) -> BTreeSet<DeliveryKey> {
    let mut keys = BTreeSet::new();
    let Some(cursor) = cursor_at(records, source) else {
        return keys;
    };
    for name in chain(root) {
        let Ok(spool) = IntakeSpool::open(&root.join(&name)) else {
            continue;
        };
        let mut after = cursor;
        while let Ok(batch) = spool.read(source, after, 64) {
            if batch.arrivals().is_empty() {
                break;
            }
            keys.extend(batch.arrivals().iter().map(|arrival| arrival.key().clone()));
            after = batch.position();
        }
    }
    keys
}

/// `carry` returns true if `spool.ack` succeeds for any named source.
pub fn carry(
    root: &Path,
    name: &str,
    spool: &IntakeSpool,
    records: &dyn RecordStore,
    past: bool,
    sites: &Sites,
) -> bool {
    let mut advanced = false;
    for source in named() {
        let (Ok(acked), Ok(last)) = (spool.acked(&source), spool.last(&source)) else {
            continue;
        };
        let behind = cursor_at(records, &source).is_some_and(|cursor| {
            cursor.get() > last.get() || (!past && cursor.get() == last.get())
        });
        if acked == last || !behind {
            continue;
        }
        let Ok(mut batch) = spool.read(&source, acked, 64) else {
            continue;
        };
        sites.pass("carry.read:after");
        let Some(told) = copy(root, name, &source, &batch, records, sites) else {
            continue;
        };
        sites.pass("carry.ack:before");
        let refused = match spool.ack(&source, batch.position()) {
            Ok(()) => {
                advanced = true;
                false
            }
            Err(error) => {
                eprintln!(
                    "host: the spool {name} keeps its deliveries of {}: {}",
                    source.as_str(),
                    error.detail()
                );
                true
            }
        };
        sites.pass("carry.ack:after");
        eprintln!("{told}");
        while refused && std::env::var_os(CARRY_READS_ON).is_some() {
            let Ok(next) = spool.read(&source, batch.position(), 64) else {
                break;
            };
            if next.arrivals().is_empty() {
                break;
            }
            let Some(told) = copy(root, name, &source, &next, records, sites) else {
                break;
            };
            eprintln!("{told}");
            batch = next;
        }
    }
    advanced
}

fn copy(
    root: &Path,
    name: &str,
    source: &SourceId,
    batch: &Batch,
    records: &dyn RecordStore,
    sites: &Sites,
) -> Option<String> {
    let mut checked = true;
    let mut without = Vec::new();
    for arrival in batch.arrivals() {
        let delivery = DeliveryId::new(source.clone(), arrival.key().clone());
        match records.event_by_delivery(&delivery) {
            Ok(Some(_)) => {}
            Ok(None) => without.push(arrival),
            Err(_) => checked = false,
        }
    }
    sites.pass("carry.check:after");
    if !without.is_empty() && std::env::var(TIDY).is_ok_and(|rule| rule == "refuse") {
        eprintln!(
            "host: {name} of {}: {} of {} deliveries checked have no event, and the spool keeps its \
             acknowledged position",
            source.as_str(),
            without.len(),
            batch.arrivals().len()
        );
        return None;
    }
    let mut producer = Producer::new(root);
    let looks = std::env::var_os(CARRY_LOOKS).is_some() && !without.is_empty();
    let ahead = if looks {
        unread(root, source, records)
    } else {
        BTreeSet::new()
    };
    let (mut carried, mut stood, mut answers) = (0, 0, 0);
    for arrival in without {
        if ahead.contains(arrival.key()) {
            stood += 1;
            continue;
        }
        match producer.append(source, arrival) {
            Ok((newest, at)) => {
                carried += 1;
                answers += usize::from(arrival.correlation_id().is_some());
                log_carried(root, source, &newest, at, arrival);
                sites.pass("carry.append:after");
            }
            Err(_) => checked = false,
        }
    }
    checked.then(|| {
        format!(
            "host: {name} of {}: {} deliveries checked, {carried} had no event and went to the newest spool, \
             {answers} of them completions, {stood} had no event and stood unread ahead of the cursor",
            source.as_str(),
            batch.arrivals().len()
        )
    })
}

fn appended(spool: &IntakeSpool) -> Option<u64> {
    let counts = named().into_iter().map(|source| {
        let left = spool.left(&source).ok()?;
        Some((1_u64 << 20).saturating_sub(left))
    });
    counts.collect::<Option<Vec<u64>>>()?.into_iter().max()
}

pub fn cursor_at(records: &dyn RecordStore, source: &SourceId) -> Option<Position> {
    let row = records
        .get(&Key::SourceCursor(source.clone()))
        .ok()
        .flatten()?;
    match row.record() {
        Record::SourceCursor(cursor) => Some(cursor.position),
        _ => None,
    }
}

fn share(file: &File, wait: Option<Duration>) -> Result<(), PortError> {
    let Some(bound) = wait else {
        file.lock_shared().expect("the producer shares the lock");
        return Ok(());
    };
    let began = Instant::now();
    while file.try_lock_shared().is_err() {
        if began.elapsed() > bound {
            return Err(PortError::new(PortErrorKind::Unavailable, HELD));
        }
        std::thread::sleep(Duration::from_micros(200));
    }
    Ok(())
}

pub struct Producer {
    root: PathBuf,
    lock: File,
    gate: Option<File>,
    wait: Option<Duration>,
    at: Option<(String, IntakeSpool)>,
    stale: bool,
    stale_from: usize,
    stale_late: bool,
    done: usize,
    unlocked: Option<Duration>,
}

impl Producer {
    pub fn new(root: &Path) -> Self {
        Self {
            root: root.to_owned(),
            lock: lock_file(root),
            gate: gate_file(root),
            wait: crate::number(FEED_WAIT_MS).map(|millis| Duration::from_millis(millis as u64)),
            at: None,
            stale: std::env::var_os(FEED_STALE).is_some(),
            stale_from: crate::number(FEED_STALE).unwrap_or(1),
            stale_late: std::env::var(FEED_STALE).is_ok_and(|rule| rule == "late"),
            done: 0,
            unlocked: crate::number(FEED_UNLOCKED)
                .map(|millis| Duration::from_millis(millis as u64)),
        }
    }

    pub fn append(
        &mut self,
        source: &SourceId,
        arrival: &Arrival,
    ) -> Result<(String, Position), PortError> {
        if let Some(gate) = &self.gate {
            share(gate, self.wait)?;
            gate.unlock().expect("the producer frees the gate");
        }
        if self.unlocked.is_none() {
            share(&self.lock, self.wait)?;
        }
        let answer = self.append_locked(source, arrival);
        if self.unlocked.is_none() {
            self.lock.unlock().expect("the producer frees the lock");
        }
        if answer.is_err() {
            self.at = None;
        }
        answer
    }

    fn append_locked(
        &mut self,
        source: &SourceId,
        arrival: &Arrival,
    ) -> Result<(String, Position), PortError> {
        let kept = self.at.as_ref().map(|(name, _)| name.clone());
        let keeps = self.stale && self.done >= self.stale_from;
        let newest = match kept {
            Some(name) if keeps && (!self.stale_late || name != SPOOL) => name,
            _ => chain(&self.root).pop().expect("a list of one name or more"),
        };
        if self.at.as_ref().map(|(name, _)| name) != Some(&newest) {
            let opened = IntakeSpool::open(&self.root.join(&newest)).map_err(|error| {
                let detail = format!("the spool {newest} refused to open: {error:?}");
                PortError::new(PortErrorKind::Unavailable, &detail)
            })?;
            self.at = Some((newest.clone(), opened));
        }
        let (_, spool) = self.at.as_ref().expect("a handle of the newest spool");
        if let Some(delay) = self.unlocked {
            std::thread::sleep(delay);
        }
        let at = spool.append(source, arrival)?;
        self.done += 1;
        Ok((newest, at))
    }
}

pub fn feed(root: &Path) {
    let feeder = crate::number(FEEDER).unwrap_or(0);
    let mine = sources().swap_remove(feeder);
    let pace = match crate::number(FEED_B_MS) {
        Some(millis) if feeder > 0 => millis,
        _ => crate::number(FEED_MS).unwrap_or(40),
    };
    let pace = Duration::from_millis(pace as u64);
    let twice = std::env::var_os(FEED_TWICE).is_some();
    let mut producer = Producer::new(root);
    let mut log = OpenOptions::new()
        .create(true)
        .append(true)
        .open(root.join(FEED_LOGS[feeder]))
        .expect("the feeder's log opens");
    let limit = Duration::from_millis(crate::number(crate::LIMIT_MS).unwrap_or(150_000) as u64);
    let started = Instant::now();
    let mut push = |producer: &mut Producer, goal: usize| -> String {
        loop {
            if started.elapsed() > limit {
                eprintln!("feed: goal {goal} stays unappended at the limit");
                std::process::exit(1);
            }
            match producer.append(&mine, &crate::fixture::goal_arrival(goal)) {
                Ok((name, at)) => {
                    writeln!(log, "{name} {} {goal}", at.get())
                        .expect("the feeder's log takes a line");
                    return name;
                }
                Err(error) => {
                    eprintln!("feed: goal {goal}: {:?} {}", error.kind(), error.detail());
                    std::thread::sleep(Duration::from_millis(5));
                }
            }
        }
    };
    let mut last: Option<(String, usize)> = None;
    for goal in crate::goals() - crate::fed() + 1..=crate::goals() {
        if crate::source_of(goal) != mine {
            continue;
        }
        let name = push(&mut producer, goal);
        if let Some((before, earlier)) = &last
            && twice
            && *before != name
        {
            push(&mut producer, *earlier);
        }
        last = Some((name, goal));
        std::thread::sleep(pace);
    }
}

pub struct Steps {
    root: PathBuf,
    after: u64,
    names: Vec<String>,
    handles: Vec<IntakeSpool>,
    kernel: usize,
    sites: Arc<Sites>,
    early: bool,
    blind: bool,
    by_cursor: bool,
    carries: bool,
    made: Option<(String, IntakeSpool)>,
    tidy_at: Instant,
    scans: Option<String>,
    kept: BTreeMap<String, String>,
    scan_at: Instant,
    appends: bool,
    stale: bool,
}

impl Steps {
    pub fn start(
        root: &Path,
        sites: &Arc<Sites>,
        records: &dyn RecordStore,
    ) -> Result<Option<Self>, OpenError> {
        let Some(after) = after() else {
            return Ok(None);
        };
        let appends = crate::list::appends();
        let scans = if appends { None } else { crate::scan::rule() };
        let mut kept = BTreeMap::new();
        if let Some(rule) = &scans {
            crate::scan::mend(root, records, sites, rule, &mut kept);
        }
        crate::list::retire(root, records);
        crate::retire::finish(root, records, sites);
        let began = Instant::now();
        let mut names = chain(root);
        let read_in = began.elapsed();
        let mut tries = 0;
        let handles = loop {
            let opened = names.iter().map(|name| IntakeSpool::open(&root.join(name)));
            match opened.collect::<Result<Vec<_>, _>>() {
                Ok(handles) => break handles,
                Err(error) => {
                    let listed = chain(root);
                    tries += 1;
                    if listed == names || tries > 8 {
                        return Err(error);
                    }
                    eprintln!("host: start: the list changed under the opens, and reads {listed:?}");
                    names = listed;
                }
            }
        };
        eprintln!(
            "host: start: {} listed spools, the list read in {} us, the spools opened in {} us",
            names.len(),
            read_in.as_micros(),
            (began.elapsed() - read_in).as_micros()
        );
        let newest = names.len() - 1;
        let carries = std::env::var(TIDY).is_ok_and(|rule| rule == "carry" || rule == "refuse");
        for at in 0..newest {
            let mut rounds = 0;
            while carries
                && rounds < 1_000
                && carry(root, &names[at], &handles[at], records, true, sites)
            {
                rounds += 1;
            }
        }
        let by_cursor = std::env::var(MOVE).is_ok_and(|rule| rule == "cursor");
        let kernel = if std::env::var(RESTART).is_ok_and(|rule| rule == "newest") {
            newest
        } else if by_cursor {
            let ahead = (0..newest).find(|at| !passed(&handles[*at], records));
            ahead.unwrap_or(newest)
        } else {
            let behind = (0..newest).find(|at| !drained(&handles[*at]));
            behind.unwrap_or(newest)
        };
        eprintln!(
            "host: spools {names:?}, the kernel starts on {}",
            names[kernel]
        );
        Ok(Some(Self {
            root: root.to_owned(),
            after,
            names,
            handles,
            kernel,
            sites: Arc::clone(sites),
            early: std::env::var(MOVE).is_ok_and(|rule| rule == "early"),
            blind: std::env::var(POINT).is_ok_and(|rule| rule == "blind"),
            by_cursor,
            carries,
            made: None,
            tidy_at: Instant::now(),
            scans,
            kept,
            scan_at: Instant::now() + TIDY_EVERY,
            appends,
            stale: false,
        }))
    }

    /// `follow` returns `Ok(None)` when the listed names match `self.names` or when `Steps::start` returns
    /// `Ok(None)`. After replacing `self`, it returns whether the kernel's spool name changed.
    fn follow(&mut self, records: &dyn RecordStore) -> Result<Option<bool>, OpenError> {
        let listed = chain(&self.root);
        if listed == self.names {
            self.stale = false;
            return Ok(None);
        }
        crate::list::told_anew(&listed, &self.names);
        let before = self.names[self.kernel].clone();
        let sites = Arc::clone(&self.sites);
        let Some(placed) = Self::start(&self.root, &sites, records)? else {
            return Ok(None);
        };
        *self = placed;
        self.sites.pass("list.place:after");
        Ok(Some(self.names[self.kernel] != before))
    }

    /// `scan` returns `None` when it retains `self`. After replacing `self`, it returns `Some(true)` if the
    /// kernel spool name changed and `Some(false)` if the name stayed the same.
    pub fn scan(&mut self, records: &dyn RecordStore) -> Result<Option<bool>, OpenError> {
        if self.appends {
            return match crate::list::follows() {
                true => self.follow(records),
                false => Ok(None),
            };
        }
        let Some(rule) = self.scans.clone() else {
            return Ok(None);
        };
        if Instant::now() >= self.scan_at {
            self.kept.clear();
            self.scan_at = Instant::now() + TIDY_EVERY;
        }
        let back = crate::scan::mend(&self.root, records, &self.sites, &rule, &mut self.kept);
        let listed = chain(&self.root);
        if back.is_empty() && listed == self.names {
            return Ok(None);
        }
        if back.is_empty() {
            eprintln!(
                "host: scan: the list reads {listed:?} and the host's view {:?}",
                self.names
            );
        }
        let before = self.names[self.kernel].clone();
        let sites = Arc::clone(&self.sites);
        let Some(placed) = Self::start(&self.root, &sites, records)? else {
            return Ok(None);
        };
        *self = placed;
        self.sites.pass("scan.place:after");
        Ok(Some(self.names[self.kernel] != before))
    }

    pub fn kernel_spool(&self) -> Result<IntakeSpool, OpenError> {
        IntakeSpool::open(&self.root.join(&self.names[self.kernel]))
    }

    fn refresh(&mut self) {
        let listed = chain(&self.root);
        if self.blind || listed.len() <= self.names.len() || !listed.starts_with(&self.names) {
            return;
        }
        for name in &listed[self.names.len()..] {
            match IntakeSpool::open(&self.root.join(name)) {
                Ok(handle) => {
                    self.names.push(name.clone());
                    self.handles.push(handle);
                }
                Err(error) => {
                    eprintln!("host: the listed spool {name} refused: {error:?}");
                    return;
                }
            }
        }
        eprintln!("host: the list reads {:?}", self.names);
    }

    pub fn after_pass(&mut self, seeking: bool, records: &dyn RecordStore) -> bool {
        if self.stale {
            return false;
        }
        self.refresh();
        let newest = self.handles.last().expect("a handle of the newest spool");
        if appended(newest).is_some_and(|count| count >= self.after) {
            self.replace();
        }
        let behind = self.kernel + 1 < self.names.len();
        let old = &self.handles[self.kernel];
        let done = if self.by_cursor {
            passed(old, records)
        } else {
            drained(old)
        };
        let moves = seeking && behind && (self.early || done);
        let follows = self.appends && crate::list::follows();
        moves && !(follows && (self.stale || chain(&self.root) != self.names))
    }

    fn replace(&mut self) {
        let (name, handle) = match self.made.take() {
            Some(made) => made,
            None => {
                let ever = match self.appends {
                    true => crate::list::read(&self.root).ever,
                    false => Vec::new(),
                };
                let free =
                    |name: &String| !self.root.join(name).exists() && !ever.contains(name);
                let mut numbered = (2..).map(|n| format!("{SPOOL}-{n}"));
                let name = numbered.find(free).expect("a free directory name");
                self.sites.pass("replace.create:before");
                let newest = self.handles.last().expect("a handle of the newest spool");
                let made = newest.replacement(&self.root.join(&name), crate::list::now());
                self.sites.pass("replace.create:after");
                match made {
                    Ok(handle) => {
                        if crate::scan::journals() {
                            crate::scan::journal(&self.root, &name, &handle);
                        }
                        (name, handle)
                    }
                    Err(OpenError::NowNotLater { .. }) => return,
                    Err(error) => {
                        eprintln!("host: the replacement at {name} answered {error:?}");
                        return;
                    }
                }
            }
        };
        self.sites.pass("replace.point:before");
        let gate = gate_file(&self.root);
        if let Some(gate) = &gate {
            gate.lock().expect("the host shuts the gate");
        }
        let lock = lock_file(&self.root);
        let waited = Instant::now();
        while lock.try_lock().is_err() {
            if waited.elapsed() > LOCK_WAIT {
                eprintln!("host: the producers' lock stays held, and {name} waits");
                self.made = Some((name, handle));
                return;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        self.sites.pass("replace.point:locked");
        if !self.blind && chain(&self.root) != self.names {
            lock.unlock().expect("the host frees the producers' lock");
            eprintln!("host: the list changed, and {name} stays unused");
            return;
        }
        let mut names = self.names.clone();
        names.push(name.clone());
        if self.appends {
            if crate::list::read(&self.root).ever.contains(&name) {
                lock.unlock().expect("the host frees the producers' lock");
                drop(handle);
                let removed = fs::remove_dir_all(self.root.join(&name)).is_ok();
                eprintln!(
                    "host: list: the name {name} was listed after the host picked it, and the host's new \
                     directory of that name is removed={removed}"
                );
                return;
            }
            let Some(base) = crate::scan::base_of(&handle) else {
                lock.unlock().expect("the host frees the producers' lock");
                eprintln!("host: the base of {name} did not read, and it stays unused");
                return;
            };
            crate::list::append(&self.root, &name, base);
            self.sites.pass("replace.point:renamed");
            let listed = chain(&self.root);
            lock.unlock().expect("the host frees the producers' lock");
            self.sites.pass("replace.point:after");
            let (own, follows) = (listed.contains(&name), crate::list::follows());
            if own && listed != names {
                crate::list::told_stale(&name, &listed, &self.names);
            } else if !own {
                crate::list::told_near(&name, &listed);
            }
            if listed == names || (own && !follows) {
                self.names = names;
                self.handles.push(handle);
                eprintln!("host: producers point at {name}");
            } else {
                self.stale = follows;
            }
            return;
        }
        write_chain(&self.root, &names);
        self.sites.pass("replace.point:renamed");
        lock.unlock().expect("the host frees the producers' lock");
        self.sites.pass("replace.point:after");
        self.names = names;
        self.handles.push(handle);
        eprintln!("host: producers point at {name}");
    }

    pub fn sites(&self) -> &Sites {
        &self.sites
    }

    pub fn moved(&mut self) {
        self.kernel += 1;
        eprintln!("host: the kernel moves to {}", self.names[self.kernel]);
    }

    pub fn retire(&mut self, records: &dyn RecordStore) -> bool {
        if crate::retire::form().is_none() {
            return true;
        }
        let finished = crate::retire::finish(&self.root, records, &self.sites);
        let (names, handles) = (&self.names, &self.handles);
        let tried =
            crate::retire::attempt(&self.root, records, &self.sites, names, handles, self.kernel);
        match tried {
            crate::retire::Attempt::Idle => finished == 0,
            crate::retire::Attempt::Held => {
                let behind = crate::retire::finish(&self.root, records, &self.sites);
                finished + behind == 0
            }
            crate::retire::Attempt::Retired(name) => {
                if let Some(at) = self.names.iter().position(|listed| *listed == name) {
                    self.names.remove(at);
                    self.handles.remove(at);
                    self.kernel -= usize::from(at < self.kernel);
                }
                false
            }
        }
    }

    pub fn tidy(&mut self, records: &dyn RecordStore) -> bool {
        let passed = &self.handles[..self.kernel];
        let due = Instant::now() >= self.tidy_at;
        if self.by_cursor && due {
            for (name, spool) in self.names.iter().zip(passed) {
                if self.carries {
                    carry(&self.root, name, spool, records, false, &self.sites);
                } else {
                    acknowledge_whole(name, spool);
                }
            }
            self.tidy_at = Instant::now() + TIDY_EVERY;
        } else if due
            && self.carries
            && self.kernel + 1 < self.names.len()
            && std::env::var_os(TIDY_OWN).is_some()
        {
            let (name, spool) = (&self.names[self.kernel], &self.handles[self.kernel]);
            carry(&self.root, name, spool, records, true, &self.sites);
            self.tidy_at = Instant::now() + TIDY_EVERY;
        }
        passed.iter().all(drained)
    }

    pub fn at_rest(&self, records: &dyn RecordStore) -> bool {
        let newest = self.handles.last().expect("a handle of the newest spool");
        let read = |source: &SourceId| {
            let last = newest.last(source).ok();
            last.is_some()
                && cursor_at(records, source) == last
                && newest.acked(source).ok() == last
        };
        self.kernel + 1 == self.names.len()
            && appended(newest).is_some_and(|count| count < self.after)
            && named().iter().all(read)
    }
}

pub struct Facts {
    pub stored: usize,
    pub acked: usize,
    pub appended: usize,
    pub drained: bool,
    pub unread: Result<usize, PortError>,
    pub note: String,
}

fn listed(names: &[String], name: &str) -> usize {
    let at = names.iter().position(|listed| listed == name);
    at.unwrap_or(names.len())
}

/// `fed_order` returns the goal numbers of `feed.log` sorted by the spool's place in `spool.at` and the
/// append's position.
pub fn fed_order(root: &Path, feeder: usize) -> Vec<usize> {
    let names = chain(root);
    let text = fs::read_to_string(root.join(FEED_LOGS[feeder])).unwrap_or_default();
    let mut appends = Vec::new();
    for line in text.lines() {
        let mut fields = line.split(' ');
        let name = fields.next().unwrap_or_default();
        let at = fields.next().and_then(|text| text.parse::<u64>().ok());
        let goal = fields.next().and_then(|text| text.parse::<usize>().ok());
        if let (Some(at), Some(goal)) = (at, goal) {
            appends.push((listed(&names, name), at, goal));
        }
    }
    appends.sort_unstable();
    appends.into_iter().map(|(_, _, goal)| goal).collect()
}

pub fn facts(root: &Path, source: &SourceId, cursor: Position) -> Result<Facts, String> {
    let names = chain(root);
    let unfed = SourceId::new("whole-unfed").expect("a source name");
    let mut spools = Vec::new();
    for name in &names {
        let opened = IntakeSpool::open(&root.join(name));
        let spool = opened.map_err(|error| format!("spool refused={error:?} at {name}"))?;
        let base = spool.acked(&unfed).expect("the spool's base reads").get();
        let planted = match crate::number(NEAR) {
            Some(near) if spools.is_empty() && *source == crate::source() => {
                (1_u64 << 20) - near as u64
            }
            _ => 0,
        };
        let base = base + planted;
        let acked = spool.acked(source).expect("the acknowledged position");
        let last = spool.last(source).expect("the last position").get();
        let read = spool.read(source, Position::START, 64);
        let unread = read.map(|batch| batch.arrivals().len());
        spools.push((base, acked.get(), last, unread));
    }
    let at = cursor.get();
    let mut gone = Vec::new();
    let (mut gone_stored, mut gone_all) = (0, 0);
    if crate::list::appends() {
        let listed = crate::list::read(root);
        let nth = sources().iter().position(|listed| listed == source);
        for (name, base) in &listed.retired {
            let counts = listed.counts.get(name);
            let count = nth.and_then(|nth| counts?.get(nth).copied());
            let count = count.unwrap_or(0) as usize;
            if cursor != Position::START && at <= base + (1 << 20) && counts.is_some() {
                return Err(format!("spool retired={name} at or above the cursor"));
            }
            gone_stored += if at > *base { count } else { 0 };
            gone_all += count;
            gone.push(format!("{name}:{count}"));
        }
    }
    let kernel = spools.iter().rposition(|(base, ..)| *base <= at);
    let kernel = kernel.unwrap_or(0);
    let count = |spool: &(u64, u64, u64, _)| (spool.2 - spool.0) as usize;
    let before: usize = spools[..kernel].iter().map(count).sum();
    let stored = gone_stored + before + at.saturating_sub(spools[kernel].0) as usize;
    let acked = spools.iter().map(|spool| (spool.1 - spool.0) as usize);
    let acked = gone_all + acked.sum::<usize>();
    let total: usize = gone_all + spools.iter().map(count).sum::<usize>();
    let newest = spools.last().expect("a list of one name or more").2;
    let drained = spools.iter().all(|spool| spool.1 == spool.2) && at == newest;
    let behind: Vec<String> = names
        .iter()
        .zip(&spools)
        .map(|(name, spool)| format!("{name}:{}/{}", spool.1 - spool.0, spool.2 - spool.0))
        .collect();
    let unread = spools.into_iter().map(|spool| spool.3).sum();
    let mut unused = Vec::new();
    let retired = crate::list::read(root).retired;
    for entry in fs::read_dir(root).into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let listed = names.contains(&name) || retired.iter().any(|(gone, _)| *gone == name);
        if !name.starts_with(&format!("{SPOOL}-")) || listed {
            continue;
        }
        let held = match IntakeSpool::open(&entry.path()) {
            Ok(spool) => format!("{name}:appended={:?}", appended(&spool)),
            Err(error) => format!("{name}:{error:?}"),
        };
        unused.push(held);
    }
    unused.sort();
    let of = if *source == crate::source() {
        String::new()
    } else {
        format!(" of {}", source.as_str())
    };
    let note = format!(
        "~ spools{of} acked/appended={behind:?} kernel={} unused={unused:?} gone={gone:?}",
        names[kernel]
    );
    Ok(Facts {
        stored,
        acked,
        appended: total,
        drained,
        unread,
        note,
    })
}

const STEP_SITES: [&str; 9] = [
    "replace.create:before",
    "replace.create:after",
    "replace.point:before",
    "replace.point:locked",
    "replace.point:renamed",
    "replace.point:after",
    "replace.move:before",
    "replace.move:dropped",
    "replace.move:after",
];

const CARRY_SITES: [&str; 5] = [
    "carry.read:after",
    "carry.check:after",
    "carry.append:after",
    "carry.ack:before",
    "carry.ack:after",
];

struct Ran {
    label: String,
    hosts: Vec<HostEnd>,
    differing: Vec<String>,
    notes: Vec<String>,
    /// `unlogged` counts stored appends that the append logs lack when the sole report difference is an
    /// oracle state with one `i1_a/I1.a` entry per source that has such an append and `end=[]`.
    unlogged: usize,
}

/// `log_gaps` returns, for each source, its stored appends in excess of its distinct logged
/// `(spool, position)` pairs. Feeder 0 also counts `crate::goals() - crate::fed()` toward its accounted
/// appends.
fn log_gaps(root: &Path) -> Vec<usize> {
    if crate::waits() {
        return Vec::new();
    }
    let mut gaps = Vec::new();
    for (feeder, source) in sources().iter().enumerate() {
        let Ok(facts) = facts(root, source, Position::START) else {
            return Vec::new();
        };
        let text = fs::read_to_string(root.join(FEED_LOGS[feeder])).unwrap_or_default();
        let mut logged = std::collections::BTreeSet::new();
        for line in text.lines() {
            let mut fields = line.split(' ');
            logged.insert((fields.next(), fields.next()));
        }
        let laid = if feeder == 0 {
            crate::goals() - crate::fed()
        } else {
            0
        };
        gaps.push(facts.appended.saturating_sub(laid + logged.len()));
    }
    gaps
}

fn spools_of(root: &Path, of: &[SourceId]) -> String {
    let unfed = SourceId::new("whole-unfed").expect("a source name");
    let mut told = Vec::new();
    for name in chain(root) {
        let line = match IntakeSpool::open(&root.join(&name)) {
            Ok(spool) => {
                let base = spool.acked(&unfed).map_or(0, Position::get);
                let each = of.iter().map(|source| {
                    let acked = spool.acked(source).map(|at| at.get() - base);
                    let last = spool.last(source).map(|at| at.get() - base);
                    format!("{acked:?}/{last:?}")
                });
                format!("{name}:{}", each.collect::<Vec<_>>().join("+"))
            }
            Err(error) => format!("{name}:{error:?}"),
        };
        told.push(line);
    }
    told.join(" ")
}

fn sample(root: &Path, every: Duration, done: &std::sync::atomic::AtomicBool) {
    let started = Instant::now();
    let mut log = File::create(root.join(SAMPLES)).expect("the samples' file");
    while !done.load(Ordering::Relaxed) {
        let line = spools_of(root, &sources());
        writeln!(log, "{} {line}", started.elapsed().as_millis())
            .expect("the samples' file takes a line");
        std::thread::sleep(every);
    }
}

fn carries(root: &Path) -> Vec<String> {
    let mut told = Vec::new();
    for entry in fs::read_dir(root).into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if !name.starts_with("host-") || !name.ends_with(".err") {
            continue;
        }
        let text = fs::read_to_string(entry.path()).unwrap_or_default();
        let copies = text.lines().filter_map(|line| {
            let rest = line.split(" deliveries checked, ").nth(1)?;
            rest.split(' ').next()?.parse::<usize>().ok()
        });
        let copies: Vec<usize> = copies.collect();
        let full = |line: &&str| line.contains(tod_intake_spool::LOG_FULL);
        let refused = text.lines().filter(full).count();
        if !copies.is_empty() || refused > 0 {
            let sum: usize = copies.iter().sum();
            told.push(format!(
                "{name} rounds={} copies={sum} {copies:?} refused={refused}",
                copies.len()
            ));
        }
    }
    told.sort();
    told
}

fn halt_spool<'scope, 'env>(
    scope: &'scope std::thread::Scope<'scope, 'env>,
    root: &'env Path,
    shape: Shape,
    halt: Duration,
) -> (usize, std::thread::ScopedJoinHandle<'scope, String>) {
    let name = match std::env::var(crate::halt::HALT_SPOOL) {
        Ok(name) if name == "stranded" => {
            let unread = |name: &&String| {
                let spool = IntakeSpool::open(&root.join(name.as_str()));
                spool.is_ok_and(|spool| {
                    sources().iter().any(|source| {
                        let (acked, last) = (spool.acked(source), spool.last(source));
                        !matches!((acked, last), (Ok(acked), Ok(last)) if acked == last)
                    })
                })
            };
            let names = chain(root);
            let held = names.iter().find(unread);
            held.cloned().unwrap_or_else(|| SPOOL.to_owned())
        }
        Ok(name) => name,
        Err(_) => SPOOL.to_owned(),
    };
    let primer = crate::halt::prime(&root.join(&name));
    let pin = crate::halt::hold(root, shape, &name);
    drop(primer);
    crate::halt::lengthen(root, &name);
    let tries = pin.tries;
    let reader = scope.spawn(move || {
        std::thread::sleep(halt / 2);
        let told = format!(
            "the reader stood in {name}; at half time: spools acked/last {}; {}",
            spools_of(root, &sources()),
            crate::operator(root, "status", None)
        );
        std::thread::sleep(halt / 2);
        pin.release();
        told
    });
    (tries, reader)
}

fn cut_root(run: &Path, shape: Shape, name: &str, cuts: &[Cut]) -> Ran {
    let root = crate::scratch(run, name, shape);
    let stranger = std::env::var(crate::scan::STRANGER).ok();
    let laid_late = stranger
        .as_deref()
        .and_then(|kind| kind.strip_suffix(",late"));
    if let (Some(kind), None) = (&stranger, laid_late) {
        crate::scan::lay(&root, kind);
    }
    if let Ok(kind) = std::env::var(crate::list::LAID) {
        crate::list::lay(&root, &kind);
    }
    let halt = crate::number(crate::halt::HALT_MS);
    let halt = halt.map(|millis| Duration::from_millis(millis as u64));
    let later = (halt.is_some() && std::env::var_os(crate::halt::HALT_LATER).is_some())
        || std::env::var_os(NAMED_LATER).is_some()
        || std::env::var_os(crate::scan::LATER).is_some()
        || std::env::var_os(crate::list::GONE).is_some()
        || laid_late.is_some();
    let first = [Cut::Named("replace.point:after")];
    let first_alone =
        std::env::var_os(NAMED_FIRST).is_some() || std::env::var_os(EARLY_FIRST).is_some();
    let planned: Vec<&Cut> = match halt {
        Some(_) if !first_alone => first.iter().chain(cuts).collect(),
        _ => cuts.iter().collect(),
    };
    let err = File::create(root.join("feed.err")).expect("the feeder's log");
    let mut feeder = crate::role(&root, "feed", shape)
        .stderr(err)
        .stdout(Stdio::null())
        .spawn()
        .expect("the feeder starts");
    let second = (sources().len() > 1).then(|| {
        let err = File::create(root.join("feed-b.err")).expect("the second feeder's log");
        let mut command = crate::role(&root, "feed", shape);
        command.env(FEEDER, "1").stderr(err).stdout(Stdio::null());
        command.spawn().expect("the second feeder starts")
    });
    let gap = Duration::from_millis(crate::number(GAP_MS).unwrap_or(300) as u64);
    let peers = crate::number(PAIR).unwrap_or(usize::from(std::env::var_os(PAIR).is_some()));
    let (mut hosts, mut killed_at) = (Vec::<HostEnd>::new(), Vec::new());
    let (mut behind_first, mut left) = (None, None);
    if first_alone {
        let mut none = (None, Vec::new());
        let limit = crate::number(FIRST_LIMIT_MS).map(|millis| millis as u64);
        hosts.push(crate::run_host_with(
            &root,
            shape,
            &Cut::None,
            "first",
            &mut none,
            limit,
        ));
        let before = crate::report(&root, shape);
        let differing = crate::differences(&before, &shape.settled());
        left = before.iter().find_map(|line| {
            let count = line.split("unread=Ok(").nth(1)?;
            count.split(')').next()?.parse::<usize>().ok()
        });
        let status = crate::operator(&root, "status", None);
        let mut told = format!("~ behind the first host: differs {differing:?}; {status}");
        if std::env::var_os(LATE_FEED).is_some() {
            let late = crate::goals() + 1;
            let arrival = crate::fixture::goal_arrival(late);
            let (spool, at) = Producer::new(&root)
                .append(&source(), &arrival)
                .expect("the late delivery is appended");
            let mut log = OpenOptions::new()
                .append(true)
                .open(root.join(FEED_LOG))
                .expect("the feeder's log opens");
            writeln!(log, "{spool} {} {late}", at.get()).expect("the log takes a line");
            told.push_str(&format!("; a late delivery went to {spool}"));
        }
        behind_first = Some(told);
    }
    let last = [Cut::None];
    let (mut stops, mut halted) = (None, None);
    let sampled = std::sync::atomic::AtomicBool::new(false);
    std::thread::scope(|scope| {
        let root = &root;
        if let Some(every) = crate::number(SAMPLE_MS) {
            let every = Duration::from_millis(every as u64);
            let sampled = &sampled;
            scope.spawn(move || sample(root, every, sampled));
        }
        let mut reader = None;
        if let (true, Some(halt)) = (first_alone, halt) {
            let (tries, held) = halt_spool(scope, root, shape, halt);
            stops = Some(tries);
            reader = Some(held);
        }
        let beside: Vec<_> = (1..=peers)
            .map(|nth| {
                scope.spawn(move || {
                    let tag = match nth {
                        1 => "peer".to_owned(),
                        _ => format!("peer-{nth}"),
                    };
                    let mut none = (None, Vec::new());
                    crate::run_host(root, shape, &Cut::None, &tag, &mut none)
                })
            })
            .collect();
        for (nth, cut) in planned.iter().copied().chain(&last).enumerate() {
            let tag = format!("{nth}");
            let mut beside = (None, Vec::new());
            let end = crate::run_host(root, shape, cut, &tag, &mut beside);
            let killed = end.signal == Some(9);
            let announced = end.at.clone();
            match beside.0 {
                Some(second) if second.signal.is_some() && !killed => {
                    hosts.push(second);
                    hosts.push(end);
                }
                second => {
                    hosts.push(end);
                    hosts.extend(second);
                }
            }
            if !killed {
                break;
            }
            let passed = crate::lines_of(&root.join(SITE_LOG));
            killed_at.push(announced.unwrap_or_else(|| passed.last().cloned().unwrap_or_default()));
            if let (0, false, Some(halt)) = (nth, first_alone, halt) {
                let (tries, held) = halt_spool(scope, root, shape, halt);
                stops = Some(tries);
                reader = Some(held);
            }
            std::thread::sleep(gap);
        }
        for peer in beside {
            hosts.push(peer.join().expect("the peer host's thread ends"));
        }
        halted = reader.map(|reader| reader.join().expect("the reader's thread ends"));
        sampled.store(true, Ordering::Relaxed);
    });
    let fed = feeder.wait().expect("the feeder is collected");
    let fed = match second {
        Some(mut second) => {
            let also = second.wait().expect("the second feeder is collected");
            fed.success() && also.success()
        }
        None => fed.success(),
    };
    let mut stranded = None;
    let mut gone = None;
    if later {
        if let Some(kind) = laid_late {
            crate::scan::lay(&root, kind);
        }
        if let Ok(which) = std::env::var(crate::list::GONE) {
            gone = crate::list::remove(&root, &which);
        }
        let before = crate::report(&root, shape);
        let differing = crate::differences(&before, &shape.settled());
        stranded = Some((differing, crate::operator(&root, "status", None)));
        let mut none = (None, Vec::new());
        let limit = crate::number(LATER_LIMIT_MS).map(|millis| millis as u64);
        hosts.push(crate::run_host_with(
            &root,
            shape,
            &Cut::None,
            "later",
            &mut none,
            limit,
        ));
    }
    let orphans = crate::standing_peers(&root, Duration::from_secs(5));
    let report = crate::report(&root, shape);
    let mut differing = crate::differences(&report, &shape.settled());
    // The report matcher expects one `i1_a/I1.a` entry per source with a positive gap.
    let gaps = log_gaps(&root);
    let short = gaps.iter().filter(|excess| **excess > 0).count();
    let lone = format!("oracle state={:?} end=[]", vec!["i1_a/I1.a"; short]);
    let unlogged = if short > 0 && differing == [lone] {
        differing.clear();
        gaps.iter().sum()
    } else {
        0
    };
    let timed_out = |end: &HostEnd| later && end.code == Some(crate::host::TIMED_OUT);
    let unsettled = |end: &HostEnd| end.signal.is_none() && end.code != Some(0) && !timed_out(end);
    let judged = if first_alone { &hosts[1..] } else { &hosts[..] };
    if hosts.last().is_none_or(|end| end.signal.is_some()) || judged.iter().any(unsettled) {
        differing.insert(0, "a host's status".to_owned());
    }
    if !fed {
        differing.insert(0, "the feeder's status".to_owned());
    }
    if orphans > 0 {
        differing.insert(0, format!("{orphans} peers stand"));
    }
    let stored: usize = sources()
        .iter()
        .filter_map(|source| facts(&root, source, Position::START).ok())
        .map(|facts| facts.appended)
        .sum();
    let copies = stored.saturating_sub(crate::goals());
    if !crate::waits()
        && let (Some(times), Some(left)) = (crate::number(COPIES_TIMES), left)
        && copies > times * left
    {
        let told = format!("{copies} appends above the goals for {left} stranded deliveries");
        differing.insert(0, told);
    }
    let noted = |line: &&String| {
        let waited = crate::waits() && line.starts_with("~ waits");
        waited || line.starts_with("~ spools") || line.starts_with("~ late")
    };
    let mut notes: Vec<String> = report.iter().filter(noted).cloned().collect();
    notes.extend(behind_first);
    notes.extend(crate::scan::told(&root));
    notes.extend(crate::list::told(&root));
    if let Some((note, lines)) = crate::retire::told(&root) {
        notes.push(note);
        differing.extend(lines);
    }
    notes.extend(gone.map(|name| format!("~ gone: the directory of {name} was moved away")));
    let carried = carries(&root);
    if !carried.is_empty() {
        notes.push(format!(
            "~ carries: {stored} appends stored for {} goals; {carried:?}",
            crate::goals()
        ));
    }
    if let (Some(stops), Some(told)) = (stops, halted) {
        let (by_hosts, by_feeder) = crate::halt::refused(&root);
        notes.push(format!(
            "~ halt: the reader held a mark at stop {stops}; LOG_FULL lines of hosts {by_hosts}, of the \
             feeder {by_feeder}; settled {:?}; {told}",
            crate::halt::settled_lines(&root)
        ));
    }
    if let Some((differing, status)) = stranded {
        notes.push(format!(
            "~ before the later host: differs {differing:?}; {status}"
        ));
    }
    if !differing.is_empty() {
        notes.push(crate::operator(&root, "status", None));
        let told = |line: &&String| line.starts_with("spool ") || line.starts_with("events ");
        notes.extend(report.iter().filter(told).cloned());
    }
    let stood = hosts.iter().find_map(|end| end.at.clone());
    let label = match cuts {
        [Cut::After(delay)] => format!("timed {} us", delay.as_micros()),
        [Cut::Stall(site)] => {
            let passed = crate::lines_of(&run.join("clean").join(SITE_LOG));
            let near = passed.get(*site as usize - 1).cloned().unwrap_or_default();
            format!("{name}, the clean run's site {near}, stood at {stood:?}")
        }
        [Cut::StallNamed(_)] => format!("{name}, stood at {stood:?}"),
        [Cut::StallThen(..)] => format!("{name}, stood at {stood:?}, then {killed_at:?}"),
        _ => format!("{name} at {killed_at:?}"),
    };
    Ran {
        label,
        hosts,
        differing,
        notes,
        unlogged,
    }
}

pub fn sweep(shape: Shape) {
    assert!(after().is_some(), "the case reads {REPLACE}");
    let run = crate::new_run();
    let clean = cut_root(&run, shape, "clean", &[]);
    let sites = crate::lines_of(&run.join("clean").join(SITE_LOG));
    let took = clean.hosts[0].took;
    println!(
        "clean run of {shape:?}: {:?}, {} sites, {:?}",
        clean.hosts,
        sites.len(),
        clean.notes
    );
    assert!(
        clean.differing.is_empty(),
        "the clean run differs: {:?}",
        clean.differing
    );
    let mut steps: BTreeMap<&str, usize> = BTreeMap::new();
    for site in &sites {
        let name = site.split(' ').nth(1).unwrap_or_default();
        if let Some(step) = STEP_SITES.iter().find(|step| **step == name) {
            *steps.entry(step).or_default() += 1;
        }
    }
    println!("clean run's step sites: {steps:?}");
    let kinds =
        std::env::var("TOD_WHOLE_CUTS").unwrap_or_else(|_| "step,kill,timed,drawn".to_owned());
    let has = |kind: &str| kinds.split(',').any(|named| named == kind);
    let mut cuts: Vec<(String, Vec<Cut>)> = Vec::new();
    if has("step") {
        for (nth, site) in STEP_SITES.iter().enumerate() {
            cuts.push((format!("step-{nth}"), vec![Cut::Named(site)]));
        }
    }
    if has("kill") {
        let most = crate::number("TOD_WHOLE_KILL_MAX").unwrap_or(sites.len()) as u64;
        for ordinal in 1..=most.min(sites.len() as u64) {
            cuts.push((format!("kill-{ordinal:03}"), vec![Cut::Site(ordinal)]));
        }
    }
    if has("stall") {
        let free = std::env::var_os(STALL_FREE).is_some();
        let locked =
            |site: &String| site.ends_with(".point:locked") || site.ends_with(".point:renamed");
        for ordinal in 1..=sites.len() as u64 {
            if free && locked(&sites[ordinal as usize - 1]) {
                continue;
            }
            cuts.push((format!("stall-{ordinal:03}"), vec![Cut::Stall(ordinal)]));
        }
    }
    if has("carry") {
        for round in 0..crate::number(CARRY_ROUNDS).unwrap_or(1) {
            for (nth, site) in CARRY_SITES.iter().enumerate() {
                let kill = format!("carry-kill-{nth}-{round}");
                cuts.push((kill, vec![Cut::Named(site)]));
                let stall = format!("carry-stall-{nth}-{round}");
                cuts.push((stall, vec![Cut::StallNamed(site)]));
            }
        }
    }
    if has("retire") {
        for round in 0..crate::number(CARRY_ROUNDS).unwrap_or(1) {
            for (nth, site) in crate::retire::SITES.iter().enumerate() {
                let kill = format!("retire-kill-{nth}-{round}");
                cuts.push((kill, vec![Cut::Named(site)]));
                let stall = format!("retire-stall-{nth}-{round}");
                cuts.push((stall, vec![Cut::StallNamed(site)]));
            }
        }
    }
    if has("scan") {
        let every = crate::number(SCAN_EVERY).unwrap_or(8).max(1);
        let upto = crate::number(SCAN_UPTO).unwrap_or(sites.len());
        let named: &[&'static str] = if crate::list::appends() {
            &crate::list::SITES
        } else {
            &crate::scan::SITES
        };
        for ordinal in (1..=upto.min(sites.len()) as u64).step_by(every) {
            for (nth, site) in named.iter().copied().enumerate() {
                let kill = format!("scan-kill-{nth}-{ordinal:03}");
                cuts.push((kill, vec![Cut::StallThen(ordinal, site, true)]));
                let stall = format!("scan-stall-{nth}-{ordinal:03}");
                cuts.push((stall, vec![Cut::StallThen(ordinal, site, false)]));
            }
        }
    }
    if has("stallstep") {
        let free = |site: &&&str| !site.ends_with(":locked") && !site.ends_with(":renamed");
        for round in 0..crate::number(CARRY_ROUNDS).unwrap_or(1) {
            for (nth, site) in STEP_SITES.iter().filter(free).enumerate() {
                let name = format!("stallstep-{nth}-{round}");
                cuts.push((name, vec![Cut::StallNamed(site)]));
            }
        }
    }
    if has("carry2") {
        for round in 0..crate::number(CARRY_ROUNDS).unwrap_or(1) {
            for (first, earlier) in CARRY_SITES.iter().enumerate() {
                for (second, later) in CARRY_SITES.iter().enumerate() {
                    let name = format!("carry2-{first}{second}-{round}");
                    cuts.push((name, vec![Cut::Named(earlier), Cut::Named(later)]));
                }
            }
        }
    }
    if has("loop") {
        let after = Duration::from_millis(crate::number(LOOP_MS).unwrap_or(4_000) as u64);
        for kills in 1..=crate::number(LOOP).unwrap_or(4) {
            cuts.push((format!("loop-{kills}"), vec![Cut::After(after); kills]));
        }
    }
    if has("timed") {
        let timed = crate::number("TOD_WHOLE_TIMED").unwrap_or(48) as u32;
        let over = crate::number("TOD_WHOLE_TIMED_OVER_MS");
        let over = over.map_or(took * 5 / 4, |millis| Duration::from_millis(millis as u64));
        for nth in 0..timed {
            let delay = over * nth / timed.max(1);
            cuts.push((format!("timed-{nth:03}"), vec![Cut::After(delay)]));
        }
    }
    if has("drawn") {
        let roots = crate::number("TOD_WHOLE_RACES").unwrap_or(16) as u64;
        let mut state = crate::number("TOD_SEED").unwrap_or(1) as u64;
        for nth in 0..roots {
            let mut kills = Vec::new();
            for _ in 0..4 {
                state = state
                    .wrapping_mul(6_364_136_223_846_793_005)
                    .wrapping_add(1_442_695_040_888_963_407);
                let micros = (state >> 33) % (took.as_micros() as u64 / 2).max(1);
                kills.push(Cut::After(Duration::from_micros(micros)));
            }
            cuts.push((format!("drawn-{nth:03}"), kills));
        }
    }
    println!(
        "replace sweep of {shape:?}: {} roots under {run:?}",
        cuts.len()
    );
    let next = AtomicUsize::new(0);
    let outcomes = Mutex::new(Vec::new());
    let workers = std::thread::available_parallelism().map_or(4, |n| n.get().min(16));
    let workers = crate::number(WIDTH).unwrap_or(workers).max(1);
    std::thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| {
                loop {
                    let at = next.fetch_add(1, Ordering::SeqCst);
                    let Some((name, kills)) = cuts.get(at) else {
                        return;
                    };
                    let ran = cut_root(&run, shape, name, kills);
                    outcomes.lock().expect("no worker panicked").push((at, ran));
                }
            });
        }
    });
    let mut outcomes = outcomes.into_inner().expect("no worker panicked");
    outcomes.sort_by_key(|(at, _)| *at);
    let (mut failed, mut kills, mut stalls, mut unlogged) = (0, 0, 0, 0);
    for (_, ran) in &outcomes {
        stalls += usize::from(ran.label.contains("stood at Some"));
        let verdict = if !ran.differing.is_empty() {
            failed += 1;
            format!("DIFFERS {:?}", ran.differing)
        } else if ran.unlogged > 0 {
            unlogged += 1;
            format!(
                "same but for {} appends that no log line names",
                ran.unlogged
            )
        } else {
            "same".to_owned()
        };
        let ends = ran.hosts.iter().map(|end| {
            let how = end.signal.map_or(end.code, |signal| Some(-signal));
            (how, end.took.as_millis())
        });
        let ends: Vec<_> = ends.collect();
        kills += ran.hosts.iter().filter(|end| end.signal == Some(9)).count();
        println!("{:<60} hosts {ends:?}: {verdict}", ran.label);
        for note in &ran.notes {
            println!("    {note}");
        }
    }
    println!(
        "replace sweep of {shape:?}: {} roots, {kills} kills, {stalls} stalls, {unlogged} with an \
         unlogged append, {failed} differ",
        outcomes.len()
    );
    assert_eq!(failed, 0, "every cut ends in the clean run's state");
}
