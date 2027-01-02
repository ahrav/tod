use std::collections::HashMap;
use std::fmt::{self, Debug, Display};
use std::fs::{self, File, Metadata, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::{FileExt, MetadataExt, OpenOptionsExt};
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, TryLockError};
use std::time::{Duration, Instant};

use tod_core::ports::record_store::{Record, RecordKind, RecordStore, Versioned};
use tod_core::records::{Key, TaskId, Timestamp};
use tod_listener_https::{Answer, Code, Cutoff, Query, WORKERS, WorkerClock};

use super::{Endpoints, refused, unavailable};

const CHUNK: usize = 64 * 1024;

const LINES: u64 = 256;
const MOST: u64 = 1_024;
/// `BYTES + MOST * ENTRY` and the rest of the body stay under `ANSWER_BYTES` of `tod-front`, 4 MiB.
const BYTES: usize = 3 * 1024 * 1024;

/// After a scan ends, the next scan starts at least `max(REST, SHARE * previous_scan_duration)` later.
const REST: Duration = Duration::from_secs(10);
const SHARE: u32 = 20;

/// `admitted` identifies the sink by its device, inode, and owner UID at setup.
pub struct Sink {
    path: PathBuf,
    admitted: (u64, u64, u32),
    pub clock: WorkerClock,
    counted: Mutex<Cutoff>,
    /// `due` holds the earliest start of the next scan, and stays locked while a scan runs.
    due: Mutex<Option<Instant>>,
    costs: Mutex<Option<Arc<Costs>>>,
    at_work: AtomicUsize,
}

struct Costs {
    sums: HashMap<TaskId, u64>,
    at: Timestamp,
}

impl Sink {
    #[must_use]
    pub fn new(
        layout: &crate::serve::layout::Layout,
        opened: &crate::serve::setup::Opened,
    ) -> Self {
        Self {
            path: layout.data().join(crate::serve::layout::SINK),
            admitted: opened.sink_identity,
            clock: Arc::new(Instant::now),
            counted: Mutex::default(),
            due: Mutex::default(),
            costs: Mutex::default(),
            at_work: AtomicUsize::default(),
        }
    }
}

fn private(found: &Metadata, uid: u32) -> bool {
    found.is_file() && found.nlink() == 1 && found.uid() == uid && found.mode() & 0o077 == 0
}

fn lock<T>(held: &Mutex<T>) -> MutexGuard<'_, T> {
    held.lock().unwrap_or_else(PoisonError::into_inner)
}

/// While `READS` calls of `page` hold a permit, a post can still reach a listener worker outside `page`.
const READS: usize = WORKERS - 1;
const _: () = assert!(READS > 0);

#[must_use = "a dropped permit lets one more read start"]
struct Permit<'a>(&'a AtomicUsize);

impl Drop for Permit<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Relaxed);
    }
}

#[must_use = "`None` refuses the read, and a dropped permit lets one more start"]
fn permit(at_work: &AtomicUsize) -> Option<Permit<'_>> {
    let one_more = |held| (held < READS).then_some(held + 1);
    let taken = at_work.try_update(Ordering::Relaxed, Ordering::Relaxed, one_more);
    taken.ok().map(|_| Permit(at_work))
}

#[must_use]
pub(super) fn answer(endpoints: &Endpoints, query: Query) -> Answer {
    page(&endpoints.sink, query, &*endpoints.ports.record_store).unwrap_or_else(unavailable)
}

fn page(sink: &Sink, query: Query, store: &dyn RecordStore) -> Option<Answer> {
    let _permit = permit(&sink.at_work)?;
    let file = opened(sink)?;
    let (limit, offset) = (query.limit.unwrap_or(LINES), query.offset.unwrap_or(0));
    if !(1..=MOST).contains(&limit) {
        return Some(refused());
    }
    let Cutoff { bytes: end, lines } = query.cutoff.or_else(|| counted(sink, &file))?;
    let length = file.metadata().ok()?.len();
    let formed = boundary(&file, end, length)? && boundary(&file, offset, end)?;
    if !formed {
        return Some(refused());
    }
    let bytes = read_lines(&file, offset, end, limit)?;
    let next = offset + u64::try_from(bytes.len()).ok()?;
    let next = (next < end).then(|| format!("{next}.{end}.{lines}"));
    let mut tail = Vec::new();
    // Reserving `TAIL` bytes here gives `close` its room before `facts` can scan the store.
    tail.try_reserve_exact(TAIL).ok()?;
    let (facts, costs_at) = facts(&bytes, sink, store)?;
    close(&mut tail, [lines, end], next.as_deref(), costs_at).ok()?;
    Some(Answer {
        code: Code::Ok,
        body: listed(&bytes, &facts, &tail)?,
    })
}

fn boundary(file: &File, at: u64, end: u64) -> Option<bool> {
    if at == 0 || at > end {
        return Some(at == 0);
    }
    let mut ahead = [0];
    file.read_exact_at(&mut ahead, at - 1).ok()?;
    Some(ahead == *b"\n")
}

fn read_chunk(file: &File, at: u64, end: u64, into: &mut Vec<u8>) -> Option<()> {
    let held = into.len();
    let count = usize::try_from(end - at).map_or(CHUNK, |left| left.min(CHUNK));
    into.try_reserve(count).ok()?;
    into.resize(held + count, 0);
    file.read_exact_at(&mut into[held..], at).ok()
}

fn counted(sink: &Sink, file: &File) -> Option<Cutoff> {
    let mut counted = lock(&sink.counted);
    let length = file.metadata().ok()?.len();
    if !boundary(file, counted.bytes, length)? {
        *counted = Cutoff::default();
    }
    let mut bytes = Vec::new();
    for at in (counted.bytes..length).step_by(CHUNK) {
        bytes.clear();
        read_chunk(file, at, length, &mut bytes)?;
        for (end, byte) in (at + 1..).zip(&bytes) {
            if *byte == b'\n' {
                (counted.bytes, counted.lines) = (end, counted.lines + 1);
            }
        }
    }
    Some(*counted)
}

/// `read_lines` scans `from..end` up to the `most`th newline or the end of the range. The scan also stops once it has
/// covered at least `BYTES` bytes with at least one newline among them, and the result then ends at the last newline
/// scanned.
fn read_lines(file: &File, from: u64, end: u64, most: u64) -> Option<Vec<u8>> {
    let (mut bytes, mut left, mut whole) = (Vec::new(), most, 0);
    for at in (from..end).step_by(CHUNK) {
        let held = bytes.len();
        read_chunk(file, at, end, &mut bytes)?;
        for place in held..bytes.len() {
            if bytes[place] == b'\n' {
                (whole, left) = (place + 1, left - 1);
            }
            if left == 0 || (whole > 0 && place + 1 >= BYTES) {
                bytes.truncate(whole);
                return Some(bytes);
            }
        }
    }
    Some(bytes)
}

/// `ENTRY` bounds the byte length of an entry that `render` writes for a `key` of 64 digits, plus a comma: `at_ms`
/// and `cost_billionths` contribute up to 20 decimal digits each.
const ENTRY: usize = r#"{"key":"","at_ms":,"cost_billionths":},"#.len() + 64 + 20 + 20;

const FRAME: [&[u8]; 2] = [br#"{"v":1,"reports":["#, br#"],"facts":"#];

/// `TAIL` bounds the byte length of the text that `close` writes for a `next` of three `u64` values joined by dots.
/// The three values in `next`, `lines`, `bytes` and `costs_at` contribute up to 20 decimal digits each.
const TAIL: usize = r#","cutoff":{"lines":,"bytes":},"next":"..","costs_at_ms":}"#.len() + 6 * 20;

fn complete(sink: &[u8]) -> impl Iterator<Item = &[u8]> {
    let lines = sink.split_inclusive(|byte| *byte == b'\n');
    lines.filter_map(|line| line.strip_suffix(b"\n"))
}

fn scan_if_due(sink: &Sink, store: &dyn RecordStore) -> Option<()> {
    let mut due = match sink.due.try_lock() {
        Ok(due) => due,
        Err(TryLockError::Poisoned(due)) => due.into_inner(),
        Err(TryLockError::WouldBlock) => return Some(()),
    };
    let start = (sink.clock)();
    if due.is_some_and(|due| start < due) {
        return Some(());
    }
    let costs = catch_unwind(AssertUnwindSafe(|| summed(store)));
    let end = (sink.clock)();
    *due = Some(end + REST.max((end - start) * SHARE));
    *lock(&sink.costs) = Some(costs.unwrap_or_else(|panic| resume_unwind(panic))?);
    Some(())
}

fn summed(store: &dyn RecordStore) -> Option<Arc<Costs>> {
    let mut costs = Arc::new(Costs {
        sums: HashMap::new(),
        at: store.now().ok()?,
    });
    let sums = &mut Arc::get_mut(&mut costs)?.sums;
    for row in store.scan(RecordKind::TraceEntry).ok()? {
        if let Record::TraceEntry(entry) = row.into_record() {
            if sums.len() == sums.capacity() && !sums.contains_key(&entry.task) {
                sums.try_reserve(1).ok()?;
            }
            let sum = sums.entry(entry.task).or_insert(0_u64);
            *sum = sum.saturating_add(entry.cost.billionths());
        }
    }
    Some(costs)
}

fn facts(lines: &[u8], sink: &Sink, store: &dyn RecordStore) -> Option<(Vec<u8>, Option<u64>)> {
    let count = complete(lines).count();
    let mut list = Vec::new();
    let most = count.checked_mul(ENTRY)?.checked_add(b"[]".len())?;
    list.try_reserve_exact(most).ok()?;
    list.push(b'[');
    let mut costs = None;
    if count > 0 {
        scan_if_due(sink, store)?;
        costs = lock(&sink.costs).clone();
    }
    for (at, line) in complete(lines).enumerate() {
        if at > 0 {
            list.push(b',');
        }
        let found = key(line);
        let mut figures = [None; 2];
        if let Some((_, id)) = &found {
            let row = store.get(id).ok()?.map(Versioned::into_record);
            if let Some(Record::Operation(row)) = row {
                let covering = costs.as_ref().filter(|costs| row.created_at < costs.at);
                let cost = covering.map(|costs| costs.sums.get(&row.task).copied().unwrap_or(0));
                figures = [Some(row.created_at.as_millis()), cost];
            }
        }
        render(&mut list, found.map(|(key, _)| key), figures).ok()?;
    }
    list.push(b']');
    Some((list, costs.map(|costs| costs.at.as_millis())))
}

fn render(list: &mut Vec<u8>, key: Option<&str>, figures: [Option<u64>; 2]) -> io::Result<()> {
    let (key, [at_ms, cost]) = (or_null(key), figures.map(or_null));
    write!(
        list,
        r#"{{"key":{key},"at_ms":{at_ms},"cost_billionths":{cost}}}"#
    )
}

fn close(
    tail: &mut Vec<u8>,
    [lines, bytes]: [u64; 2],
    next: Option<&str>,
    costs_at: Option<u64>,
) -> io::Result<()> {
    let (next, costs_at) = (or_null(next), or_null(costs_at));
    write!(
        tail,
        r#","cutoff":{{"lines":{lines},"bytes":{bytes}}},"next":{next},"costs_at_ms":{costs_at}}}"#
    )
}

/// For `Some(value)`, `value`'s `Debug` output matches JSON for a `u64` or a string containing only `0` to `9`, `.`, and
/// `a` to `f`.
fn or_null(held: Option<impl Debug>) -> impl Display {
    fmt::from_fn(move |to| match &held {
        Some(held) => held.fmt(to),
        None => to.write_str("null"),
    })
}

fn key(line: &[u8]) -> Option<(&str, Key)> {
    let (text, rest) = line.strip_prefix(br#"{"key":""#)?.split_at_checked(64)?;
    let digits = text
        .iter()
        .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'));
    if !digits || !rest.starts_with(b"\",") {
        return None;
    }
    let text = std::str::from_utf8(text).ok()?;
    let mut id = [0; 32];
    for (at, byte) in id.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&text[2 * at..2 * at + 2], 16).ok()?;
    }
    let key = Key::from_bytes(RecordKind::Operation, &id).ok()?;
    Some((text, key))
}

/// `opened` returns the file only when the path at lookup and the descriptor after open identify the admitted file.
fn opened(sink: &Sink) -> Option<File> {
    let (dev, ino, uid) = sink.admitted;
    let admitted =
        |found: &Metadata| private(found, uid) && (found.dev(), found.ino()) == (dev, ino);
    let named = fs::symlink_metadata(&sink.path).ok()?;
    if !admitted(&named) {
        return None;
    }
    let mut options = OpenOptions::new();
    let file = options
        .read(true)
        .custom_flags(crate::serve::setup::SINK_FLAGS?)
        .open(&sink.path)
        .ok()?;
    if !admitted(&file.metadata().ok()?) {
        return None;
    }
    Some(file)
}

/// `listed` includes only newline-terminated lines, and returns `None` where its body cannot be reserved.
#[must_use]
pub(crate) fn listed(sink: &[u8], facts: &[u8], tail: &[u8]) -> Option<Vec<u8>> {
    let end = sink.iter().rposition(|byte| *byte == b'\n').unwrap_or(0);
    let [opens, between] = FRAME;
    let frame = opens.len() + between.len() + tail.len();
    let length = end.checked_add(facts.len())?.checked_add(frame)?;
    let mut body = Vec::new();
    body.try_reserve_exact(length).ok()?;
    body.extend_from_slice(opens);
    for (at, line) in complete(sink).enumerate() {
        if at > 0 {
            body.push(b',');
        }
        body.extend_from_slice(line);
    }
    body.extend_from_slice(between);
    body.extend_from_slice(facts);
    body.extend_from_slice(tail);
    Some(body)
}

#[cfg(test)]
mod tests {
    use super::{BYTES, ENTRY, FRAME, MOST, TAIL, close, listed, render};

    #[test]
    fn the_list_holds_the_complete_lines_alone() {
        let listed = |sink: &[u8]| listed(sink, b"[7]", b"}");
        let empty = br#"{"v":1,"reports":[],"facts":[7]}"#.to_vec();
        assert_eq!(listed(b""), Some(empty.clone()));
        assert_eq!(
            listed(br#"{"key":"a"}"#),
            Some(empty),
            "one line with no newline"
        );
        assert_eq!(
            listed(b"{}\n"),
            Some(br#"{"v":1,"reports":[{}],"facts":[7]}"#.to_vec())
        );
        let body = listed(b"{\"a\":1}\n{ \"b\" : 2 }\n{\"torn\"");
        assert_eq!(
            body,
            Some(br#"{"v":1,"reports":[{"a":1},{ "b" : 2 }],"facts":[7]}"#.to_vec())
        );
    }

    #[test]
    fn the_body_reserves_the_complete_lines_and_its_frame_alone() {
        let complete = b"{\"a\":1}\n{\"b\":2}\n".to_vec();
        let facts = b"[7]";
        let short = listed(&complete, facts, b"}").expect("a body");
        let torn = [&complete[..], &[b'x'; 4096][..]].concat();
        let torn = listed(&torn, facts, b"}").expect("a body");
        assert_eq!(short, torn, "the torn tail is left out");
        assert_eq!(torn.capacity(), torn.len(), "no room for the tail");
    }

    /// `at_work` must stay within `0..=READS` under every interleaving of permit acquisitions and drops. The loops
    /// sample interleavings.
    #[test]
    fn callers_at_once_hold_at_most_the_permits_and_give_each_back() {
        use super::{AtomicUsize, Ordering, READS, WORKERS, permit};
        let (at_work, callers) = (AtomicUsize::new(0), 2 * WORKERS);
        let start = std::sync::Barrier::new(callers);
        let caller = || {
            start.wait();
            for _ in 0..2_000 {
                let held = permit(&at_work);
                assert!(at_work.load(Ordering::Relaxed) <= READS, "one too many");
                drop(held);
            }
        };
        std::thread::scope(|scope| (0..callers).for_each(|_| drop(scope.spawn(caller))));
        let free: Vec<_> = (0..callers).map_while(|_| permit(&at_work)).collect();
        assert_eq!(free.len(), READS, "each permit came back");
    }

    #[test]
    fn the_longest_fact_fills_its_share_of_the_reservation() {
        let digits = "f".repeat(64);
        let mut text = Vec::new();
        render(&mut text, Some(&digits), [Some(u64::MAX); 2]).expect("the text");
        assert_eq!(text.len() + b",".len(), ENTRY);
    }

    #[test]
    fn the_longest_tail_fills_its_reservation() {
        let (most, mut text) = (u64::MAX, Vec::new());
        let next = format!("{most}.{most}.{most}");
        close(&mut text, [most; 2], Some(&next), Some(most)).expect("the text");
        assert_eq!(text.len(), TAIL);
    }

    #[test]
    fn a_page_of_more_than_one_line_stands_within_the_front_s_bound() {
        let front = include_str!("../../../../tod-front/src/main.rs");
        let bound = front.lines().find_map(|line| {
            let bound = line.strip_prefix("const ANSWER_BYTES: u64 = ")?;
            bound.strip_suffix(" << 20;")?.parse::<usize>().ok()
        });
        let bound = bound.expect("the front's bound, in MiB") << 20;
        let facts = usize::try_from(MOST).expect("a count") * ENTRY + b"[]".len();
        let most = BYTES + facts + FRAME.concat().len() + TAIL;
        assert!(most <= bound, "a body of {most} bytes against {bound}");
    }
}
