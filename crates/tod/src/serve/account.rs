//! `docs/decisions/626-the-word-check-accounts-for-a-sender-s-record-of-its-deliver.md` defines how `check` accounts for
//! a sender's record.
//! `docs/decisions/653-the-word-check-reads-the-payloads-of-operations-and-trace-en.md` adds the reason
//! `a stored project`, and
//! `docs/decisions/707-the-word-check-accounts-for-a-sender-s-record-by-project.md` defines the member `project` of a
//! record's line and when `check` reports `a stored project` and `a project of the record`.

use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::fs::File;
use std::io::{self, BufRead, BufReader, ErrorKind, Read};
use std::path::Path;

use serde::{Deserialize, Deserializer};
use tod_core::ports::record_store::{DueIndex, Record, RecordKind as Kind};
use tod_core::records::{
    DeliveryId, DeliveryKey, Event, EventId, EventKind, Key, OperationState, ScopeId, SourceId,
    TaskId, TaskState,
};
use tod_core::verbs::RESTART_BOUND;
use tod_store_sqlite::Value::{self, Blob, Integer};
use tod_store_sqlite::{AT_RESTART_BOUND_COLUMN, CLAIMABLE_FROM_COLUMN, DELIVERY_COLUMN};
use tod_store_sqlite::{KEY_COLUMN, NotJudged, OPERATION_TASK_COLUMN, read_first_values};

use super::across::{Found, Open, SPOOLED, kind_of, reason, record_of};
use super::layout::SPOOL;
use super::projects::{self, Project};
use crate::stores;
use crate::triage::envelope::object;
use crate::triage::route::Source;

const LINE_BYTES: usize = 4_096;
const LINES: usize = 1 << 20;

/// `least_far` compares classes by declaration order. `NAMES` follows that order.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
enum Class {
    Absent,
    Spooled,
    Unbound,
    Open,
    Halted,
    Published,
    Cancelled,
    Other,
    Done,
}

const NAMES: [(Class, &str); 9] = [
    (Class::Absent, "absent"),
    (Class::Spooled, "spooled"),
    (Class::Unbound, "unbound"),
    (Class::Open, "open"),
    (Class::Halted, "halted"),
    (Class::Published, "published"),
    (Class::Cancelled, "cancelled"),
    (Class::Other, "other"),
    (Class::Done, "done"),
];
const _: () = {
    let mut at = 0;
    while at < NAMES.len() {
        assert!(NAMES[at].0 as usize == at);
        at += 1;
    }
};

/// `Absent` marks a key lookup miss; `Other` marks a match that the line's criteria exclude.
fn least_far(keys: [Class; 2]) -> Class {
    let found = |class: &Class| !matches!(class, Class::Absent | Class::Other);
    let least = keys.into_iter().filter(found).min();
    least.unwrap_or(keys[0].max(keys[1]))
}

#[derive(Deserialize)]
struct Posted {
    id: String,
    #[serde(default, deserialize_with = "given")]
    feed: Option<String>,
    #[serde(default, deserialize_with = "given")]
    hash: Option<String>,
    /// `None`: the line has no member `project`. `Some(None)`: the member is null.
    #[serde(default, deserialize_with = "given")]
    project: Option<Option<String>>,
}

fn given<'de, D: Deserializer<'de>, T: Deserialize<'de>>(member: D) -> Result<Option<T>, D::Error> {
    T::deserialize(member).map(Some)
}

fn digest(text: &str) -> Option<[u8; 32]> {
    let digit = |byte: u8| matches!(byte, b'0'..=b'9' | b'a'..=b'f');
    if text.len() != 64 || !text.bytes().all(digit) {
        return None;
    }
    let mut digest = [0; 32];
    for (at, byte) in digest.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&text[2 * at..2 * at + 2], 16).ok()?;
    }
    Some(digest)
}

fn delivery(source: &[u8], key: &[u8]) -> Option<Vec<u8>> {
    let source = SourceId::new(std::str::from_utf8(source).ok()?).ok()?;
    let key = DeliveryKey::new(std::str::from_utf8(key).ok()?).ok()?;
    Some(DeliveryId::new(source, key).to_bytes())
}

/// `DeliveryId::to_bytes` prefixes each text with its varint length.
fn behind_length(bytes: &[u8]) -> Option<(usize, &[u8])> {
    match bytes {
        [len @ ..0x80, rest @ ..] => Some((usize::from(*len), rest)),
        [low, high, rest @ ..] => Some((usize::from(low & 0x7F) | usize::from(*high) << 7, rest)),
        _ => None,
    }
}

fn is_delivery(bytes: &[u8]) -> bool {
    let stated = || {
        let (len, rest) = behind_length(bytes)?;
        let (source, rest) = rest.split_at_checked(len)?;
        delivery(source, behind_length(rest)?.1)
    };
    stated().is_some_and(|stated| stated == bytes)
}

enum Feed {
    Unstated,
    Kind(EventKind),
    /// `feed.<feed>` is an invalid `EventKind`.
    NoKind,
}

struct Line {
    keys: [usize; 2],
    hash: Option<[u8; 32]>,
    feed: Feed,
}

struct StoredEvent {
    id: EventId,
    task: Option<TaskId>,
    hash: [u8; 32],
    kind: EventKind,
}

#[derive(Default)]
struct Find {
    event: Option<Box<StoredEvent>>,
    first_spooled: Option<Box<(i64, EventKind)>>,
}

#[derive(Default)]
struct Work {
    state: Option<TaskState>,
    at_bound: bool,
    confirmed: bool,
    unconfirmed: bool,
    named: bool,
}

pub struct Account {
    lines: Vec<Line>,
    project_unstated: bool,
    projects: HashSet<SourceId>,
    keys: HashMap<Vec<u8>, usize>,
    finds: Vec<Find>,
    tasks: HashMap<TaskId, Work>,
    paused: bool,
    undecoded: bool,
}

pub struct Accounted {
    pub rows: String,
    pub counts: String,
    pub all_done: bool,
}

fn blob<'a>(values: &[Value<'a>], column: usize) -> Option<&'a [u8]> {
    match values.get(column) {
        Some(Blob(bytes)) => Some(bytes),
        _ => None,
    }
}

pub(super) fn agrees(values: &[Value<'_>], record: &Record) -> bool {
    let stated = |column| blob(values, column);
    let indexed = match record {
        Record::Event(event) => stated(DELIVERY_COLUMN) == Some(&event.delivery_id.to_bytes()),
        Record::Operation(made) => stated(OPERATION_TASK_COLUMN) == Some(&made.task.to_bytes()),
        Record::Task(_) | Record::Scope(_) => {
            let due = |column: usize, index: DueIndex| {
                let at = index.time_of(record).map(|at| at.as_millis().to_be_bytes());
                let cell = values.get(column).copied().unwrap_or(Value::Null);
                cell == at.as_ref().map_or(Value::Null, |at| Blob(at))
            };
            due(CLAIMABLE_FROM_COLUMN, DueIndex::ClaimableFrom)
                && due(AT_RESTART_BOUND_COLUMN, DueIndex::AtRestartBound)
        }
        Record::SourceCursor(_) => true,
        _ => false,
    };
    indexed && stated(KEY_COLUMN) == Some(&record.key().to_bytes())
}

impl Account {
    pub fn of(record: &Path) -> Result<Self, String> {
        let unread = |error: io::Error| reason(error.into());
        let mut record = BufReader::new(File::open(record).map_err(unread)?);
        let mut account = Self {
            lines: Vec::new(),
            project_unstated: false,
            projects: HashSet::new(),
            keys: HashMap::new(),
            finds: Vec::new(),
            tasks: HashMap::new(),
            paused: false,
            undecoded: false,
        };
        let mut text = Vec::new();
        loop {
            text.clear();
            let mut line = record.by_ref().take(LINE_BYTES as u64 + 1);
            if line.read_until(b'\n', &mut text).map_err(unread)? == 0 {
                break;
            }
            text.pop_if(|byte| *byte == b'\n');
            let number = account.lines.len() + 1;
            let line = account.line(&text);
            line.map_err(|reason| format!("line {number}: {reason}"))?;
        }
        if account.lines.is_empty() {
            return Err("no line".to_owned());
        }
        account.finds.resize_with(account.keys.len(), Find::default);
        Ok(account)
    }

    fn line(&mut self, text: &[u8]) -> Result<(), &'static str> {
        if text.len() > LINE_BYTES {
            return Err("long");
        }
        if self.lines.len() == LINES {
            return Err("many");
        }
        let Posted {
            id,
            feed,
            hash,
            project,
        } = object::<Posted>(text).ok_or("form")?;
        let id = DeliveryKey::try_from(id).map_err(|_| "id")?;
        self.project_unstated |= project.is_none();
        let (source, held_key) = match project {
            None | Some(None) => (Source::Triage.id(), id.clone()),
            Some(Some(name)) if crate::triage::projects::named(&name) => {
                let source = projects::source(&name);
                self.projects.insert(source.clone());
                (source, Project::held_key_of(&name, &id))
            }
            Some(Some(_)) => return Err("project"),
        };
        let hash = hash.map(|hash| digest(&hash).ok_or("hash")).transpose()?;
        let feed = match feed.map(|feed| EventKind::try_from(format!("feed.{feed}"))) {
            None => Feed::Unstated,
            Some(Ok(kind)) => Feed::Kind(kind),
            Some(Err(_)) => Feed::NoKind,
        };
        let keys = [(Source::Held.id(), held_key), (source, id)].map(|(source, id)| {
            let next = self.keys.len();
            let key = DeliveryId::new(source, id).to_bytes();
            *self.keys.entry(key).or_insert(next)
        });
        self.lines.push(Line { keys, hash, feed });
        Ok(())
    }

    pub fn row(&mut self, values: &[Value<'_>]) {
        let Some(kind) = kind_of(values, &Kind::ALL) else {
            self.undecoded = true;
            return;
        };
        let stated = blob(values, DELIVERY_COLUMN).unwrap_or_default();
        let named = self.keys.get(stated).copied();
        let key = blob(values, KEY_COLUMN).unwrap_or_default();
        match kind {
            Kind::Event if named.is_none() => {
                self.undecoded |= !is_delivery(stated);
                return;
            }
            Kind::Scope if key != ScopeId::STORE.to_bytes() => {
                self.undecoded |= Key::from_bytes(kind, key).is_err();
                return;
            }
            Kind::Event | Kind::Task | Kind::Operation | Kind::Scope | Kind::SourceCursor => {}
            _ => return,
        }
        let record = record_of(kind, values).ok();
        match (record.filter(|record| agrees(values, record)), named) {
            (Some(Record::Event(event)), Some(at)) => self.event(at, event),
            (Some(Record::Task(task)), _) => {
                let work = self.tasks.entry(task.id).or_default();
                work.state = Some(task.state);
                work.at_bound = task.grants_since_step >= RESTART_BOUND;
            }
            (Some(Record::Operation(operation)), _) => {
                let confirmed = operation.state == OperationState::Confirmed;
                let work = self.tasks.entry(operation.task).or_default();
                work.confirmed |= confirmed;
                work.unconfirmed |= !confirmed;
            }
            (Some(Record::Scope(scope)), _) => self.paused = scope.paused_at.is_some(),
            (Some(Record::SourceCursor(_)), _) => {}
            _ => self.undecoded = true,
        }
    }

    fn event(&mut self, at: usize, event: Event) {
        if let Some(task) = event.task {
            self.tasks.entry(task).or_default().named = true;
        }
        let least = &mut self.finds[at].event;
        if least.as_ref().is_none_or(|least| event.id < least.id) {
            *least = Some(Box::new(StoredEvent {
                id: event.id,
                task: event.task,
                hash: *event.payload_hash.as_bytes(),
                kind: event.kind,
            }));
        }
    }

    pub fn read(mut self, data: &Path, found: &Found, open: Open<'_>) -> Result<Accounted, String> {
        if self.project_unstated && !found.projects.is_empty() {
            return Err("a stored project".to_owned());
        }
        if self.undecoded {
            return Err("a stored body".to_owned());
        }
        if !self.projects.is_subset(&found.projects) {
            return Err("a project of the record".to_owned());
        }
        let apart = |work: &Work| work.state == Some(TaskState::Done) && work.unconfirmed;
        let unjudged = |work: &Work| work.named && (work.state.is_none() || apart(work));
        if self.tasks.values().any(unjudged) {
            return Err("a stored task".to_owned());
        }
        if found.serves {
            let main = data.join(SPOOL).join(tod_intake_spool::FILE_NAME);
            let read = self.spooled(&main, open);
            read.map_err(|why| format!("spool: {}", reason(why)))?;
        }
        let (mut rows, mut counted) = (String::new(), [0; NAMES.len()]);
        for (at, line) in self.lines.iter().enumerate() {
            let class = least_far(line.keys.map(|key| self.class(line, &self.finds[key])));
            counted[class as usize] += 1;
            if class != Class::Done {
                let _ = writeln!(rows, "line={} class={}", at + 1, NAMES[class as usize].1);
            }
        }
        let hashed = self.lines.iter().filter(|line| line.hash.is_some()).count();
        let mut counts = format!("ids={} hashed={hashed}", self.lines.len());
        for ((_, name), count) in NAMES.iter().zip(counted) {
            counts += &format!(" {name}={count}");
        }
        let all_done = counted[Class::Done as usize] == self.lines.len();
        Ok(Accounted {
            rows,
            counts,
            all_done,
        })
    }

    fn spooled(&mut self, main: &Path, open: Open<'_>) -> Result<(), NotJudged> {
        let file = open(main)?.ok_or(NotJudged::Read(ErrorKind::NotFound))?;
        let log = open(&stores::beside(main, "-wal"))?;
        let mut each = |row: &[Value<'_>]| {
            let [Blob(source), Integer(position), Blob(key), Blob(kind)] = row else {
                return false;
            };
            let kind = std::str::from_utf8(kind).map(EventKind::new);
            let (Some(key), Ok(Ok(kind))) = (delivery(source, key), kind) else {
                return false;
            };
            if let Some(at) = self.keys.get(&key) {
                let first = &mut self.finds[*at].first_spooled;
                if first.as_ref().is_none_or(|first| *position < first.0) {
                    *first = Some(Box::new((*position, kind)));
                }
            }
            true
        };
        read_first_values(&file, log.as_ref(), SPOOLED, "delivery", &mut each)
    }

    fn class(&self, line: &Line, find: &Find) -> Class {
        let fed = |found: &EventKind| match &line.feed {
            Feed::Unstated => true,
            Feed::Kind(kind) => kind == found,
            Feed::NoKind => false,
        };
        let Some(event) = &find.event else {
            return match &find.first_spooled {
                None => Class::Absent,
                Some(first) if fed(&first.1) => Class::Spooled,
                Some(_) => Class::Other,
            };
        };
        if line.hash.is_some_and(|hash| hash != event.hash) || !fed(&event.kind) {
            return Class::Other;
        }
        let Some(task) = event.task else {
            return Class::Unbound;
        };
        let work = &self.tasks[&task];
        match work.state.expect("`read` ends at a named task with no row") {
            TaskState::Done => Class::Done,
            TaskState::Cancelled => Class::Cancelled,
            TaskState::Pending | TaskState::Running | TaskState::Waiting => {
                if self.paused || work.at_bound {
                    Class::Halted
                } else if work.confirmed {
                    Class::Published
                } else {
                    Class::Open
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Class::{self, Absent, Cancelled, Done, Halted, Open, Other, Published};
    use super::Class::{Spooled, Unbound};
    use super::{Blob, DeliveryId, DeliveryKey, KEY_COLUMN, Record, ScopeId, SourceId, TaskId};
    use super::{TaskState, Value, agrees, is_delivery, least_far};
    use tod_core::records::{CompartmentId, Serves, Spend, Task, Timestamp};

    #[test]
    fn a_delivery_column_reads_at_each_length_of_its_source() {
        for length in [1, 127, 128, 129, 255, SourceId::MAX_LEN] {
            let source = SourceId::new(&"s".repeat(length)).expect("a source");
            let key = DeliveryKey::new("k").expect("a key");
            let bytes = DeliveryId::new(source, key).to_bytes();
            let (short, long) = (&bytes[..bytes.len() - 1], [&bytes[..], b"k"].concat());
            assert!(is_delivery(&bytes), "{length}");
            assert!(!is_delivery(short), "{length}: one byte less");
            assert!(!is_delivery(&long), "{length}: one byte more");
        }
        for past in [&[5, b'm'][..], &[0x80, 0x02, b'm'], &[0x80]] {
            assert!(!is_delivery(past), "{past:?}: a length past the end");
        }
    }

    #[test]
    fn a_record_of_a_kind_that_the_account_passes_over_agrees_with_no_row() {
        let (own, now) = (ScopeId::STORE, Timestamp::from_millis(1));
        let id = TaskId::mint(now, 1).expect("an id");
        let mut task = Task::new(id, Serves::Goal, own, CompartmentId::of(own), now);
        task.state = TaskState::Done;
        let spend = Spend::new(own, CompartmentId::of(own), now);
        let records = [Record::Task(task), Record::Spend(spend)];
        let agreed = records.map(|record| {
            let key = record.key().to_bytes();
            let mut values = vec![Value::Null; 19];
            values[KEY_COLUMN] = Blob(&key);
            agrees(&values, &record)
        });
        assert_eq!(agreed, [true, false]);
    }

    #[test]
    fn a_line_takes_the_least_far_find_of_its_two_keys() {
        let path = [Spooled, Unbound, Open, Halted, Published, Cancelled, Done];
        let both = |one: Class, other: Class| {
            let class = least_far([one, other]);
            assert_eq!(least_far([other, one]), class, "{one:?} and {other:?}");
            class
        };
        for (at, find) in path.into_iter().enumerate() {
            assert_eq!(both(find, Absent), find, "a find beside nothing");
            assert_eq!(both(find, Other), find, "a find beside one left out");
            for further in &path[at..] {
                assert_eq!(both(find, *further), find, "two finds");
            }
        }
        assert_eq!(both(Other, Absent), Other, "a find left out beside nothing");
        assert_eq!(both(Other, Other), Other, "two finds left out");
        assert_eq!(both(Absent, Absent), Absent, "nothing");
    }
}
