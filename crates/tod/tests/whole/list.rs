//! With `TOD_WHOLE_LIST=append`, hosts publish spools by appending entries to `spool.at`. Each entry is one
//! line, `<name> <base> end`. `append` writes it with a leading newline in one `write` call on a file opened
//! for append, then syncs the file and the root.
//!
//! `read` takes the complete entries in the file's order. It keeps an entry if its name differs from every
//! previously kept name and its base differs from every previously kept base by at least 2^21. When two
//! entries conflict by name or base, the first kept entry takes precedence. `names` returns the root's first
//! spool followed by the kept entries sorted by base.

use std::collections::BTreeMap;
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::Path;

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

#[derive(Default)]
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
}

pub fn read(root: &Path) -> Listed {
    let text = fs::read_to_string(root.join(FILE)).unwrap_or_default();
    let mut listed = Listed::default();
    let mut highest = 0;
    for line in text.lines().filter(|line| !line.is_empty()) {
        let fields: Vec<&str> = line.split(' ').collect();
        let entry = match fields[..] {
            [name, base, mark @ (END | GONE_MARK)] => {
                let base = base.parse::<u64>().ok();
                base.map(|base| (name, base, mark == GONE_MARK))
            }
            _ => None,
        };
        let Some((name, base, gone)) = entry else {
            listed.torn += 1;
            continue;
        };
        let retired = listed.retired.iter().any(|(retired, _)| retired == name);
        if gone {
            listed.kept.retain(|(kept, _)| kept != name);
            if !retired {
                listed.retired.push((name.to_owned(), base));
            }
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
    let kept = read(root).kept.into_iter().map(|(name, _)| name);
    std::iter::once(SPOOL.to_owned()).chain(kept).collect()
}

pub fn append(root: &Path, name: &str, base: u64) {
    write(root, name, base, END);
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
}

pub fn reads_many(root: &Path) {
    for count in [100_u64, 1_000, 10_000] {
        let entries = (1..=count).map(|nth| format!("\nspool-{nth} {} {END}\n", nth * FLOOR));
        fs::write(root.join(FILE), entries.collect::<String>()).expect("the list is laid");
        let began = std::time::Instant::now();
        let read = names(root);
        println!("a list of {count} entries reads in {:?}", began.elapsed());
        assert_eq!(read.len() as u64, count + 1);
    }
}
