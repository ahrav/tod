use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use tod_core::port_error::PortError;
use tod_core::ports::record_store::{
    DueIndex, Expect, IndexEntry, PageLimit, Record, RecordStore, TRANSACTION_BOUND, Transaction,
};
use tod_core::records::{
    CancelRule, Claim, ClaimId, ClaimState, CompartmentId, ContentHash, CorrelationId, DeliveryId,
    DeliveryKey, DestinationId, EffectKind, Event, EventId, EventKind, Link, LinkId, LinkKind,
    Operation, OperationId, Origin, RunId, ScopeId, Serves, SourceId, Statement, SubjectId, Task,
    TaskId, Timestamp, Trigger, Wait, WaitState,
};
use tod_store_sqlite::SqliteStore;

use crate::sensitivity::{Spread, spread};

const USAGE: &str =
    "usage: cargo xtask scaled [--units <n>[,<n>]...] [--reads <n>] [--dir <directory>]";

pub const UNITS: [usize; 3] = [480, 4_800, 48_000];

const AT: u64 = 1_700_000_000_000;
const THROUGH: u64 = AT + 1_000;
const LATER: u64 = AT + 10_000;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Plan {
    pub units: Vec<usize>,
    pub reads: usize,
    pub dir: PathBuf,
}

/// # Errors
///
/// `plan` returns `USAGE` for unknown flags, missing arguments, invalid `--units` entries, or invalid `--reads`
/// counts. Each units entry must parse as a `usize`; the read count must parse as a positive `usize`.
pub fn plan(args: &[String]) -> Result<Plan, String> {
    let usage = || USAGE.to_string();
    let mut plan = Plan {
        units: UNITS.to_vec(),
        reads: 201,
        dir: PathBuf::from("target/scaled"),
    };
    let mut rest = args.iter();
    while let Some(flag) = rest.next() {
        let value = rest.next().ok_or_else(usage)?;
        match flag.as_str() {
            "--units" => {
                let sizes = value.split(',').map(|size| size.parse::<usize>().ok());
                plan.units = sizes.collect::<Option<Vec<_>>>().ok_or_else(usage)?;
            }
            "--reads" => {
                let count = value.parse::<usize>().ok().filter(|&count| count >= 1);
                plan.reads = count.ok_or_else(usage)?;
            }
            "--dir" => plan.dir = PathBuf::from(value),
            _ => return Err(usage()),
        }
    }
    Ok(plan)
}

fn at(millis: u64) -> Timestamp {
    Timestamp::from_millis(millis)
}

/// Mints ids one millisecond apart from `AT` under one scope.
struct Mint {
    count: u64,
    scope: ScopeId,
}

impl Mint {
    fn new() -> Option<Self> {
        let scope = ScopeId::mint(at(AT), 1)?;
        Some(Self { count: 1, scope })
    }

    fn next(&mut self) -> (Timestamp, u128) {
        self.count += 1;
        (at(AT + self.count), u128::from(self.count))
    }

    /// The eight records of one task, its two ids and the ids of its event. The task and its open wait stand at
    /// `time`.
    fn unit(&mut self, source: &SourceId, time: Timestamp) -> Option<(Named, [Record; 8])> {
        let (scope, compartment) = (self.scope, CompartmentId::of(self.scope));
        let (moment, draw) = self.next();
        let parent = TaskId::mint(moment, draw)?;
        let (moment, draw) = self.next();
        let mut task = Task::new(
            TaskId::mint(moment, draw)?,
            Serves::Goal,
            scope,
            compartment,
            time,
        );
        task.parent_task = Some(parent);
        let owner = task.id;
        let (moment, draw) = self.next();
        let subject = SubjectId::mint(moment, draw)?;
        let destination = DestinationId::new("tracker").ok()?;
        let operation = |mint: &mut Self| {
            let (_, draw) = mint.next();
            let effect = EffectKind::new(&format!("effect-{draw}")).ok()?;
            let id = OperationId::derive(compartment, owner, Serves::Goal, &effect, &destination);
            let hash = ContentHash::of(&draw.to_le_bytes());
            let destination = destination.clone();
            Some(Operation::new(
                id,
                owner,
                hash,
                destination,
                scope,
                compartment,
                at(AT),
            ))
        };
        let (first, second) = (operation(self)?, operation(self)?);
        let (moment, draw) = self.next();
        let from = SubjectId::mint(moment, draw)?;
        let (moment, draw) = self.next();
        let kind = LinkKind::new("judges").ok()?;
        let id = LinkId::mint(moment, draw)?;
        let link = Link::new(
            id,
            from,
            subject,
            kind,
            Origin::Owner,
            scope,
            compartment,
            at(AT),
        );
        let (moment, draw) = self.next();
        let (id, run) = (ClaimId::mint(moment, draw)?, RunId::mint(moment, draw)?);
        let statement = Statement::new("holds").ok()?;
        let mut claim = Claim::new(
            id,
            subject,
            statement,
            run,
            false,
            scope,
            compartment,
            at(AT),
        );
        claim.state = ClaimState::Verified;
        let (moment, draw) = self.next();
        let correlation = CorrelationId::mint(moment, draw)?;
        let key = DeliveryKey::new(&format!("delivery-{draw}")).ok()?;
        let delivery = DeliveryId::new(source.clone(), key);
        let kind = EventKind::new("report").ok()?;
        let hash = ContentHash::of(&draw.to_le_bytes());
        let id = EventId::mint(moment, draw)?;
        let mut event = Event::new(id, delivery.clone(), kind, hash, scope, compartment, at(AT));
        event.task = Some(owner);
        event.correlation_id = Some(correlation);
        let wait = |mint: &mut Self, state: WaitState| {
            let (moment, draw) = mint.next();
            let id = CorrelationId::mint(moment, draw)?;
            let (trigger, cancel) = (Trigger::CompletionEvent, CancelRule::WithTask);
            let mut wait = Wait::new(id, owner, trigger, time, cancel, scope, compartment, at(AT));
            wait.state = state;
            Some(wait)
        };
        let (open, settled) = (
            wait(self, WaitState::Open)?,
            wait(self, WaitState::Completed)?,
        );
        let named = Named {
            task: owner,
            parent,
            subject,
            source: source.clone(),
            delivery,
            correlation,
        };
        let records = [
            Record::Task(task),
            Record::Operation(first),
            Record::Operation(second),
            Record::Link(link),
            Record::Claim(claim),
            Record::Event(event),
            Record::Wait(open),
            Record::Wait(settled),
        ];
        Some((named, records))
    }
}

/// The ids a unit's reads name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Named {
    pub task: TaskId,
    pub parent: TaskId,
    pub subject: SubjectId,
    pub source: SourceId,
    pub delivery: DeliveryId,
    pub correlation: CorrelationId,
}

/// `fill` commits `units` units of history under the source `history`, then the current state under the
/// source `current`, and returns the current state's ids. It starts a new history transaction when adding
/// the next unit would exceed `TRANSACTION_BOUND` records. The history stands at `LATER` and the current
/// state at `AT`, with ids minted after the history's.
///
/// # Errors
///
/// `fill` reports a shared error for mint failures and includes the store's error for commit failures.
pub fn fill(store: &dyn RecordStore, units: usize) -> Result<Named, String> {
    let minted = || "scaled: an id or a text failed to mint".to_string();
    let mut mint = Mint::new().ok_or_else(minted)?;
    let history = SourceId::new("history").map_err(|_| minted())?;
    let current = SourceId::new("current").map_err(|_| minted())?;
    let commit = |transaction: Transaction| {
        let landed = store.commit(transaction);
        landed.map_err(|error| format!("scaled: a commit failed: {error}"))
    };
    let mut transaction = Transaction::new();
    for _ in 0..units {
        let (_, records) = mint.unit(&history, at(LATER)).ok_or_else(minted)?;
        if transaction.len() + records.len() > TRANSACTION_BOUND {
            commit(std::mem::take(&mut transaction))?;
        }
        for record in records {
            transaction = transaction.put(record, Expect::Absent);
        }
    }
    let (named, records) = mint.unit(&current, at(AT)).ok_or_else(minted)?;
    if !transaction.is_empty() {
        commit(transaction)?;
    }
    let state = records
        .into_iter()
        .fold(Transaction::new(), |state, record| {
            state.put(record, Expect::Absent)
        });
    commit(state)?;
    Ok(named)
}

/// Each read's name, the index its SQLite statement names, and the rows the current state gives it.
pub const READS: [(&str, &str, usize); 12] = [
    ("event_by_delivery", "record_delivery", 1),
    ("pending_event_summary", "record_pending_source", 1),
    (
        "pending_events_by_correlation",
        "record_pending_correlation",
        1,
    ),
    ("open_waits_of_task", "record_open_wait_task", 1),
    ("records_with_operation_task", "record_operation_task", 2),
    ("records_with_owner_link_to", "record_owner_link_to", 1),
    ("records_with_result_of", "record_result_of", 1),
    ("records_with_child_of", "record_child_of", 1),
    (
        "records_with_pending_event_task",
        "record_pending_event_task",
        1,
    ),
    ("records_with_wait_task", "record_wait_task", 2),
    ("records_due_claimable_from", "record_claimable_from", 1),
    (
        "records_due_open_wait_deadline",
        "record_open_wait_deadline",
        1,
    ),
];

/// # Errors
///
/// `read` returns the store's error.
///
/// # Panics
///
/// `read` panics for `which` of 12 or more.
pub fn read(store: &dyn RecordStore, named: &Named, which: usize) -> Result<usize, PortError> {
    let limit = PageLimit::MAX;
    let with = |entry: IndexEntry| Ok(store.records_with(&entry, None, limit)?.len());
    let due = |index: DueIndex| Ok(store.records_due(index, at(THROUGH), None, limit)?.len());
    match which {
        0 => Ok(usize::from(
            store.event_by_delivery(&named.delivery)?.is_some(),
        )),
        1 => Ok(store.pending_event_summary(&named.source)?.count()),
        2 => {
            let page = store.pending_events_by_correlation(named.correlation, None, limit)?;
            Ok(page.len())
        }
        3 => Ok(store.open_waits_of_task(named.task, None, limit)?.len()),
        4 => with(IndexEntry::OperationTask(named.task)),
        5 => with(IndexEntry::OwnerLinkTo(named.subject)),
        6 => with(IndexEntry::ResultOf(named.subject)),
        7 => with(IndexEntry::ChildOf(named.parent)),
        8 => with(IndexEntry::PendingEventTask(named.task)),
        9 => with(IndexEntry::WaitTask(named.task)),
        10 => due(DueIndex::ClaimableFrom),
        11 => due(DueIndex::OpenWaitDeadline),
        _ => panic!("READS holds twelve reads"),
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Timing {
    pub rows: usize,
    /// Microseconds a call.
    pub micros: Spread,
}

/// `time` runs read `which` once before timing `reads` further calls.
///
/// # Errors
///
/// `time` reports a failed read, a call whose rows differ from the count in `READS`, and `reads` of 0.
pub fn time(
    store: &dyn RecordStore,
    named: &Named,
    which: usize,
    reads: usize,
) -> Result<Timing, String> {
    let (name, _, expected) = READS[which];
    let call = || {
        let rows = read(store, named, which)
            .map_err(|error| format!("scaled: {name} failed: {}", error.kind()))?;
        if rows == expected {
            Ok(rows)
        } else {
            Err(format!("scaled: {name} gave {rows} rows for {expected}"))
        }
    };
    let rows = call()?;
    let mut micros = Vec::with_capacity(reads);
    for _ in 0..reads {
        let start = Instant::now();
        call()?;
        micros.push(start.elapsed().as_secs_f64() * 1e6);
    }
    let micros = spread(&micros).ok_or_else(|| "scaled: no timed call".to_string())?;
    Ok(Timing { rows, micros })
}

pub fn line(units: usize, which: usize, timing: &Timing) -> String {
    let (name, index, _) = READS[which];
    let Spread { median, min, max } = timing.micros;
    format!(
        "scaled units={units} read={name} index={index} rows={} median_us={median:.1} min_us={min:.1} \
         max_us={max:.1}",
        timing.rows
    )
}

/// `size` uses `dir/units-<units>-<process id>` for the store, fills the store, times the reads of `READS`
/// in order and removes that directory.
fn size(dir: &Path, units: usize, reads: usize) -> Result<Vec<String>, String> {
    let place = dir.join(format!("units-{units}-{}", std::process::id()));
    let clock = Arc::new(|| at(AT));
    let store = SqliteStore::create(&place, clock)
        .map_err(|error| format!("scaled: creating the store at {}: {error}", place.display()))?;
    let timed = fill(&store, units).and_then(|named| {
        let each = (0..READS.len()).map(|which| {
            let timing = time(&store, &named, which, reads)?;
            Ok(line(units, which, &timing))
        });
        each.collect::<Result<Vec<_>, String>>()
    });
    drop(store);
    let removed = std::fs::remove_dir_all(&place)
        .map_err(|error| format!("scaled: removing {}: {error}", place.display()));
    let lines = timed?;
    removed?;
    Ok(lines)
}

/// `main` returns 2 if `plan` rejects the arguments, 1 if directory creation or any `size` call fails, and 0
/// on success. It prints the lines of a size to standard output when that size ends.
pub fn main(args: &[String]) -> u8 {
    let plan = match plan(args) {
        Ok(plan) => plan,
        Err(refusal) => {
            eprintln!("{refusal}");
            return 2;
        }
    };
    if let Err(error) = std::fs::create_dir_all(&plan.dir) {
        eprintln!("scaled: making {}: {error}", plan.dir.display());
        return 1;
    }
    for &units in &plan.units {
        match size(&plan.dir, units, plan.reads) {
            Ok(lines) => lines.iter().for_each(|line| println!("{line}")),
            Err(failure) => {
                eprintln!("{failure}");
                return 1;
            }
        }
    }
    0
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use tod_core::ports::record_store::{InMemoryRecordStore, RecordKind, RecordStore};

    use super::{Plan, READS, Spread, Timing, UNITS, USAGE, fill, line, plan, read, size, time};

    fn words(line: &str) -> Vec<String> {
        line.split_whitespace().map(str::to_string).collect()
    }

    #[test]
    fn a_command_line_gives_its_plan() {
        let bare = Plan {
            units: UNITS.to_vec(),
            reads: 201,
            dir: PathBuf::from("target/scaled"),
        };
        assert_eq!(plan(&[]), Ok(bare));
        let given = Plan {
            units: vec![3, 30],
            reads: 7,
            dir: PathBuf::from("elsewhere"),
        };
        let line = "--units 3,30 --reads 7 --dir elsewhere";
        assert_eq!(plan(&words(line)), Ok(given));
    }

    #[test]
    fn a_refused_command_line_gives_the_usage() {
        for line in [
            "--units",
            "--units 3,x",
            "--units 3,",
            "--reads 0",
            "--reads many",
            "--dir",
            "--sizes 3",
            "3",
        ] {
            assert_eq!(plan(&words(line)), Err(USAGE.to_string()), "{line}");
        }
    }

    #[test]
    fn each_read_gives_the_current_state_s_rows_whatever_the_history() {
        for units in [0, 1, 8, 9, 20] {
            let store = InMemoryRecordStore::new();
            let named = fill(&store, units).expect("the store fills");
            let tasks = store.scan(RecordKind::Task).expect("a scan");
            assert_eq!(
                tasks.len(),
                units + 1,
                "one task a unit and the current one"
            );
            let waits = store.scan(RecordKind::Wait).expect("a scan");
            assert_eq!(waits.len(), 2 * (units + 1), "two waits a unit");
            for (which, (name, _, rows)) in READS.iter().enumerate() {
                assert_eq!(
                    read(&store, &named, which),
                    Ok(*rows),
                    "{name} after {units} units"
                );
            }
        }
    }

    #[test]
    fn a_read_that_gives_other_rows_ends_its_timing() {
        let (filled, empty) = (InMemoryRecordStore::new(), InMemoryRecordStore::new());
        let named = fill(&filled, 2).expect("the store fills");
        let timing = time(&filled, &named, 4, 3).expect("three timed calls");
        assert_eq!(timing.rows, 2);
        let Spread { median, min, max } = timing.micros;
        assert!(0.0 <= min && min <= median && median <= max, "{timing:?}");
        assert_eq!(
            time(&empty, &named, 4, 3),
            Err("scaled: records_with_operation_task gave 0 rows for 2".to_string())
        );
        assert_eq!(
            time(&filled, &named, 4, 0),
            Err("scaled: no timed call".to_string())
        );
    }

    #[test]
    fn a_line_names_the_size_the_read_its_index_and_its_times() {
        let micros = Spread {
            median: 10.26,
            min: 9.0,
            max: 1234.5,
        };
        assert_eq!(
            line(480, 0, &Timing { rows: 1, micros }),
            "scaled units=480 read=event_by_delivery index=record_delivery rows=1 median_us=10.3 min_us=9.0 \
             max_us=1234.5"
        );
    }

    #[test]
    fn every_index_of_the_layout_has_its_read() {
        let layout = include_str!("../../tod-store-sqlite/src/layout.rs");
        let mut created: Vec<&str> = layout
            .lines()
            .filter_map(|line| line.strip_prefix("CREATE INDEX "))
            .filter_map(|rest| rest.split(' ').next())
            .collect();
        let mut read: Vec<&str> = READS.iter().map(|(_, index, _)| *index).collect();
        created.sort_unstable();
        read.sort_unstable();
        assert_eq!(read, created);
        assert_eq!(read.len(), 12);
    }

    #[test]
    fn a_size_times_the_sqlite_store_and_removes_its_directory() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("a time past the epoch")
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("scaled-{}-{nanos}", std::process::id()));
        std::fs::create_dir(&dir).expect("make the directory");
        let lines = size(&dir, 2, 3).expect("the size runs");
        assert_eq!(lines.len(), READS.len());
        for (line, (name, index, rows)) in lines.iter().zip(READS) {
            let head = format!("scaled units=2 read={name} index={index} rows={rows} median_us=");
            assert!(line.starts_with(&head), "{line}");
        }
        let left = std::fs::read_dir(&dir).expect("list the directory").count();
        assert_eq!(left, 0, "the store's directory is removed");
        std::fs::remove_dir(&dir).expect("remove the directory");
    }
}
