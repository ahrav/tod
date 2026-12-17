use std::fs::{self, File};
use std::path::Path;
use std::time::{Duration, Instant};

use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
use tod_core::ports::intake::Intake;
use tod_core::ports::record_store::RecordStore;
use tod_core::records::Position;
use tod_intake_spool::{FILE_NAME, IntakeSpool};
use tod_store_sqlite::system_clock;

use crate::fixture::goal_arrival;
use crate::replace::{FEED_LOGS, cursor_at, lock_file, named};
use crate::sites::Sites;
use crate::{SPOOL, source, sources};

pub const FIRST: &str = "TOD_WHOLE_RETIRE_FIRST";

pub fn first() -> bool {
    std::env::var_os(FIRST).is_some()
}

pub const RETIRE: &str = "TOD_WHOLE_RETIRE";
const RANGE: u64 = 1 << 20;
const LOCK_TRY: Duration = Duration::from_millis(100);
const RETIRED: &str = "is retired with";
const STOOD: &str = "still stood";
const HELD_BACK: &str = "is held back";
const RECOUNTED: &str = "and now counts";

pub const SITES: [&str; 7] = [
    "retire.begin:before",
    "retire.begin:after",
    "retire.entry:after",
    "retire.seal:after",
    "retire.file:after",
    "retire.remove:after",
    "retire.end:after",
];

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Form {
    Lock,
    Seal,
}

pub enum Attempt {
    Idle,
    Held,
    Retired(String),
}

pub fn form() -> Option<Form> {
    if !crate::list::follows() {
        return None;
    }
    match std::env::var(RETIRE).as_deref() {
        Ok("lock") => Some(Form::Lock),
        Ok("seal") => Some(Form::Seal),
        _ => None,
    }
}

fn above(base: u64, records: &dyn RecordStore) -> bool {
    let over = |source: &tod_core::records::SourceId| {
        cursor_at(records, source).is_some_and(|cursor| cursor.get() > base + RANGE)
    };
    named().iter().all(over)
}

fn drained(spool: &IntakeSpool) -> bool {
    named().iter().all(|source| {
        let (acked, last) = (spool.acked(source), spool.last(source));
        matches!((acked, last), (Ok(acked), Ok(last)) if acked == last)
    })
}

fn stands(root: &Path, name: &str) -> bool {
    let listed = crate::list::read(root);
    let kept = listed.kept.iter().any(|(kept, _)| kept == name);
    let later = listed.kept.last().is_some_and(|(last, _)| last != name);
    let gone = listed.retired.iter().any(|(gone, _)| gone == name);
    later && (kept || (name == SPOOL && first() && !gone))
}

fn remove(root: &Path, name: &str, sites: &Sites) -> bool {
    let dir = root.join(name);
    if fs::remove_file(dir.join(FILE_NAME)).is_ok() {
        sites.pass("retire.file:after");
    }
    for _ in 0..8 {
        let Ok(entries) = fs::read_dir(&dir) else {
            break;
        };
        for entry in entries.flatten() {
            if fs::remove_file(entry.path()).is_ok() {
                sites.pass("retire.file:after");
            }
        }
        if fs::remove_dir(&dir).is_ok() {
            break;
        }
    }
    let gone = !dir.exists();
    if gone {
        let synced = File::open(root).and_then(|dir| dir.sync_all());
        synced.expect("the root syncs");
    }
    gone
}

fn locked(root: &Path) -> Option<File> {
    let lock = lock_file(root);
    let waited = Instant::now();
    while lock.try_lock().is_err() {
        if waited.elapsed() > LOCK_TRY {
            return None;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    Some(lock)
}

fn retire_locked(
    root: &Path,
    name: &str,
    spool: &IntakeSpool,
    base: u64,
    records: &dyn RecordStore,
    sites: &Sites,
) -> bool {
    sites.pass("retire.begin:before");
    let Some(lock) = locked(root) else {
        eprintln!("host: retire: {name} {HELD_BACK}: the producers' lock stays held");
        return false;
    };
    let held = Instant::now();
    sites.pass("retire.begin:after");
    let lasts = sources().into_iter().map(|source| spool.last(&source));
    let counts: Option<Vec<u64>> = lasts.map(|last| Some(last.ok()?.get() - base)).collect();
    let retired = match counts {
        Some(counts) if stands(root, name) && drained(spool) && above(base, records) => {
            crate::list::append_gone(root, name, base, &counts);
            sites.pass("retire.entry:after");
            let gone = remove(root, name, sites);
            sites.pass("retire.remove:after");
            eprintln!(
                "host: retire: {name} {RETIRED} {counts:?}, gone={gone}, the producers' lock held {} us",
                held.elapsed().as_micros()
            );
            true
        }
        _ => {
            eprintln!("host: retire: {name} {HELD_BACK} under the producers' lock");
            false
        }
    };
    lock.unlock().expect("the host frees the producers' lock");
    sites.pass("retire.end:after");
    retired
}

fn raw(root: &Path, name: &str) -> Option<Connection> {
    let connection = Connection::open(root.join(name).join(FILE_NAME)).ok()?;
    connection.busy_timeout(Duration::from_millis(20)).ok()?;
    Some(connection)
}

fn rows_of(write: &Transaction, base: u64) -> Option<Vec<(u64, u64)>> {
    let row = |source: tod_core::records::SourceId| {
        let read = write.query_row(
            "SELECT last, acked FROM source WHERE name = ?1",
            params![source.as_str().as_bytes()],
            |row| Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?)),
        );
        let stored = read.optional().ok()?;
        Some(stored.map_or((base, base), |(last, acked)| (last as u64, acked as u64)))
    };
    sources().into_iter().map(row).collect()
}

fn whole(rows: &[(u64, u64)]) -> bool {
    let named = named().len();
    rows.iter().take(named).all(|(last, acked)| last == acked)
}

fn seal(write: Transaction, base: u64) -> bool {
    let ceiling = (base + RANGE) as i64;
    for source in sources() {
        let sealed = write.execute(
            "INSERT INTO source (name, last, acked) VALUES (?1, ?2, ?2)
             ON CONFLICT (name) DO UPDATE SET last = ?2, acked = ?2",
            params![source.as_str().as_bytes(), ceiling],
        );
        if sealed.is_err() {
            return false;
        }
    }
    write.commit().is_ok()
}

fn retire_sealed(
    root: &Path,
    name: &str,
    base: u64,
    records: &dyn RecordStore,
    sites: &Sites,
) -> bool {
    sites.pass("retire.begin:before");
    let Some(mut connection) = raw(root, name) else {
        eprintln!("host: retire: {name} {HELD_BACK}: its file did not open");
        return false;
    };
    let Some((counts, sealed, hold)) = entry_sealed(&mut connection, root, name, base, records, sites)
    else {
        return false;
    };
    drop(connection);
    let gone = sealed && remove(root, name, sites);
    sites.pass("retire.remove:after");
    eprintln!(
        "host: retire: {name} {RETIRED} {counts:?}, sealed={sealed}, gone={gone}, its write lock held \
         {hold} us"
    );
    sites.pass("retire.end:after");
    true
}

fn entry_sealed(
    connection: &mut Connection,
    root: &Path,
    name: &str,
    base: u64,
    records: &dyn RecordStore,
    sites: &Sites,
) -> Option<(Vec<u64>, bool, u128)> {
    let began = connection.transaction_with_behavior(TransactionBehavior::Immediate);
    let Ok(write) = began else {
        eprintln!("host: retire: {name} {HELD_BACK}: its write lock stays held");
        return None;
    };
    let held = Instant::now();
    sites.pass("retire.begin:after");
    let rows = rows_of(&write, base).filter(|rows| whole(rows));
    let Some(rows) = rows.filter(|_| stands(root, name) && above(base, records)) else {
        eprintln!("host: retire: {name} {HELD_BACK} under its write lock");
        return None;
    };
    let counts: Vec<u64> = rows.iter().map(|(last, _)| last - base).collect();
    crate::list::append_gone(root, name, base, &counts);
    sites.pass("retire.entry:after");
    let sealed = seal(write, base);
    sites.pass("retire.seal:after");
    Some((counts, sealed, held.elapsed().as_micros()))
}

pub fn attempt(
    root: &Path,
    records: &dyn RecordStore,
    sites: &Sites,
    names: &[String],
    handles: &[IntakeSpool],
    kernel: usize,
) -> Attempt {
    let Some(form) = form() else {
        return Attempt::Idle;
    };
    let from = usize::from(!first());
    for at in from..kernel.min(names.len().saturating_sub(1)) {
        let (name, spool) = (&names[at], &handles[at]);
        let Some(base) = crate::scan::base_of(spool) else {
            continue;
        };
        if !drained(spool) || !above(base, records) {
            continue;
        }
        let retired = match form {
            Form::Lock => retire_locked(root, name, spool, base, records, sites),
            Form::Seal => retire_sealed(root, name, base, records, sites),
        };
        return match retired {
            true => Attempt::Retired(name.clone()),
            false => Attempt::Held,
        };
    }
    Attempt::Idle
}

fn finish_sealed(
    root: &Path,
    name: &str,
    base: u64,
    records: &dyn RecordStore,
    sites: &Sites,
) -> bool {
    let dir = root.join(name);
    if dir.join(FILE_NAME).exists() {
        let Ok(spool) = IntakeSpool::open(&dir) else {
            return false;
        };
        let mut rounds = 0;
        while rounds < 100 && crate::replace::carry(root, name, &spool, records, true, sites) {
            rounds += 1;
        }
        drop(spool);
        let Some(mut connection) = raw(root, name) else {
            return false;
        };
        let began = connection.transaction_with_behavior(TransactionBehavior::Immediate);
        let Ok(write) = began else {
            return false;
        };
        let Some(rows) = rows_of(&write, base).filter(|rows| whole(rows)) else {
            return false;
        };
        let ceiling = base + RANGE;
        let sealed = rows.iter().take(named().len()).all(|(last, _)| *last == ceiling);
        let counts: Vec<u64> = rows.iter().map(|(last, _)| last - base).collect();
        let listed = crate::list::read(root).counts.remove(name);
        if !sealed && listed.as_ref() != Some(&counts) {
            crate::list::append_gone(root, name, base, &counts);
            sites.pass("retire.entry:after");
            eprintln!("host: retire: the retired {name} counted {listed:?} {RECOUNTED} {counts:?}");
        }
        if !sealed && !seal(write, base) {
            return false;
        }
    }
    remove(root, name, sites)
}

fn holds_retired(root: &Path, name: &str, base: u64) -> bool {
    match IntakeSpool::open(&root.join(name)) {
        Ok(spool) => crate::scan::base_of(&spool) == Some(base),
        Err(_) => root.join(name).exists(),
    }
}

pub fn finish(root: &Path, records: &dyn RecordStore, sites: &Sites) -> usize {
    let Some(form) = form() else {
        return 0;
    };
    let mut removed = 0;
    for (name, base) in crate::list::read(root).retired {
        if !root.join(&name).exists() || !holds_retired(root, &name, base) {
            continue;
        }
        let gone = match form {
            Form::Lock => match locked(root) {
                Some(lock) => {
                    let gone = remove(root, &name, sites);
                    lock.unlock().expect("the host frees the producers' lock");
                    gone
                }
                None => false,
            },
            Form::Seal => finish_sealed(root, &name, base, records, sites),
        };
        eprintln!("host: retire: the retired {name} {STOOD}, gone={gone}");
        removed += usize::from(gone);
    }
    removed
}

pub fn told(root: &Path) -> Option<(String, Vec<String>)> {
    form()?;
    let listed = crate::list::read(root);
    let mut differing = Vec::new();
    let mut counted = Vec::new();
    let mut twins = Vec::new();
    for (name, base) in &listed.retired {
        let counts = listed.counts.get(name).cloned().unwrap_or_default();
        if holds_retired(root, name, *base) {
            differing.push(format!("the retired {name} stands"));
        } else if root.join(name).exists() {
            twins.push(name.clone());
        }
        let mut logged = Vec::new();
        for (nth, log) in FEED_LOGS.iter().take(sources().len()).enumerate() {
            let laid = (1..=crate::goals() - crate::fed())
                .filter(|goal| name == SPOOL && crate::source_of(*goal) == sources()[nth])
                .count();
            let text = fs::read_to_string(root.join(log)).unwrap_or_default();
            let mut at = std::collections::BTreeSet::new();
            for line in text.lines() {
                let mut fields = line.split(' ');
                if fields.next() == Some(name.as_str()) {
                    at.extend(fields.next().map(str::to_owned));
                }
            }
            logged.push((at.len() + laid) as u64);
        }
        if !crate::waits() && counts != logged {
            differing.push(format!(
                "the retired {name} counts {counts:?} and the logs {logged:?}"
            ));
        }
        counted.push(format!("{name}:{counts:?}"));
    }
    let mut lines = [0_usize; 4];
    let mut holds: Vec<u64> = Vec::new();
    for entry in fs::read_dir(root).into_iter().flatten().flatten() {
        let file = entry.file_name().to_string_lossy().into_owned();
        if !file.starts_with("host-") || !file.ends_with(".err") {
            continue;
        }
        let text = fs::read_to_string(entry.path()).unwrap_or_default();
        let told = text.lines().filter(|line| line.starts_with("host: retire: "));
        for line in told {
            for (nth, kind) in [RETIRED, STOOD, HELD_BACK, RECOUNTED].iter().enumerate() {
                lines[nth] += usize::from(line.contains(kind));
            }
            let hold = line.split(" held ").nth(1);
            let hold = hold.and_then(|rest| rest.split(' ').next()?.parse::<u64>().ok());
            holds.extend(hold);
        }
    }
    let note = format!(
        "~ retire: retired={counted:?} by hosts={} finished={} held={} recounted={} twins={twins:?} \
         longest hold us={:?}",
        lines[0],
        lines[1],
        lines[2],
        lines[3],
        holds.iter().max()
    );
    Some((note, differing))
}

fn answer<T: std::fmt::Debug>(answer: Result<T, tod_core::port_error::PortError>) -> String {
    match answer {
        Ok(value) => format!("Ok({value:?})"),
        Err(error) => format!("Err({:?}: {})", error.kind(), error.detail()),
    }
}

pub fn probe(root: &Path) {
    for change in ["none", "renamed", "removed", "emptied", "sealed"] {
        let dir = root.join(format!("spool-{change}"));
        let made = IntakeSpool::create(&dir, system_clock()).expect("the spool is made");
        for goal in 1..=2 {
            let appended = made.append(&source(), &goal_arrival(goal));
            appended.expect("the delivery is spooled");
        }
        let held = IntakeSpool::open(&dir).expect("a second handle opens");
        match change {
            "renamed" => {
                fs::rename(&dir, root.join("tomb")).expect("the directory moves away");
            }
            "removed" => fs::remove_dir_all(&dir).expect("the directory goes"),
            "emptied" => {
                for entry in fs::read_dir(&dir).expect("the directory reads").flatten() {
                    fs::remove_file(entry.path()).expect("a file goes");
                }
            }
            "sealed" => {
                let last = made.last(&source()).expect("the last position reads");
                made.ack(&source(), last).expect("the spool is acknowledged");
                let base = crate::scan::base_of(&made).expect("the base reads");
                let mut connection = raw(root, "spool-sealed").expect("the file opens");
                let began = connection.transaction_with_behavior(TransactionBehavior::Immediate);
                assert!(seal(began.expect("the write lock"), base), "the seal commits");
            }
            _ => {}
        }
        for (who, spool) in [("maker", &made), ("holder", &held)] {
            let appended = spool.append(&source(), &goal_arrival(3)).map(Position::get);
            let last = spool.last(&source()).map(Position::get);
            let acked = spool.acked(&source()).map(Position::get);
            let read = spool.read(&source(), Position::START, 64);
            let read = read.map(|batch| batch.arrivals().len());
            let ack = spool
                .last(&source())
                .and_then(|last| spool.ack(&source(), last));
            println!(
                "{change:>8} {who:>6}: append {} last {} acked {} read {} ack {}",
                answer(appended),
                answer(last),
                answer(acked),
                answer(read),
                answer(ack)
            );
        }
        let again = IntakeSpool::open(&dir).map(|_| ());
        println!("{change:>8}   open: {again:?}");
    }
}
