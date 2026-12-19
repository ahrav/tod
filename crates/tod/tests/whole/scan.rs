//! With `TOD_WHOLE_SCAN` set, the host scans the unlisted `spool-*` directories under its root at host startup
//! and on each seeking pass, and judges each spool that opens and holds an append. A spool judged the host's
//! own goes back into `spool.at` at the place of its base, under the producers' lock and by a rename. The
//! carry then moves each delivery that lacks an event to the newest spool. Every other directory keeps its
//! state, and the host's log names it with the reason.
//!
//! The `journal` rule takes a spool whose `<name> <base>` line stands in `spool.made`; a host appends that line
//! for each directory it makes before it writes `spool.at`. The `stores` rule takes a spool where a stored
//! cursor stands in its range or one of its unacknowledged deliveries has an event. The `any` rule takes every
//! spool with an append. The scan considers a spool with zero appends only if a stored cursor falls in
//! `base..=base + RANGE`.

use std::collections::BTreeMap;
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::Path;
use std::time::{Duration, Instant};

use tod_core::ports::intake::Intake;
use tod_core::ports::record_store::RecordStore;
use tod_core::records::{DeliveryId, Position, SourceId};
use tod_intake_spool::IntakeSpool;
use tod_store_sqlite::system_clock;

use crate::replace::{LOCK_WAIT, chain, cursor_at, gate_file, lock_file, write_chain};
use crate::sites::Sites;
use crate::{source, sources};

pub const SCAN: &str = "TOD_WHOLE_SCAN";
pub const LATER: &str = "TOD_WHOLE_SCAN_LATER";
pub const EARLIER: &str = "TOD_WHOLE_SCAN_EARLIER";
pub const STRANGER: &str = "TOD_WHOLE_STRANGER";
pub const STRANGER_DIR: &str = "spool-x";
const JOURNAL: &str = "spool.made";
const FLOOR: u64 = 1 << 21;
const RANGE: u64 = 1 << 20;

pub const SITES: [&str; 5] = [
    "scan.judge:after",
    "scan.point:locked",
    "scan.point:renamed",
    "scan.point:after",
    "scan.place:after",
];

pub fn rule() -> Option<String> {
    if std::env::var_os(EARLIER).is_some() {
        return None;
    }
    std::env::var(SCAN).ok()
}

pub fn journals() -> bool {
    let bare = std::env::var(EARLIER).is_ok_and(|earlier| earlier == "bare");
    std::env::var_os(SCAN).is_some() && !bare
}

pub fn base_of(spool: &IntakeSpool) -> Option<u64> {
    let unfed = SourceId::new("whole-unfed").expect("a source name");
    spool.acked(&unfed).ok().map(Position::get)
}

pub fn journal(root: &Path, name: &str, spool: &IntakeSpool) {
    let Some(base) = base_of(spool) else {
        return;
    };
    let mut file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(root.join(JOURNAL))
        .expect("the journal opens");
    // Submitting each journal entry in one `write` reduces the risk of interleaving across hosts.
    let line = format!("{name} {base}\n");
    let written = file
        .write(line.as_bytes())
        .expect("the journal takes a line");
    assert_eq!(written, line.len(), "the journal takes its line whole");
    file.sync_all().expect("the journal syncs");
    let dir = File::open(root).expect("the root opens");
    dir.sync_all().expect("the root syncs");
}

enum Verdict {
    Own { by: &'static str, base: u64 },
    Left { why: String },
}

fn left(why: String) -> Verdict {
    Verdict::Left { why }
}

fn judge(
    root: &Path,
    name: &str,
    listed: &[(String, u64)],
    records: &dyn RecordStore,
    rule: &str,
) -> Verdict {
    let spool = match IntakeSpool::open(&root.join(name)) {
        Ok(spool) => spool,
        Err(error) => return left(format!("it refused to open: {error:?}")),
    };
    let Some(base) = base_of(&spool) else {
        return left("its base did not read".to_owned());
    };
    let (mut appended, mut unread) = (0, 0);
    for source in sources() {
        let (Ok(acked), Ok(last)) = (spool.acked(&source), spool.last(&source)) else {
            return left(format!("its row of {} did not read", source.as_str()));
        };
        appended += last.get().saturating_sub(base);
        unread += last.get().saturating_sub(acked.get());
    }
    let here = |source: &SourceId| {
        cursor_at(records, source)
            .is_some_and(|cursor| cursor.get() >= base && cursor.get() <= base + RANGE)
    };
    let here = sources().iter().any(here);
    if appended == 0 && !here {
        return left("it holds no append".to_owned());
    }
    let holds = format!("{appended} appended, {unread} unacknowledged, cursor in its range {here}");
    let near = listed
        .iter()
        .find(|(_, other)| base.abs_diff(*other) < FLOOR);
    if let Some((other, _)) = near {
        return left(format!(
            "{holds}; its base stands within the floor of {other}'s"
        ));
    }
    match rule {
        "any" => Verdict::Own { by: "any", base },
        "journal" => {
            let made = fs::read_to_string(root.join(JOURNAL)).unwrap_or_default();
            let line = format!("{name} {base}");
            if made.lines().any(|written| written == line) {
                Verdict::Own {
                    by: "journal",
                    base,
                }
            } else {
                left(format!("{holds}; no line of {JOURNAL} names it"))
            }
        }
        _ => {
            if here {
                return Verdict::Own { by: "cursor", base };
            }
            for source in sources() {
                let Ok(mut after) = spool.acked(&source) else {
                    continue;
                };
                while let Ok(batch) = spool.read(&source, after, 64) {
                    if batch.arrivals().is_empty() {
                        break;
                    }
                    let taken = batch.arrivals().iter().any(|arrival| {
                        let delivery = DeliveryId::new(source.clone(), arrival.key().clone());
                        matches!(records.event_by_delivery(&delivery), Ok(Some(_)))
                    });
                    if taken {
                        return Verdict::Own { by: "event", base };
                    }
                    after = batch.position();
                }
            }
            left(format!(
                "{holds}; no stored cursor stands in its range and none of its deliveries has an event"
            ))
        }
    }
}

fn bases(root: &Path, names: &[String]) -> Option<Vec<(String, u64)>> {
    let mut listed = Vec::new();
    for name in names {
        let spool = IntakeSpool::open(&root.join(name)).ok()?;
        listed.push((name.clone(), base_of(&spool)?));
    }
    Some(listed)
}

/// Returns the names that went back into `spool.at`. `kept` holds each judged directory that keeps its state,
/// with the reason. `mend` skips a directory while `kept` contains its name.
pub fn mend(
    root: &Path,
    records: &dyn RecordStore,
    sites: &Sites,
    rule: &str,
    kept: &mut BTreeMap<String, String>,
) -> Vec<String> {
    let names = chain(root);
    let mut unlisted = Vec::new();
    for entry in fs::read_dir(root).into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let spool_dir = name.starts_with("spool-") && entry.path().is_dir();
        if spool_dir && !names.contains(&name) && !kept.contains_key(&name) {
            unlisted.push(name);
        }
    }
    if unlisted.is_empty() {
        return Vec::new();
    }
    unlisted.sort();
    let Some(listed) = bases(root, &names) else {
        return Vec::new();
    };
    let mut own = Vec::new();
    for name in unlisted {
        match judge(root, &name, &listed, records, rule) {
            Verdict::Own { by, base } => own.push((name, base, by)),
            Verdict::Left { why } => {
                eprintln!("host: scan: {name} keeps its state: {why}");
                kept.insert(name, why);
            }
        }
    }
    if own.is_empty() {
        return Vec::new();
    }
    sites.pass("scan.judge:after");
    let gate = gate_file(root);
    if let Some(gate) = &gate {
        gate.lock().expect("the host shuts the gate");
    }
    let lock = lock_file(root);
    let waited = Instant::now();
    while lock.try_lock().is_err() {
        if waited.elapsed() > LOCK_WAIT {
            eprintln!("host: scan: the producers' lock stays held");
            return Vec::new();
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    sites.pass("scan.point:locked");
    let now = chain(root);
    let mut back = Vec::new();
    let mut all = bases(root, &now).unwrap_or_default();
    for (name, base, by) in own {
        let apart = all.iter().all(|(_, other)| base.abs_diff(*other) >= FLOOR);
        if !all.is_empty() && apart && !now.contains(&name) {
            all.push((name.clone(), base));
            back.push((name, base, by));
        }
    }
    if back.is_empty() {
        lock.unlock().expect("the host frees the producers' lock");
        return Vec::new();
    }
    all.sort_by_key(|(_, base)| *base);
    let sorted: Vec<String> = all.into_iter().map(|(name, _)| name).collect();
    write_chain(root, &sorted);
    sites.pass("scan.point:renamed");
    lock.unlock().expect("the host frees the producers' lock");
    drop(gate);
    sites.pass("scan.point:after");
    for (name, base, by) in &back {
        eprintln!(
            "host: scan: {name} with base {base} goes back into the list, read as the host's own by {by}"
        );
    }
    eprintln!("host: scan: the list reads {sorted:?}");
    back.into_iter().map(|(name, ..)| name).collect()
}

pub fn told(root: &Path) -> Option<String> {
    let mut back: BTreeMap<String, usize> = BTreeMap::new();
    let mut kept: BTreeMap<String, usize> = BTreeMap::new();
    for entry in fs::read_dir(root).into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if !name.starts_with("host-") || !name.ends_with(".err") {
            continue;
        }
        let text = fs::read_to_string(entry.path()).unwrap_or_default();
        for line in text.lines() {
            let Some(rest) = line.strip_prefix("host: scan: ") else {
                continue;
            };
            if let Some((spool, by)) = rest.split_once(" with base ") {
                let by = by.rsplit(' ').next().unwrap_or_default();
                *back.entry(format!("{spool} by {by}")).or_default() += 1;
            } else if let Some((spool, why)) = rest.split_once(" keeps its state: ") {
                let why = why.rsplit("; ").next().unwrap_or_default();
                let why = why.split(": ").next().unwrap_or_default();
                *kept.entry(format!("{spool}: {why}")).or_default() += 1;
            }
        }
    }
    let quiet = back.is_empty() && kept.is_empty();
    (!quiet).then(|| format!("~ scan: back {back:?}; kept {kept:?}"))
}

pub fn lay(root: &Path, kind: &str) {
    let dir = root.join(STRANGER_DIR);
    if kind == "bare" {
        fs::create_dir(&dir).expect("the bare directory is made");
        return;
    }
    std::thread::sleep(Duration::from_millis(5));
    let spool = IntakeSpool::create(&dir, system_clock()).expect("the laid spool is made");
    let count = if kind == "empty" { 0 } else { 2 };
    for nth in 1..=count {
        let goal = if kind == "twin" { nth } else { 1_000 + nth };
        spool
            .append(&source(), &crate::fixture::goal_arrival(goal))
            .expect("the laid delivery is spooled");
    }
    if kind == "drained" {
        let last = spool
            .last(&source())
            .expect("the laid spool's last position");
        spool
            .ack(&source(), last)
            .expect("the laid deliveries are acknowledged");
    }
    std::thread::sleep(Duration::from_millis(5));
}
