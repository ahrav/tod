//! With `TOD_WHOLE_LIST=append`, hosts publish spools by appending entries to `spool.at`. Each entry is one
//! line, `<name> <base> end`. `append` writes it with a leading newline in one `write` call on a file opened
//! for append, then syncs the file and the root.
//!
//! `read` takes the complete entries in the file's order. It keeps an entry if its name differs from every
//! previously kept name and its base differs from every previously kept base by at least 2^21. When two
//! entries conflict by name or base, the first kept entry takes precedence. `names` returns the root's first
//! spool followed by the kept entries sorted by base.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::os::unix::fs::FileExt;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock, PoisonError};

use tod_core::ports::record_store::RecordStore;
use tod_core::records::Timestamp;
use tod_store_sqlite::system_clock;

use crate::SPOOL;

pub const LIST: &str = "TOD_WHOLE_LIST";
/// A positive `TOD_WHOLE_CLOCK_MS` makes `now` return the system time rounded down to a multiple of that many
/// milliseconds.
pub const CLOCK_MS: &str = "TOD_WHOLE_CLOCK_MS";
/// With `TOD_WHOLE_LIST_LAID=torn`, `lay` leaves `spool.at` ending at the entry's base field.
pub const LAID: &str = "TOD_WHOLE_LIST_LAID";
pub const GONE: &str = "TOD_WHOLE_LIST_GONE";
pub const RETIRE: &str = "TOD_WHOLE_LIST_RETIRE";
pub const READER: &str = "TOD_WHOLE_LIST_READER";
const PHANTOM: &str = "spool-77";
const FILE: &str = "spool.at";
const FLOOR: u64 = 1 << 21;
const RANGE: u64 = 1 << 20;
const END: &str = "end";
const GONE_MARK: &str = "gone";
const HELD_BACK: &str = "a stored cursor stands in or below its range";
const RETIRED: &str = "is retired";
const STALE: &str = "is listed from a stale view";
const NEAR: &str = "stands within the floor of a listed spool";
const ANEW: &str = "the host takes its place anew";

pub const SITES: [&str; 3] = [
    "replace.point:renamed",
    "replace.point:after",
    "list.place:after",
];

pub fn appends() -> bool {
    std::env::var(LIST).is_ok_and(|form| form == "append" || form == "append-alone")
}

pub fn follows() -> bool {
    std::env::var(LIST).is_ok_and(|form| form == "append")
}

pub fn now() -> Timestamp {
    let now = system_clock();
    match crate::number(CLOCK_MS) {
        Some(step) if step > 0 => {
            let step = step as u64;
            Timestamp::from_millis(now.as_millis() / step * step)
        }
        _ => now,
    }
}

#[derive(Default, Clone, Debug, PartialEq)]
pub struct Listed {
    /// The kept entries, sorted by base.
    pub kept: Vec<(String, u64)>,
    /// After skipping previously kept names, `read` records names here when their bases differ from a
    /// previously kept base by less than `FLOOR`.
    pub near: Vec<String>,
    /// `read` increments `torn` for each nonempty line with malformed fields or an invalid `u64` base.
    pub torn: usize,
    /// The count of kept entries whose base is less than the base of an entry kept before them.
    pub ahead: usize,
    /// `read` records each retired name with the base from its first valid `GONE_MARK` line.
    pub retired: Vec<(String, u64)>,
    /// `read_whole` keeps the counts of each name's last valid `GONE_MARK` line of five fields.
    pub counts: BTreeMap<String, Vec<u64>>,
    pub ever: Vec<String>,
}

type Entry<'line> = (&'line str, u64, bool, Option<Vec<u64>>);

fn entry_of(line: &str) -> Option<Entry<'_>> {
    let fields: Vec<&str> = line.split(' ').collect();
    match fields[..] {
        [name, base, mark @ (END | GONE_MARK)] => {
            let base = base.parse::<u64>().ok()?;
            Some((name, base, mark == GONE_MARK, None))
        }
        [name, base, GONE_MARK, counts, END] => {
            let parsed = counts.split(',').map(str::parse::<u64>);
            let counted = parsed.collect::<Result<Vec<u64>, _>>().ok()?;
            Some((name, base.parse::<u64>().ok()?, true, Some(counted)))
        }
        _ => None,
    }
}

pub fn read(root: &Path) -> Listed {
    if std::env::var(READER).is_ok_and(|kind| kind == "place") {
        return read_from_place(root);
    }
    read_whole(root)
}

pub fn read_whole(root: &Path) -> Listed {
    let text = fs::read_to_string(root.join(FILE)).unwrap_or_default();
    let mut listed = Listed::default();
    let mut highest = 0;
    for line in text.lines().filter(|line| !line.is_empty()) {
        let Some((name, base, gone, counted)) = entry_of(line) else {
            listed.torn += 1;
            continue;
        };
        listed.ever.push(name.to_owned());
        let retired = listed.retired.iter().any(|(retired, _)| retired == name);
        if gone {
            listed.kept.retain(|(kept, _)| kept != name);
            if !retired {
                listed.retired.push((name.to_owned(), base));
            }
            listed.counts.extend(counted.map(|counts| (name.to_owned(), counts)));
            continue;
        }
        if retired || listed.kept.iter().any(|(kept, _)| kept == name) {
            continue;
        }
        let near = |(_, other): &(String, u64)| base.abs_diff(*other) < FLOOR;
        if listed.kept.iter().chain(&listed.retired).any(near) {
            listed.near.push(name.to_owned());
            continue;
        }
        listed.ahead += usize::from(base < highest);
        highest = highest.max(base);
        listed.kept.push((name.to_owned(), base));
    }
    listed.kept.sort_by_key(|(_, base)| *base);
    listed
}

pub fn names(root: &Path) -> Vec<String> {
    let listed = read(root);
    let first = !listed.retired.iter().any(|(gone, _)| gone == SPOOL);
    let kept = listed.kept.into_iter().map(|(name, _)| name);
    let first = first.then(|| SPOOL.to_owned());
    first.into_iter().chain(kept).collect()
}

#[derive(Default)]
pub struct Place {
    at: u64,
    tail: Vec<u8>,
    listed: Listed,
    by_base: BTreeMap<u64, String>,
    kept: BTreeMap<String, u64>,
    retired: BTreeSet<String>,
    retired_bases: BTreeSet<u64>,
    highest: u64,
    pub anew: usize,
}

impl Place {
    fn take(&mut self, line: &str) {
        let Some((name, base, gone, counted)) = entry_of(line) else {
            self.listed.torn += 1;
            return;
        };
        self.listed.ever.push(name.to_owned());
        let retired = self.retired.contains(name);
        if gone {
            if let Some(kept) = self.kept.remove(name) {
                self.by_base.remove(&kept);
            }
            if !retired {
                self.listed.retired.push((name.to_owned(), base));
                self.retired.insert(name.to_owned());
                self.retired_bases.insert(base);
            }
            let counts = counted.map(|counts| (name.to_owned(), counts));
            self.listed.counts.extend(counts);
            return;
        }
        if retired || self.kept.contains_key(name) {
            return;
        }
        let within = base.saturating_sub(FLOOR - 1)..=base.saturating_add(FLOOR - 1);
        let near = self.by_base.range(within.clone()).next().is_some()
            || self.retired_bases.range(within).next().is_some();
        if near {
            self.listed.near.push(name.to_owned());
            return;
        }
        self.listed.ahead += usize::from(base < self.highest);
        self.highest = self.highest.max(base);
        self.by_base.insert(base, name.to_owned());
        self.kept.insert(name.to_owned(), base);
    }

    pub fn advance(&mut self, root: &Path) {
        let opened = File::open(root.join(FILE));
        let len = opened
            .as_ref()
            .ok()
            .and_then(|file| file.metadata().ok())
            .map_or(0, |meta| meta.len());
        let mut fresh = len < self.at;
        if let (Ok(file), false, false) = (&opened, fresh, self.tail.is_empty()) {
            let mut held = vec![0; self.tail.len()];
            let start = self.at - self.tail.len() as u64;
            fresh = file.read_exact_at(&mut held, start).is_err() || held != self.tail;
        }
        if fresh {
            let anew = self.anew + 1;
            *self = Self {
                anew,
                ..Self::default()
            };
        }
        let Ok(file) = opened else {
            return;
        };
        let mut bytes = vec![0; (len - self.at) as usize];
        if bytes.is_empty() || file.read_exact_at(&mut bytes, self.at).is_err() {
            return;
        }
        let Some(end) = bytes.iter().rposition(|byte| *byte == b'\n') else {
            return;
        };
        let whole = &bytes[..=end];
        let text = String::from_utf8_lossy(whole);
        for line in text.lines().filter(|line| !line.is_empty()) {
            self.take(line);
        }
        self.at += whole.len() as u64;
        self.tail.extend_from_slice(whole);
        let cut = self.tail.len().saturating_sub(16);
        self.tail.drain(..cut);
    }

    pub fn listed(&self) -> Listed {
        let mut listed = self.listed.clone();
        let kept = self.by_base.iter();
        listed.kept = kept.map(|(base, name)| (name.clone(), *base)).collect();
        listed
    }
}

fn read_from_place(root: &Path) -> Listed {
    static PLACES: OnceLock<Mutex<HashMap<PathBuf, Place>>> = OnceLock::new();
    let places = PLACES.get_or_init(Mutex::default);
    let mut places = places.lock().unwrap_or_else(PoisonError::into_inner);
    let place = places.entry(root.to_owned()).or_default();
    place.advance(root);
    place.listed()
}

pub fn append(root: &Path, name: &str, base: u64) {
    write(root, name, base, END);
}

pub fn append_gone(root: &Path, name: &str, base: u64, counts: &[u64]) {
    let counts: Vec<String> = counts.iter().map(u64::to_string).collect();
    let mark = format!("{GONE_MARK} {} {END}", counts.join(","));
    write(root, name, base, &mark);
}

fn write(root: &Path, name: &str, base: u64, mark: &str) {
    let mut file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(root.join(FILE))
        .expect("the list opens");
    // The leading newline ends a line that an earlier writer left without one.
    let entry = format!("\n{name} {base} {mark}\n");
    let written = file
        .write(entry.as_bytes())
        .expect("the list takes an entry");
    assert_eq!(written, entry.len(), "the list takes its entry whole");
    file.sync_all().expect("the list syncs");
    let dir = File::open(root).expect("the root opens");
    dir.sync_all().expect("the root syncs");
}

/// `retire` requires `appends()` to return true and the environment variable named by `RETIRE` to be set.
/// A kept entry qualifies when its directory is missing and the stored cursor of every named source is
/// greater than the entry's base plus `RANGE`. For each qualifying entry, `retire` appends a `GONE_MARK`
/// line under the producers' lock only if it acquires the lock before `LOCK_WAIT` elapses. It returns the
/// count of lines it appended.
pub fn retire(root: &Path, records: &dyn RecordStore) -> usize {
    if !appends() || std::env::var_os(RETIRE).is_none() {
        return 0;
    }
    let missing = |(name, _): &(String, u64)| !root.join(name).exists();
    let gone: Vec<(String, u64)> = read(root).kept.into_iter().filter(missing).collect();
    let mut retired = 0;
    for (name, base) in gone {
        let above = |source: &tod_core::records::SourceId| {
            let cursor = crate::replace::cursor_at(records, source);
            cursor.is_some_and(|cursor| cursor.get() > base + RANGE)
        };
        if !crate::replace::named().iter().all(above) {
            eprintln!("host: list: {name} is listed, its directory is gone, and {HELD_BACK}");
            continue;
        }
        let lock = crate::replace::lock_file(root);
        let waited = std::time::Instant::now();
        while lock.try_lock().is_err() && waited.elapsed() < crate::replace::LOCK_WAIT {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        if waited.elapsed() >= crate::replace::LOCK_WAIT {
            eprintln!("host: list: the producers' lock stays held, and {name} stays listed");
            continue;
        }
        write(root, &name, base, GONE_MARK);
        lock.unlock().expect("the host frees the producers' lock");
        eprintln!("host: list: {name} {RETIRED}: its directory is gone");
        retired += 1;
    }
    retired
}

pub fn lay(root: &Path, kind: &str) {
    if kind == "torn" {
        fs::write(root.join(FILE), "spool-9 18848").expect("the torn entry is laid");
    }
    if kind == "phantom" && appends() {
        let later = system_clock().as_millis() + 3_600_000;
        append(root, PHANTOM, later << 20);
    } else if kind == "phantom" {
        crate::replace::write_chain(root, &[SPOOL.to_owned(), PHANTOM.to_owned()]);
    }
}

/// After `remove` succeeds, the chain still names the spool at its original path.
pub fn remove(root: &Path, which: &str) -> Option<String> {
    let names = crate::replace::chain(root);
    let name = match which {
        "newest" => names.last()?,
        _ => names.get(1)?,
    };
    fs::rename(root.join(name), root.join(format!("gone-{name}"))).ok()?;
    Some(name.clone())
}

pub fn told_stale(name: &str, listed: &[String], view: &[String]) {
    eprintln!("host: list: {name} {STALE}; the list reads {listed:?} and the host's view {view:?}");
}

pub fn told_near(name: &str, listed: &[String]) {
    eprintln!("host: list: {name} {NEAR} and stays unused; the list reads {listed:?}");
}

pub fn told_anew(listed: &[String], view: &[String]) {
    eprintln!("host: list: the list reads {listed:?} and the host's view {view:?}; {ANEW}");
}

pub fn told(root: &Path) -> Option<String> {
    if !appends() {
        return None;
    }
    let listed = read(root);
    let mut lines: BTreeMap<&str, usize> = BTreeMap::new();
    for entry in fs::read_dir(root).into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if !name.starts_with("host-") || !name.ends_with(".err") {
            continue;
        }
        let text = fs::read_to_string(entry.path()).unwrap_or_default();
        for line in text.lines().filter(|line| line.starts_with("host: list: ")) {
            for kind in [STALE, NEAR, ANEW, HELD_BACK] {
                *lines.entry(kind).or_default() += usize::from(line.contains(kind));
            }
        }
    }
    let count = |kind: &str| lines.get(kind).copied().unwrap_or(0);
    let retired: Vec<&str> = listed
        .retired
        .iter()
        .map(|(name, _)| name.as_str())
        .collect();
    Some(format!(
        "~ list: kept={} ahead={} near={:?} torn={}; stale={} unused={} anew={} retired={retired:?} \
         held={}",
        listed.kept.len(),
        listed.ahead,
        listed.near,
        listed.torn,
        count(STALE),
        count(NEAR),
        count(ANEW),
        count(HELD_BACK)
    ))
}

pub fn reads_by_its_rules(root: &Path) {
    let first = 10 * FLOOR;
    lay(root, "torn");
    append(root, "spool-2", first);
    append(root, "spool-3", first + FLOOR - 1);
    append(root, "spool-4", first + 3 * FLOOR);
    append(root, "spool-5", first + FLOOR);
    append(root, "spool-4", first + 9 * FLOOR);
    append(root, "spool-6", first + 3 * FLOOR);
    let listed = read(root);
    assert_eq!(names(root), [SPOOL, "spool-2", "spool-5", "spool-4"]);
    assert_eq!(listed.near, ["spool-3", "spool-6"]);
    assert_eq!((listed.torn, listed.ahead), (1, 1));
    write(root, "spool-5", first + FLOOR, GONE_MARK);
    append(root, "spool-5", first + 20 * FLOOR);
    append(root, "spool-7", first + FLOOR + 1);
    let listed = read(root);
    assert_eq!(names(root), [SPOOL, "spool-2", "spool-4"]);
    assert_eq!(listed.near, ["spool-3", "spool-6", "spool-7"]);
    assert_eq!(listed.retired, [("spool-5".to_owned(), first + FLOOR)]);
    append_gone(root, "spool-4", first + 3 * FLOOR, &[2, 1]);
    assert_eq!(read(root).counts.get("spool-4"), Some(&vec![2, 1]));
    append_gone(root, "spool-4", first + 3 * FLOOR, &[3, 1]);
    let cut = fs::read_to_string(root.join(FILE)).expect("the list reads");
    let cut = format!("{cut}\nspool-2 {first} {GONE_MARK} 7");
    fs::write(root.join(FILE), cut).expect("the cut entry is laid");
    let listed = read(root);
    assert_eq!(names(root), [SPOOL, "spool-2"]);
    assert_eq!(listed.counts.get("spool-4"), Some(&vec![3, 1]));
    assert_eq!((listed.torn, listed.retired.len()), (2, 2));
}

fn drawn(state: &mut u64, below: u64) -> u64 {
    *state = state
        .wrapping_mul(6_364_136_223_846_793_005)
        .wrapping_add(1_442_695_040_888_963_407);
    (*state >> 33) % below
}

pub fn place_reads_as_whole(root: &Path) {
    let mut state = 12;
    let mut place = Place::default();
    let mut file = OpenOptions::new();
    let mut file = file.create(true).append(true).open(root.join(FILE));
    let file = file.as_mut().expect("the list opens");
    for _ in 0..400 {
        let name = format!("spool-{}", 2 + drawn(&mut state, 60));
        let base = (1 + drawn(&mut state, 150)) * FLOOR + [0, 1, FLOOR - 1][drawn(&mut state, 3) as usize];
        let line = match drawn(&mut state, 20) {
            0..=11 => format!("\n{name} {base} {END}\n"),
            12..=14 => format!("\n{name} {base} {GONE_MARK} {},0 {END}\n", base % 7),
            15 | 16 => format!("\n{name} {base} {GONE_MARK}\n"),
            17 => format!("\n{name} {base} {GONE_MARK} 3,x {END}\n"),
            18 => format!("{name} {base}\n"),
            _ => format!("\n{name} {base} {GONE_MARK} 4"),
        };
        file.write_all(line.as_bytes()).expect("the list takes a line");
        place.advance(root);
        let (kept, whole) = (place.listed(), read_whole(root));
        let ends = line.ends_with('\n');
        assert!(!ends || kept == whole, "{kept:?} against {whole:?}");
    }
    assert_eq!(place.anew, 0);
    let kept = place.listed();
    println!(
        "400 lines drawn: kept={} near={} torn={} retired={}",
        kept.kept.len(),
        kept.near.len(),
        kept.torn,
        kept.retired.len()
    );
    let shorter = "\nspool-2 4194304 end\n";
    fs::write(root.join(FILE), shorter).expect("a shorter list is laid");
    place.advance(root);
    assert_eq!((place.listed(), place.anew), (read_whole(root), 1));
    let other = "\nspool-3 4194304 end\n";
    fs::write(root.join(FILE), other).expect("a list of the same length is laid");
    place.advance(root);
    assert_eq!((place.listed(), place.anew), (read_whole(root), 2));
}

pub fn reads_many(root: &Path) {
    for count in [100_u64, 1_000, 10_000] {
        let entries = (1..=count).map(|nth| format!("\nspool-{nth} {} {END}\n", nth * FLOOR));
        fs::write(root.join(FILE), entries.collect::<String>()).expect("the list is laid");
        let began = std::time::Instant::now();
        let read = names(root);
        println!("a list of {count} entries reads in {:?}", began.elapsed());
        assert_eq!(read.len() as u64, count + 1);
        let mut place = Place::default();
        let began = std::time::Instant::now();
        place.advance(root);
        let first = began.elapsed();
        append(root, "spool-0", (count + 2) * FLOOR);
        let began = std::time::Instant::now();
        place.advance(root);
        let next = began.elapsed();
        let began = std::time::Instant::now();
        let kept = place.listed();
        println!(
            "a reader that keeps its place: {count} entries in {first:?}, one more entry in {next:?}, \
             its {} names copied out in {:?}",
            kept.kept.len(),
            began.elapsed()
        );
        assert_eq!(kept, read_whole(root));
    }
}
