//! `docs/decisions/620-the-word-check-reads-across-a-stopped-root-s-stores-and-its.md` defines the scope of `check`
//! across a stopped root, and
//! `docs/decisions/653-the-word-check-reads-the-payloads-of-operations-and-trace-en.md` defines its fourth read.
//! `docs/decisions/746-a-stored-task-that-does-not-decode-is-passed-by-named-and-se.md` defines the lines and the members of
//! its undecoded tasks.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt;
use std::fs::File;
use std::io::{self, BufReader, ErrorKind, Read};
use std::path::{Path, PathBuf};

use tod_core::ports::record_store::{Record, RecordKind as Kind};
use tod_core::records::{
    CompartmentId, ContentHash, CorrelationId, EventStatus, FormError, Key, OperationState,
    PayloadRef, Position, Receipt, SourceId, TaskId, WaitState,
};
use tod_store_sqlite::TreeKind::{self, Index, Rowid, WithoutRowid};
use tod_store_sqlite::Value::{self, Blob, Integer, Null};
use tod_store_sqlite::{AT_RESTART_BOUND_COLUMN, CLAIMABLE_FROM_COLUMN, VERSION_COLUMN};
use tod_store_sqlite::{BODY_COLUMN, KEY_COLUMN, KIND_COLUMN, NotJudged, read_cells};

use super::account::agrees;
use super::layout::{SINK, SPOOL};
use super::projects::landed;
use super::run::POSITIONS;
use super::{setup, wire};
use crate::stores::{self, BLOBS, Stamp};

const COMPARTMENT: (i64, i64) = (0x546F_6442, 1);
pub(super) const SPOOLED: (i64, i64) = (0x546F_6449, 1);
const _: () = assert!(
    tod_intake_spool::LAYOUT == SPOOLED.1,
    "`positions` reads the tables `base` and `source`, and `account` the table `delivery`, as layout 1 forms them: a new layout step needs a look at both"
);

type Stamps = [Option<Stamp>; 4];
pub(super) type Open<'a> = &'a dyn Fn(&Path) -> io::Result<Option<File>>;
/// `Payloads` maps each compartment and payload hash to `(stored events, pending events among them)` in
/// `Stored::payloads`, and to `(operations, trace entries)` in `Stored::others`.
type Payloads = BTreeMap<CompartmentId, HashMap<[u8; 32], (u64, u64)>>;
type Line = (u64, TaskId);

/// `stamps` returns stamps in order: `own`, each file in `mains`, the `blobs` and `spool` directories, then the sink.
/// Making or removing a file in `blobs` changes that directory's stamp.
pub fn stamps(own: Stamps, data: &Path, mains: &[PathBuf]) -> io::Result<Vec<Option<Stamp>>> {
    let mut found = own.to_vec();
    for main in mains {
        found.extend(stores::stamps(main)?);
    }
    for name in [BLOBS, SPOOL, SINK] {
        found.push(stores::stamp_of(&data.join(name))?);
    }
    Ok(found)
}

#[must_use]
pub fn reason(found: NotJudged) -> String {
    match found {
        NotJudged::PageSize(size) => format!("page size {size}"),
        NotJudged::Layout(layout) => format!("layout {layout}"),
        NotJudged::Header { .. } => "the first page".to_owned(),
        NotJudged::Schema { .. } => "the schema page".to_owned(),
        NotJudged::Log(_) => "the log".to_owned(),
        NotJudged::Page(page) => format!("page {page}"),
        NotJudged::Read(kind) => format!("a read failed: {kind}"),
    }
}

pub(super) fn kind_of(values: &[Value<'_>], read: &[Kind]) -> Option<Kind> {
    let named = |kind: &&Kind| values.get(KIND_COLUMN) == Some(&Integer(kind.code().into()));
    read.iter().find(named).copied()
}

pub(super) fn record_of(kind: Kind, values: &[Value<'_>]) -> Result<Record, FormError> {
    let body = match values.get(BODY_COLUMN) {
        Some(Blob(body)) => *body,
        _ => &[],
    };
    tod_core::records::decode(kind, body)
}

/// `key_of` returns the key of a row of `kind` whose version is 1 or more and whose body is a blob.
fn key_of(kind: Kind, values: &[Value<'_>]) -> Option<Key> {
    match [KEY_COLUMN, VERSION_COLUMN, BODY_COLUMN].map(|column| values.get(column)) {
        [Some(Blob(key)), Some(Integer(1..)), Some(Blob(_))] => Key::from_bytes(kind, key).ok(),
        _ => None,
    }
}

/// `task_of` returns the key of a task's row that `key_of` passes and whose two time cells are each null or 8 bytes long.
fn task_of(values: &[Value<'_>]) -> Option<TaskId> {
    let cell = |column: usize| values.get(column).copied().unwrap_or(Null);
    let timed = |column| matches!(cell(column), Null | Blob([_, _, _, _, _, _, _, _]));
    match key_of(Kind::Task, values)? {
        Key::Task(task) if timed(CLAIMABLE_FROM_COLUMN) && timed(AT_RESTART_BOUND_COLUMN) => {
            Some(task)
        }
        _ => None,
    }
}

fn owed(stored: &mut Payloads, own: CompartmentId, hash: ContentHash) -> &mut (u64, u64) {
    let hashes = stored.entry(own).or_default();
    hashes.entry(*hash.as_bytes()).or_default()
}

#[derive(Default)]
pub struct Stored {
    undecoded: bool,
    undecoded_entry: bool,
    payloads: Payloads,
    others: Payloads,
    cursors: Vec<(SourceId, Position)>,
    receipts: Vec<Option<Line>>,
    undecoded_tasks: Vec<TaskId>,
    pending_tasks: HashSet<TaskId>,
    /// The wait that each pending completion names, the event's compartment and the task that it is bound to.
    completions: Vec<(CorrelationId, CompartmentId, Option<TaskId>)>,
    open_waits: HashMap<CorrelationId, (CompartmentId, TaskId)>,
}

impl Stored {
    pub fn row(&mut self, values: &[Value<'_>]) {
        use Kind::{Event, Operation, SourceCursor, Task, TraceEntry, Wait};
        let read = [Event, SourceCursor, Operation, TraceEntry, Task, Wait];
        let Some(kind) = kind_of(values, &read) else {
            return;
        };
        match record_of(kind, values) {
            Ok(Record::Event(event)) => {
                let owed = owed(&mut self.payloads, event.compartment, event.payload_hash);
                owed.0 += 1;
                if event.status == EventStatus::Pending {
                    owed.1 += 1;
                    self.pending_tasks.extend(event.task);
                    let wait = event.correlation_id;
                    let named = wait.map(|wait| (wait, event.compartment, event.task));
                    self.completions.extend(named);
                }
            }
            Ok(Record::SourceCursor(cursor)) => self.cursors.push((cursor.source, cursor.position)),
            Ok(Record::Operation(operation)) => {
                let (own, hash) = (operation.compartment, operation.payload_hash);
                let (operations, _) = owed(&mut self.others, own, hash);
                *operations += 1;
                let confirmed = operation.state == OperationState::Confirmed;
                if confirmed && operation.destination == setup::sink() {
                    let receipt = operation.receipt.as_ref().and_then(ordinal);
                    self.receipts.push(receipt.zip(Some(operation.task)));
                }
            }
            Ok(Record::TraceEntry(entry)) => {
                if let PayloadRef::Stored(hash) = entry.payload_ref {
                    let (_, traces) = owed(&mut self.others, entry.compartment, hash);
                    *traces += 1;
                }
            }
            Ok(record @ Record::Task(_)) => {
                self.undecoded |= task_of(values).is_none() || !agrees(values, &record);
            }
            Err(_) if kind == Task => match task_of(values) {
                Some(task) => self.undecoded_tasks.push(task),
                None => self.undecoded = true,
            },
            Ok(Record::Wait(wait))
                if wait.state == WaitState::Open
                    && key_of(kind, values) == Some(Key::Wait(wait.correlation_id)) =>
            {
                let named = (wait.compartment, wait.task);
                self.open_waits.insert(wait.correlation_id, named);
            }
            // Each other wait is passed over, as a row of a kind outside `read`.
            _ if kind == Wait => {}
            _ if kind == TraceEntry => self.undecoded_entry = true,
            _ => self.undecoded = true,
        }
    }
}

fn ordinal(receipt: &Receipt) -> Option<u64> {
    let ordinal = receipt.as_str().strip_prefix("line-")?.parse().ok()?;
    (ordinal > 0 && receipt.as_str() == format!("line-{ordinal}")).then_some(ordinal)
}

#[derive(Default)]
pub struct Found {
    events: u64,
    unheld: u64,
    pending: u64,
    pub(super) serves: bool,
    pub(super) projects: HashSet<SourceId>,
    cursors: usize,
    apart: u64,
    lines: u64,
    part: u64,
    receipt: u64,
    lineless: Vec<TaskId>,
    shared: Vec<TaskId>,
    first_apart: String,
    /// What the fourth read found, or the reason at which it ended.
    others: Option<Result<(u64, u64), String>>,
    /// One line for each task whose body does not decode.
    pub rows: String,
    undecoded: usize,
    /// The tasks among them that a pending event is bound to, or whose open wait one completes.
    waiting: Vec<TaskId>,
}

impl fmt::Display for Found {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (events, unheld, pending) = (self.events, self.unheld, self.pending);
        let (serves, cursors, apart) = (u8::from(self.serves), self.cursors, self.apart);
        let (lines, part, receipt) = (self.lines, self.part, self.receipt);
        let (lineless, shared) = (self.lineless.len(), self.shared.len());
        write!(
            f,
            "events={events} unheld={unheld} pending_unheld={pending} serves={serves} cursors={cursors} apart={apart} \
             lines={lines} part={part} receipt={receipt} lineless={lineless} shared={shared}"
        )?;
        if let Some(Ok((operations, traces))) = &self.others {
            write!(f, " operations_unheld={operations} traces_unheld={traces}")?;
        }
        let (tasks, pending) = (self.undecoded, self.waiting.len());
        write!(f, " tasks_undecoded={tasks} pending_undecoded={pending}")
    }
}

impl Found {
    #[must_use]
    pub fn refusal(&self) -> Option<String> {
        let (class, tasks): (_, &[TaskId]) = match self {
            Self { waiting, .. } if !waiting.is_empty() => ("task", waiting),
            Self {
                others: Some(Err(reason)),
                ..
            } => return Some(format!("not judged: {reason}")),
            Self { unheld: 1.., .. } => ("payload", &[]),
            Self { apart: 1.., .. } => ("position", &[]),
            Self { lineless, .. } if !lineless.is_empty() => ("receipt", lineless),
            Self { shared, .. } if !shared.is_empty() => ("shared", shared),
            _ => match self.others {
                Some(Ok((1.., _))) => ("operation", &[]),
                Some(Ok((_, 1..))) => ("trace", &[]),
                _ => return None,
            },
        };
        let tasks = tasks.iter().take(2).map(|task| format!(" task={task}"));
        let tasks: String = tasks.collect();
        Some(format!("{self} class={class}{}{tasks}", self.first_apart))
    }
}

pub fn read(data: &Path, all: &[PathBuf], stored: Stored, open: Open<'_>) -> Result<Found, String> {
    if stored.undecoded {
        return Err("a stored body".to_owned());
    }
    let (spool, sink) = (data.join(SPOOL), data.join(SINK));
    let main = spool.join(tod_intake_spool::FILE_NAME);
    let stands = |path: &Path| stores::stands(path).map_err(|error| reason(error.into()));
    let serves = match (stands(&spool)?, stands(&main)?, stands(&sink)?) {
        (true, true, true) => true,
        (false, _, false) => false,
        _ => return Err("the spool or the sink".to_owned()),
    };
    let (blobs, listed) = (data.join(BLOBS), HashSet::<_>::from_iter(all));
    let named = |one: &CompartmentId| blobs.join(format!("{}.db", one.scope()));
    let known = |path: PathBuf| match listed.contains(&path) || !stands(&path)? {
        true => Ok(()),
        false => Err("a file changed under the walk".to_owned()),
    };
    let mut first = stored.payloads.keys().map(named).chain([main.clone()]);
    first.try_for_each(known)?;
    let mut found = Found::default();
    (found.serves, found.cursors) = (serves, stored.cursors.len());
    let sources = stored.cursors.iter().map(|(source, _)| source);
    let further = sources.filter(|source| !landed().contains(source));
    found.projects = further.cloned().collect();
    let of_blobs = |why| format!("blobs: {}", reason(why));
    payloads(&named, stored.payloads, open, &mut found).map_err(of_blobs)?;
    if serves {
        let read = positions(&main, &stored.cursors, open, &mut found);
        read.map_err(|why| format!("spool: {}", reason(why)))?;
        let receipts: Option<Vec<_>> = stored.receipts.into_iter().collect();
        let read = lined(&sink, &receipts.ok_or("a receipt")?, open, &mut found);
        read.map_err(|why| format!("sink: {}", reason(why.into())))?;
    }
    // The fourth read runs beside an undecoded task, and a class of the reads above ends the word ahead of it.
    let refused = found.refusal().is_some();
    found.undecoded = stored.undecoded_tasks.len();
    // A completion settles a wait of its own compartment, whose task it is bound to where it is bound.
    let parked = stored.completions.iter().filter_map(|(id, own, bound)| {
        let (home, task) = stored.open_waits.get(id)?;
        (own == home && bound.is_none_or(|bound| bound == *task)).then_some(task)
    });
    let waited: HashSet<_> = stored.pending_tasks.iter().chain(parked).collect();
    for task in stored.undecoded_tasks {
        let waits = waited.contains(&task);
        let pending = if waits { "yes" } else { "no" };
        found.rows += &format!("check task={task} undecoded pending={pending}\n");
        found.waiting.extend(waits.then_some(task));
    }
    if refused {
        return Ok(found);
    }
    let others = || {
        if stored.undecoded_entry {
            return Err("a stored body".to_owned());
        }
        stored.others.keys().map(named).try_for_each(known)?;
        let mut others = Found::default();
        payloads(&named, stored.others, open, &mut others).map_err(of_blobs)?;
        Ok((others.unheld, others.pending))
    };
    found.others = Some(others());
    Ok(found)
}

fn payloads(
    named: &dyn Fn(&CompartmentId) -> PathBuf,
    stored: Payloads,
    open: Open<'_>,
    found: &mut Found,
) -> Result<(), NotJudged> {
    for (compartment, mut owed) in stored {
        found.events += owed.values().map(|(events, _)| events).sum::<u64>();
        let main = &named(&compartment);
        let trees = &[("meta", Rowid), ("sqlite_autoindex_blob_1", Index)];
        let (own, mut due) = (compartment.scope().to_bytes(), true);
        let present = cells(main, COMPARTMENT, trees, open, &mut |tree, row| match row {
            [Null, Blob(id), Integer(1)] if tree == 0 && *id == own => std::mem::take(&mut due),
            [Blob(hash), Integer(_)] if tree == 1 && !due => {
                owed.remove(*hash);
                hash.len() == 32
            }
            _ => false,
        })?;
        if present && due {
            return Err(NotJudged::Read(ErrorKind::InvalidData));
        }
        for (events, pending) in owed.into_values() {
            found.unheld += events;
            found.pending += pending;
        }
    }
    Ok(())
}

fn cells(
    main: &Path,
    application_id_and_layout: (i64, i64),
    trees: &[(&str, TreeKind)],
    open: Open<'_>,
    each: &mut dyn FnMut(usize, &[Value<'_>]) -> bool,
) -> Result<bool, NotJudged> {
    let Some(file) = open(main)? else {
        return Ok(false);
    };
    let log = open(&stores::beside(main, "-wal"))?;
    read_cells(&file, log.as_ref(), application_id_and_layout, trees, each)?;
    Ok(true)
}

fn positions(
    main: &Path,
    cursors: &[(SourceId, Position)],
    open: Open<'_>,
    found: &mut Found,
) -> Result<(), NotJudged> {
    let (mut base, mut sources) = (None, HashMap::new());
    let whole = |value: i64| u64::try_from(value).ok();
    let trees = [("base", Rowid), ("source", WithoutRowid)];
    cells(main, SPOOLED, &trees, open, &mut |tree, row| match row {
        [Null, Integer(position), Integer(1)] if tree == 0 && base.is_none() => {
            base = whole(*position);
            base.is_some_and(|base| base > 0 && base.is_multiple_of(POSITIONS))
        }
        [Blob(name), Integer(last), Integer(acked)] if tree == 1 => {
            let row = whole(*last).zip(whole(*acked));
            row.is_some_and(|row| sources.insert(name.to_vec(), row).is_none())
        }
        _ => false,
    })?;
    let base = base.ok_or(NotJudged::Read(ErrorKind::InvalidData))?;
    let end = base.saturating_add(POSITIONS);
    let ranged =
        |(last, acked): &(u64, u64)| (base..=*last).contains(acked) && base < *last && *last <= end;
    if !sources.values().all(ranged) {
        return Err(NotJudged::Read(ErrorKind::InvalidData));
    }
    for (source, position) in cursors {
        let row = sources.get(source.as_str().as_bytes());
        let (last, acked) = row.copied().unwrap_or((base, base));
        let cursor = position.get();
        if cursor > last || !wire::covered(cursor, acked, last, end - last) {
            if found.apart == 0 {
                found.first_apart = format!(" cursor={cursor} acked={acked} last={last}");
            }
            found.apart += 1;
        }
    }
    Ok(())
}

fn lined(sink: &Path, receipts: &[Line], open: Open<'_>, found: &mut Found) -> io::Result<()> {
    (found.lines, found.part) = counted(open(sink)?.ok_or(ErrorKind::NotFound)?)?;
    let mut earlier = HashSet::new();
    for (receipt, task) in receipts {
        found.receipt = found.receipt.max(*receipt);
        let (lineless, shared) = (*receipt > found.lines, !earlier.insert(receipt));
        found.lineless.extend(lineless.then_some(task));
        found.shared.extend(shared.then_some(task));
    }
    Ok(())
}

/// `counted` returns `(line ends, bytes behind the last line end)`.
fn counted(sink: impl Read) -> io::Result<(u64, u64)> {
    let (mut lines, mut part) = (0, 0);
    for byte in BufReader::new(sink).bytes() {
        (lines, part) = match byte? {
            b'\n' => (lines + 1, 0),
            _ => (lines, part + 1),
        };
    }
    Ok((lines, part))
}

#[cfg(test)]
mod tests {
    use std::fs::{self, DirBuilder};
    use std::os::unix::fs::DirBuilderExt;

    use tod_core::ports::blob_store::BlobStore;
    use tod_core::records::{ScopeId, Timestamp};
    use tod_intake_spool::IntakeSpool;

    use super::*;
    use crate::stores::Scratch;

    fn scratch(name: &str) -> Scratch {
        let binary = std::env::current_exe().expect("the test binary");
        let root = binary.parent().expect("the test binary's directory");
        Scratch::new(root, name).expect("a directory of the case")
    }

    struct Pieces<'a> {
        left: &'a [u8],
        reads: usize,
        handed: usize,
    }

    impl Read for Pieces<'_> {
        fn read(&mut self, into: &mut [u8]) -> io::Result<usize> {
            self.reads += 1;
            if self.reads.is_multiple_of(3) {
                return Err(ErrorKind::Interrupted.into());
            }
            let count = self.left.len().min(into.len()).min(7);
            let (head, left) = self.left.split_at(count);
            into[..count].copy_from_slice(head);
            (self.left, self.handed) = (left, self.handed + count);
            Ok(count)
        }
    }

    #[test]
    fn each_byte_of_the_sink_is_taken_once_and_a_part_line_is_no_line() {
        for (text, counts) in [
            ("", (0, 0)),
            ("a part line", (0, 11)),
            ("one line\n", (1, 0)),
            ("one line\n\na third line\nand a part", (3, 10)),
        ] {
            let mut sink = Pieces {
                left: text.as_bytes(),
                reads: 0,
                handed: 0,
            };
            assert_eq!(counted(&mut sink).expect("each piece"), counts, "{text:?}");
            assert_eq!(sink.handed, text.len(), "{text:?}");
        }
    }

    #[test]
    fn a_receipt_is_the_ordinal_of_a_line_in_plain_digits() {
        for (text, answer) in [
            ("line-1", Some(1)),
            ("line-10", Some(10)),
            ("line-18446744073709551615", Some(u64::MAX)),
            ("line-18446744073709551616", None),
            ("line-0", None),
            ("line-01", None),
            ("line-+1", None),
            ("line-1 ", None),
            ("line-", None),
            ("1", None),
        ] {
            let receipt = Receipt::new(text).expect("a receipt's text");
            assert_eq!(ordinal(&receipt), answer, "{text:?}");
        }
    }

    fn opened(path: &Path) -> io::Result<Option<File>> {
        match File::open(path) {
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
            file => file.map(Some),
        }
    }

    #[test]
    fn a_store_file_that_the_list_lacks_ends_the_reads_as_a_changed_file() {
        let case = scratch("across-listed");
        let data = case.path().join("data");
        let stores = stores::create(&data).expect("the stores");
        let at = Timestamp::from_millis(1 << 40);
        let compartment = CompartmentId::of(ScopeId::mint(at, 1).expect("an id"));
        let hash = stores.blobs.put(compartment, b"one").expect("a payload");
        drop(stores);
        drop(IntakeSpool::create(&data.join(SPOOL), at).expect("a spool"));
        fs::write(data.join(SINK), "").expect("a sink");
        let held = data.join(BLOBS).join(format!("{}.db", compartment.scope()));
        let spool = data.join(SPOOL).join(tod_intake_spool::FILE_NAME);
        let opens = std::cell::Cell::new(0);
        let counting = |path: &Path| {
            opens.set(opens.get() + 1);
            opened(path)
        };
        let answer = |mains: &[&PathBuf]| {
            let payloads = HashMap::from([(*hash.as_bytes(), (1, 0))]);
            let stored = Stored {
                payloads: BTreeMap::from([(compartment, payloads)]),
                ..Stored::default()
            };
            let mains = Vec::from_iter(mains.iter().map(|main| (*main).clone()));
            opens.set(0);
            let found = read(&data, &mains, stored, &counting);
            let found = found.map(|found| (found.serves, found.unheld));
            (found, opens.get())
        };
        let unread = |reason: &str| (Err(reason.to_owned()), 0);
        let changed = unread("a file changed under the walk");
        let listed = answer(&[&held, &spool]);
        assert_eq!(listed, (Ok((true, 0)), 5), "both are listed");
        assert_eq!(answer(&[&spool]), changed, "an unlisted compartment's file");
        assert_eq!(answer(&[&held]), changed, "an unlisted spool");
        fs::remove_file(data.join(SINK)).expect("the sink goes");
        let sunk = unread("the spool or the sink");
        assert_eq!(answer(&[&spool]), sunk, "an unlisted file and no sink");
        fs::write(data.join(SINK), "").expect("a sink");
        fs::remove_file(&held).expect("the compartment's file goes");
        assert_eq!(answer(&[&spool]), (Ok((true, 1)), 4), "an absent file");
        fs::remove_dir_all(data.join(SPOOL)).expect("the spool goes");
        fs::write(data.join(SPOOL), "").expect("a file at its name");
        let failed = unread("a read failed: not a directory");
        assert_eq!(answer(&[&spool]), failed, "a failed look at the spool");
        fs::remove_dir_all(&data).expect("the root goes");
        let made = [case.path().to_path_buf()];
        case.remove(&[], &made).expect("the case's directory goes");
    }

    #[test]
    fn an_unlisted_file_of_an_operation_s_compartment_ends_the_fourth_read_unopened() {
        let case = scratch("across-others");
        let data = case.path().join("data");
        let stores = stores::create(&data).expect("the stores");
        let at = Timestamp::from_millis(1 << 40);
        let compartment = CompartmentId::of(ScopeId::mint(at, 1).expect("an id"));
        let hash = stores.blobs.put(compartment, b"one").expect("a payload");
        drop(stores);
        let held = data.join(BLOBS).join(format!("{}.db", compartment.scope()));
        let opens = std::cell::Cell::new(0);
        let counting = |path: &Path| {
            opens.set(opens.get() + 1);
            opened(path)
        };
        let earlier = CompartmentId::of(ScopeId::mint(at, 0).expect("an id"));
        let undecoded_entry = std::cell::Cell::new(false);
        let answer = |mains: &[PathBuf], payloads: Payloads, counts: (u64, u64)| {
            let owed = HashMap::from([(*hash.as_bytes(), counts)]);
            let stored = Stored {
                undecoded_entry: undecoded_entry.get(),
                payloads,
                others: BTreeMap::from([(earlier, HashMap::new()), (compartment, owed)]),
                ..Stored::default()
            };
            opens.set(0);
            let found = read(&data, mains, stored, &counting);
            let others = found.and_then(|found| found.others.transpose());
            (others, opens.get())
        };
        let listed = [held.clone()];
        let none = Payloads::new;
        let held_all = (Ok(Some((0, 0))), 3);
        assert_eq!(answer(&listed, none(), (1, 2)), held_all, "listed");
        let changed = Err("a file changed under the walk".to_owned());
        let unlisted = answer(&[], none(), (1, 2));
        assert_eq!(unlisted, (changed, 0), "no open of its file");
        undecoded_entry.set(true);
        let body = Err("a stored body".to_owned());
        let undecoded = answer(&[], none(), (1, 2));
        assert_eq!(undecoded, (body, 0), "ahead of an unlisted file");
        undecoded_entry.set(false);
        let other = CompartmentId::of(ScopeId::mint(at, 2).expect("an id"));
        let event = || {
            let owed = HashMap::from([(*hash.as_bytes(), (1, 0))]);
            Payloads::from([(other, owed)])
        };
        let refused = answer(&[], event(), (1, 2));
        assert_eq!(refused, (Ok(None), 1), "behind a class of the first read");
        fs::remove_file(&held).expect("the compartment's file goes");
        let lacking = (Ok(Some((1, 2))), 2);
        assert_eq!(answer(&[], none(), (1, 2)), lacking, "an absent file");
        fs::remove_dir_all(data.join(BLOBS)).expect("the compartments go");
        fs::write(data.join(BLOBS), "").expect("a file at their name");
        let failed = || (Err("a read failed: not a directory".to_owned()), 0);
        assert_eq!(
            answer(&[], none(), (1, 2)),
            failed(),
            "the fourth read's look"
        );
        assert_eq!(
            answer(&[], event(), (1, 2)),
            failed(),
            "the first read's look"
        );
        fs::remove_dir_all(&data).expect("the root goes");
        let made = [case.path().to_path_buf()];
        case.remove(&[], &made).expect("the case's directory goes");
    }

    #[test]
    fn a_row_of_the_other_tree_s_form_in_a_compartment_s_file_is_not_judged() {
        let case = scratch("across-forms");
        let data = case.path().join("data");
        let stores = stores::create(&data).expect("the stores");
        let at = Timestamp::from_millis(1 << 40);
        let compartment = CompartmentId::of(ScopeId::mint(at, 1).expect("an id"));
        let hash = stores.blobs.put(compartment, b"one").expect("a payload");
        drop(stores);
        let held = data.join(BLOBS).join(format!("{}.db", compartment.scope()));
        let read = || {
            let owed = HashMap::from([(*hash.as_bytes(), (1, 0))]);
            let stored = BTreeMap::from([(compartment, owed)]);
            let mut found = Found::default();
            let read = payloads(&|_| held.clone(), stored, &opened, &mut found);
            read.map(|()| found.unheld)
        };
        let hex = |bytes: &[u8]| String::from_iter(bytes.iter().map(|byte| format!("{byte:02x}")));
        let (own, hash) = (hex(&compartment.scope().to_bytes()), hex(hash.as_bytes()));
        let run = |sql: &str, tree: &str| {
            let engine = rusqlite::Connection::open(&held).expect("a connection of the case");
            engine.execute_batch(sql).expect("the case's statements");
            let root = "SELECT rootpage FROM sqlite_schema WHERE name = ?1";
            let root = engine.query_row(root, [tree], |row| row.get::<_, u32>(0));
            root.expect("the tree's root")
        };
        assert_eq!(read(), Ok(0), "the file as made");
        run("DELETE FROM blob", "blob");
        assert_eq!(read(), Ok(1), "the compartment holds no payload");
        run("DELETE FROM meta", "meta");
        assert_eq!(
            read(),
            Err(NotJudged::Read(ErrorKind::InvalidData)),
            "the file has no compartment row"
        );
        let entry = format!(
            "DROP TABLE meta; CREATE TABLE meta (x); INSERT INTO meta (rowid, x) VALUES (2, x'{hash}');
             ALTER TABLE meta ADD COLUMN y; INSERT INTO meta (rowid, y) VALUES (1, x'{own}');
             DELETE FROM blob"
        );
        let meta = run(&entry, "meta");
        assert_eq!(read(), Err(NotJudged::Page(meta)), "an entry's form");
        let row = format!(
            "DELETE FROM meta; DROP TABLE blob; CREATE TABLE blob (x, y, UNIQUE (x, y));
             INSERT INTO blob (rowid, y) VALUES (1, x'{own}')"
        );
        let index = run(&row, "sqlite_autoindex_blob_1");
        assert_eq!(read(), Err(NotJudged::Page(index)), "the row's form");
        fs::remove_dir_all(&data).expect("the root goes");
        let made = [case.path().to_path_buf()];
        case.remove(&[], &made).expect("the case's directory goes");
    }

    #[test]
    fn a_full_and_drained_spool_covers_the_cursor_at_its_last_position_alone() {
        let case = scratch("across-full");
        let dir = case.path().join("spool");
        let source = SourceId::new("intake").expect("a source");
        let spool = IntakeSpool::create(&dir, Timestamp::from_millis(1 << 40));
        let spool = spool.expect("a spool");
        let base = spool.last(&source).expect("the base").get();
        assert_eq!(spool.left(&source), Ok(POSITIONS), "the count of positions");
        drop(spool);
        let main = dir.join(tod_intake_spool::FILE_NAME);
        let full = base + POSITIONS;
        for (last, apart) in [(full - 1, 0), (full, 1)] {
            let engine = rusqlite::Connection::open(&main).expect("a connection of the case");
            let row = "INSERT OR REPLACE INTO source (name, last, acked) VALUES (?1, ?2, ?2)";
            let last = i64::try_from(last).expect("a position");
            let name = source.as_str().as_bytes();
            engine
                .execute(row, rusqlite::params![name, last])
                .expect("the source's row");
            drop(engine);
            let at = |position| (source.clone(), Position::new(position).expect("a position"));
            let mut found = Found::default();
            let cursors = [at(base), at(full)];
            let read = positions(&main, &cursors[..1], &opened, &mut found);
            assert_eq!(
                (read, found.apart),
                (Ok(()), 1),
                "a cursor at the base, with the last position {last}"
            );
            let mut found = Found::default();
            let read = positions(&main, &cursors[1..], &opened, &mut found);
            assert_eq!(
                (read, found.apart),
                (Ok(()), 1 - apart),
                "a cursor at the last position"
            );
        }
        fs::remove_dir_all(&dir).expect("the spool goes");
        let made = [case.path().to_path_buf()];
        case.remove(&[], &made).expect("the case's directory goes");
    }

    #[test]
    fn a_base_s_tree_with_no_row_or_with_a_row_of_a_source_s_form_is_not_judged() {
        let case = scratch("across-base-row");
        let dir = case.path().join("spool");
        let source = SourceId::new("intake").expect("a source");
        let spool = IntakeSpool::create(&dir, Timestamp::from_millis(1 << 40));
        let spool = spool.expect("a spool");
        let base = spool.last(&source).expect("the base").get();
        let base = i64::try_from(base).expect("a position");
        drop(spool);
        let main = dir.join(tod_intake_spool::FILE_NAME);
        let read = || positions(&main, &[], &opened, &mut Found::default());
        let run = |sql: &str| {
            let engine = rusqlite::Connection::open(&main).expect("a connection of the case");
            engine.execute_batch(sql).expect("the case's statements");
        };
        assert_eq!(read(), Ok(()), "the spool as made");
        run("DELETE FROM base");
        let rowless = Err(NotJudged::Read(ErrorKind::InvalidData));
        assert_eq!(read(), rowless, "no base's row");
        let plain = "DROP TABLE base; CREATE TABLE base (name, last);";
        run(&format!(
            "{plain} INSERT INTO base (rowid, last) VALUES (1, {base})"
        ));
        assert_eq!(read(), Ok(()), "the base's row alone");
        let (acked, last) = (base + 1, base + 2);
        run(&format!(
            "INSERT INTO base (rowid, name, last) VALUES ({acked}, x'6f', {last})"
        ));
        let read = read();
        assert!(matches!(read, Err(NotJudged::Page(_))), "{read:?}");
        run(&format!(
            "DELETE FROM base; DROP TABLE source; CREATE TABLE other (name, last);
             CREATE INDEX source ON other (name, last); INSERT INTO other (rowid, last) VALUES (1, {base});
             PRAGMA writable_schema = ON; UPDATE sqlite_schema SET type = 'table' WHERE name = 'source'"
        ));
        let read = positions(&main, &[], &opened, &mut Found::default());
        assert!(matches!(read, Err(NotJudged::Page(_))), "{read:?}");
        fs::remove_dir_all(&dir).expect("the spool goes");
        let made = [case.path().to_path_buf()];
        case.remove(&[], &made).expect("the case's directory goes");
    }

    #[test]
    fn a_change_of_each_file_that_a_read_opens_or_finds_absent_is_told() {
        let case = scratch("across-stamps");
        let data = case.path().join("data");
        let mut dir = DirBuilder::new();
        dir.recursive(true).mode(0o700);
        for part in [BLOBS, SPOOL] {
            dir.create(data.join(part)).expect("a part of the root");
        }
        let held = data.join(BLOBS).join(format!("{}.db", "0a".repeat(16)));
        let absent = data.join(BLOBS).join(format!("{}.db", "0b".repeat(16)));
        let spool = data.join(SPOOL).join(tod_intake_spool::FILE_NAME);
        let mains = [held.clone(), spool.clone()];
        fs::write(&held, "a compartment").expect("a file");
        let look = || stamps([None; 4], &data, &mains).expect("each stamp");
        let log = |main: &Path| stores::beside(main, "-wal");
        for name in [BLOBS, SPOOL, SINK] {
            for suffix in ["-wal", "-shm"] {
                let other = stores::beside(&data.join(name), suffix);
                let ahead = look();
                fs::write(&other, "unrelated").expect("a sibling file");
                assert_eq!(look(), ahead, "{} is outside the walk", other.display());
            }
        }
        for file in [&absent, &log(&held), &spool, &log(&spool), &data.join(SINK)] {
            let ahead = look();
            assert_eq!(look(), ahead, "no change");
            fs::write(file, "made").expect("a made file");
            let made = look();
            assert_ne!(made, ahead, "{} is made", file.display());
            fs::write(file, "longer").expect("a longer file");
            let longer = look();
            if *file != absent {
                assert_ne!(longer, made, "{} is longer", file.display());
            }
            fs::remove_file(file).expect("the file goes");
            assert_ne!(look(), longer, "{} is gone", file.display());
        }
        let own = [Some((1, 2, 3, 4)), None, None, None];
        assert_ne!(
            stamps(own, &data, &mains).expect("each stamp"),
            look(),
            "the record store's"
        );
        fs::remove_dir_all(&data).expect("the root goes");
        let made = [case.path().to_path_buf()];
        case.remove(&[], &made).expect("the case's directory goes");
    }
}
