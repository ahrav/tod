use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File, Metadata};
use std::io::{self, ErrorKind, Read};
use std::ops::Range;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

use tod::serve::layout::SINK;
use tod::serve::{across, setup};
use tod::stores::{self, BLOBS, Lock, RECORDS, Unlocked};
use tod::triage::route::Source;
use tod_core::ports::record_store::{Record, RecordKind};
use tod_core::records::{self, ContentHash, FencingToken, ScopeId, TaskId, TaskState};
use tod_core::trace::TraceLabel;
use tod_store_sqlite::{BODY_COLUMN, FILE_NAME, KIND_COLUMN, READ_FLAGS, Value, read_trees};

use crate::projects;

const WINDOW_MS: u64 = 86_400_000;
const LATE_MS: u64 = 60_000;
const RECORDS_LIMIT: u64 = 58_277_888;
const COMPARTMENT_LIMIT: u64 = 82_993_664;
const _: () = assert!(
    tod::mix::EVENTS == 100_000 && tod_store_sqlite::LAYOUT == 4,
    "both limits are lengths of the fixed mix at record layout 4: read them again"
);
const HELD: &str = "tod check: the root is not stopped: another process holds its lease";
const UNOPENED: &str = "tod check: the stores did not open";

struct Stopped {
    rows: Vec<Record>,
    project_counts: Vec<u64>,
    over_limit: u64,
}

pub fn line(measure: &str, root: &Path) -> Result<String, String> {
    let lock = lock(root)?;
    let refused = |reason: String| format!("the root did not read: {reason}");
    let stopped = Stopped::read(&lock).map_err(refused)?;
    let counts = stopped.project_counts.iter();
    let mut absent = "";
    let value = match measure {
        "projects_onboarded" => stopped.onboarded(),
        "projects_spanned" => counts.copied().max().unwrap_or(0),
        "cross_project_changes" => counts.filter(|count| **count > 1).count() as u64,
        "relationship_rediscoveries" => {
            let mut rows = stopped.rows.iter();
            if rows.any(|row| matches!(row, Record::Claim(_))) {
                return Err(refused("a stored claim".to_owned()));
            }
            absent = r#", "absent": "claim""#;
            0
        }
        "contention_delay_s" => stopped.contention_delay_ms() / 1_000,
        "hot_bytes_over_limit" => stopped.over_limit,
        "runs_over_host" => stopped.shared_late_ms() / 1_000,
        other => panic!("no measure of this target: {other}"),
    };
    Ok(format!(
        r#"tod-measure {{"measure": "{measure}", "value": {value}{absent}}}"#
    ))
}

fn lock(root: &Path) -> Result<Lock, String> {
    let marked = |root: &Path| setup::restoring(root).is_some();
    let failed = |kind| format!("{UNOPENED}: {}", stores::Error::Root(kind));
    if READ_FLAGS == 0 {
        return Err(failed(ErrorKind::Unsupported));
    }
    if marked(root) || root.canonicalize().is_ok_and(|target| marked(&target)) {
        return Err(UNOPENED.to_owned());
    }
    let lock = stores::lock(root).map_err(|unlocked| match unlocked {
        Unlocked::Held => HELD.to_owned(),
        Unlocked::Failed(kind) => failed(kind),
    })?;
    if marked(root) || !lock.stands(root) {
        return Err(UNOPENED.to_owned());
    }
    let named = fs::read_link(lock.path()).map_err(|error| failed(error.kind()))?;
    if marked(&named) {
        return Err(UNOPENED.to_owned());
    }
    Ok(lock)
}

fn unread(error: io::Error) -> String {
    across::reason(error.into())
}

fn present<T>(found: io::Result<T>) -> Result<Option<T>, String> {
    match found {
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        found => found.map(Some).map_err(unread),
    }
}

fn open(path: &Path, kind: fn(&Metadata) -> bool) -> io::Result<File> {
    let mut options = File::options();
    let file = options.read(true).custom_flags(READ_FLAGS).open(path)?;
    if kind(&file.metadata()?) {
        return Ok(file);
    }
    Err(ErrorKind::InvalidInput.into())
}

fn decoded(values: &[Value<'_>]) -> Option<Record> {
    let (kind, body) = (values.get(KIND_COLUMN)?, values.get(BODY_COLUMN)?);
    let (Value::Integer(code), Value::Blob(body)) = (kind, body) else {
        return None;
    };
    let mut kinds = RecordKind::ALL.into_iter();
    let kind = kinds.find(|kind| i64::from(kind.code()) == *code)?;
    records::decode(kind, body).ok()
}

fn walk(main: &Path) -> Result<Vec<Record>, String> {
    let file = present(open(main, Metadata::is_file))?.ok_or("no record store")?;
    let log = present(open(&stores::beside(main, "-wal"), Metadata::is_file))?;
    let (mut rows, mut undecoded) = (Vec::new(), false);
    let trees = read_trees(&file, log.as_ref(), &mut |values| match decoded(values) {
        Some(row) => rows.push(row),
        None => undecoded = true,
    });
    if let Some(fault) = trees.map_err(across::reason)?.first {
        let (tree, page) = (fault.tree(), fault.page);
        return Err(format!("a fault of the walk: tree={tree} page={page}"));
    }
    if undecoded {
        return Err("an undecoded row".to_owned());
    }
    Ok(rows)
}

fn bytes(hex: &str) -> Option<Vec<u8>> {
    let digit = |digit: u8| b"0123456789abcdef".iter().position(|own| *own == digit);
    let byte = |pair: &[u8]| match pair {
        [high, low] => u8::try_from(16 * digit(*high)? + digit(*low)?).ok(),
        _ => None,
    };
    hex.as_bytes().chunks(2).map(byte).collect()
}

fn payload(line: &str, ordinal: usize) -> Option<Vec<u8>> {
    let (key, line) = line
        .strip_prefix(r#"{"key":""#)?
        .split_once(r#"","destination":""#)?;
    let (destination, line) = line.split_once(r#"","payload":""#)?;
    let (payload, line) = line.split_once(r#"","payload_hash":""#)?;
    let (hash, receipt) = line.split_once(r#"","receipt":""#)?;
    let payload = bytes(payload)?;
    let formed = bytes(key)?.len() == 32
        && bytes(destination).is_some()
        && bytes(hash)? == ContentHash::of(&payload).as_bytes()
        && receipt == format!("line-{ordinal}\"}}\n");
    formed.then_some(payload)
}

fn project_counts(sink: &Path) -> Result<Vec<u64>, String> {
    let mut held = Vec::new();
    let read = open(sink, Metadata::is_file).and_then(|mut file| file.read_to_end(&mut held));
    read.map_err(|error| format!("the sink: {}", unread(error)))?;
    let lines = held.split_inclusive(|byte| *byte == b'\n');
    let whole = lines.filter(|line| line.ends_with(b"\n")).zip(1..);
    let counts = whole.map(|(line, ordinal)| {
        let line = str::from_utf8(line).ok();
        let payload = line.and_then(|line| payload(line, ordinal));
        let judgment = payload.map(|bytes| serde_json::from_slice(&bytes).unwrap_or_default());
        let count = judgment.map(|judgment| projects(&judgment) as u64);
        count.ok_or_else(|| format!("line {ordinal} of the sink stands outside its form"))
    });
    counts.collect()
}

fn length(main: &Path) -> Result<u64, String> {
    let read = |path: &Path| match fs::symlink_metadata(path) {
        Ok(found) if !found.is_file() => Err(ErrorKind::InvalidInput.into()),
        found => found.map(|found| found.len()),
    };
    let log = present(read(&stores::beside(main, "-wal")))?;
    Ok(read(main).map_err(unread)? + log.unwrap_or(0))
}

fn over_limit(records: &Path, blobs: &Path) -> Result<u64, String> {
    let mut over = u64::from(length(records)? > RECORDS_LIMIT);
    for entry in fs::read_dir(blobs).map_err(unread)? {
        let entry = entry.map_err(unread)?;
        if tod_blob_fs::is_compartment_file(&entry.file_name()) {
            over += u64::from(length(&entry.path())? > COMPARTMENT_LIMIT);
        }
    }
    Ok(over)
}

fn least(times: &mut BTreeMap<TaskId, u64>, task: TaskId, at: u64) {
    let time = times.entry(task).or_insert(at);
    *time = at.min(*time);
}

impl Stopped {
    fn read(lock: &Lock) -> Result<Self, String> {
        let data = lock.path();
        let dir = |name| open(&data.join(name), Metadata::is_dir);
        let records = present(dir(RECORDS))?.ok_or("no record store")?;
        let main = stores::path_of(&records).join(FILE_NAME);
        let rows = walk(&main)?;
        let blobs = dir(BLOBS).map_err(unread)?;
        Ok(Self {
            rows,
            project_counts: project_counts(&data.join(SINK))?,
            over_limit: over_limit(&main, &stores::path_of(&blobs))?,
        })
    }

    fn onboarded(&self) -> u64 {
        let (mut parents, mut cursors) = (BTreeMap::new(), BTreeMap::new());
        for row in &self.rows {
            match row {
                Record::Scope(scope) => _ = parents.insert(scope.id, scope.parent),
                Record::SourceCursor(cursor) => _ = cursors.insert(&cursor.source, cursor.scope),
                _ => {}
            }
        }
        let Some(triage) = cursors.get(&Source::Triage.id()).copied() else {
            return 0;
        };
        let below = |scope: &&ScopeId| parents.get(scope) == Some(&Some(triage));
        cursors.values().filter(below).count() as u64
    }

    fn window_and_waits(&self) -> (Range<u64>, Vec<Range<u64>>) {
        let (mut arrivals, mut runs) = (BTreeMap::new(), BTreeMap::new());
        let (mut unclaimed, mut end) = (BTreeSet::new(), 0);
        let checkpoint = TraceLabel::Checkpoint.kind();
        let unrun = (TaskState::Pending, FencingToken::INITIAL);
        for row in &self.rows {
            match row {
                Record::Event(event) => {
                    let at = event.created_at.as_millis();
                    end = end.max(at);
                    if let Some(task) = event.task {
                        least(&mut arrivals, task, at);
                    }
                }
                Record::TraceEntry(entry) if entry.kind == checkpoint => {
                    least(&mut runs, entry.task, entry.created_at.as_millis());
                }
                Record::Task(task) if (task.state, task.fencing_token) == unrun => {
                    unclaimed.insert(task.id);
                }
                _ => {}
            }
        }
        let wait = |(task, arrival)| {
            let run = runs.get(&task).copied();
            let until = run.or_else(|| unclaimed.contains(&task).then_some(end));
            until.map(|until| arrival..until)
        };
        let waits = arrivals.into_iter().filter_map(wait).collect();
        (end.saturating_sub(WINDOW_MS)..end, waits)
    }

    fn contention_delay_ms(&self) -> u64 {
        let (window, mut waits) = self.window_and_waits();
        waits.retain(|wait| wait.start >= window.start);
        let delays = waits.iter().map(|wait| wait.end.saturating_sub(wait.start));
        let mut delays: Vec<_> = delays.collect();
        delays.sort_unstable();
        let rank = (95 * delays.len()).div_ceil(100);
        rank.checked_sub(1).map_or(0, |at| delays[at])
    }

    fn shared_late_ms(&self) -> u64 {
        let (window, waits) = self.window_and_waits();
        let mut edges = Vec::new();
        for wait in waits {
            let late = wait.start.saturating_add(LATE_MS);
            let span = window.start.max(late)..window.end.min(wait.end);
            if !span.is_empty() {
                edges.extend([(span.start, 1), (span.end, -1)]);
            }
        }
        edges.sort_unstable();
        let (mut tasks_late, mut since, mut shared) = (0, 0, 0);
        for (at, step) in edges {
            if tasks_late > 1 {
                shared += at - since;
            }
            (tasks_late, since) = (tasks_late + step, at);
        }
        shared
    }
}
