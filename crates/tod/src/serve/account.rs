//! `docs/decisions/626-the-word-check-accounts-for-a-sender-s-record-of-its-deliver.md` defines how `check` accounts for
//! a sender's record.

use std::collections::{BTreeSet, HashMap};
use std::fs::File;
use std::io::{self, BufRead, BufReader, ErrorKind, Read};
use std::path::Path;

use serde::de::IgnoredAny;
use serde::{Deserialize, Deserializer};
use tod_core::ports::record_store::{Record, RecordKind as Kind};
use tod_core::records::{
    DeliveryId, DeliveryKey, Event, EventId, EventKind, OperationState, ScopeId, SourceId, TaskId,
    TaskState,
};
use tod_core::verbs::RESTART_BOUND;
use tod_store_sqlite::Value::{self, Blob, Integer};
use tod_store_sqlite::{DELIVERY_COLUMN, KEY_COLUMN, NotJudged, read_first_values};

use super::across::{Found, Open, SPOOLED, kind_of, reason, record_of};
use super::layout::SPOOL;
use crate::stores;
use crate::triage::envelope::object;
use crate::triage::route::Source;

const LINE_BYTES: usize = 4_096;
const LINES: usize = 1 << 20;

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

impl Class {
    const NAMES: [&str; 9] = [
        "absent",
        "spooled",
        "unbound",
        "open",
        "halted",
        "published",
        "cancelled",
        "other",
        "done",
    ];
}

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
    #[serde(default, deserialize_with = "given")]
    project: Option<IgnoredAny>,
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

/// `kind` is `Some(None)` when `feed.<feed>` is an invalid `EventKind`.
struct Line {
    keys: [usize; 2],
    hash: Option<[u8; 32]>,
    kind: Option<Option<EventKind>>,
}

impl Line {
    fn takes(&self, kind: &[u8]) -> bool {
        self.kind.as_ref().is_none_or(|own| {
            own.as_ref()
                .is_some_and(|own| own.as_str().as_bytes() == kind)
        })
    }
}

struct Stored {
    id: EventId,
    task: Option<TaskId>,
    hash: [u8; 32],
    kind: EventKind,
}

#[derive(Default)]
struct Find {
    event: Option<Box<Stored>>,
    spooled_kinds: BTreeSet<Vec<u8>>,
}

#[derive(Default)]
struct Work {
    state: Option<TaskState>,
    at_bound: bool,
    confirmed: bool,
    named: bool,
}

#[derive(Default)]
pub struct Account {
    lines: Vec<Line>,
    keys: HashMap<Vec<u8>, usize>,
    finds: Vec<Find>,
    tasks: HashMap<TaskId, Work>,
    paused: bool,
    undecoded: bool,
}

pub struct Accounted {
    pub rows: String,
    pub counts: String,
}

impl Account {
    pub fn of(record: &Path) -> Result<Self, String> {
        let unread = |error: io::Error| reason(error.into());
        let mut record = BufReader::new(File::open(record).map_err(unread)?);
        let (mut account, mut text) = (Self::default(), Vec::new());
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
        let posted = object::<Posted>(text).filter(|posted| posted.project.is_none());
        let Posted { id, feed, hash, .. } = posted.ok_or("form")?;
        let id = DeliveryKey::new(&id).map_err(|_| "id")?;
        let hash = hash.map(|hash| digest(&hash).ok_or("hash")).transpose()?;
        let kind = feed.map(|feed| EventKind::new(&format!("feed.{feed}")).ok());
        let keys = [Source::Held, Source::Triage].map(|source| {
            let next = self.keys.len();
            let key = DeliveryId::new(source.id(), id.clone()).to_bytes();
            *self.keys.entry(key).or_insert(next)
        });
        self.lines.push(Line { keys, hash, kind });
        Ok(())
    }

    pub fn row(&mut self, values: &[Value<'_>]) {
        let read = [Kind::Event, Kind::Task, Kind::Operation, Kind::Scope];
        let Some(kind) = kind_of(values, &read) else {
            return;
        };
        let named = match values.get(DELIVERY_COLUMN) {
            Some(Blob(delivery)) => self.keys.get(*delivery).copied(),
            _ => None,
        };
        let passed_over = match kind {
            Kind::Event => named.is_none(),
            Kind::Scope => values.get(KEY_COLUMN) != Some(&Blob(&ScopeId::STORE.to_bytes())),
            _ => false,
        };
        if passed_over {
            return;
        }
        match (record_of(kind, values), named) {
            (Ok(Record::Event(event)), Some(at)) => self.event(at, event),
            (Ok(Record::Task(task)), _) => {
                let work = self.tasks.entry(task.id).or_default();
                work.state = Some(task.state);
                work.at_bound = task.grants_since_step >= RESTART_BOUND;
            }
            (Ok(Record::Operation(operation)), _) => {
                let confirmed = operation.state == OperationState::Confirmed;
                self.tasks.entry(operation.task).or_default().confirmed |= confirmed;
            }
            (Ok(Record::Scope(scope)), _) => self.paused = scope.paused_at.is_some(),
            _ => self.undecoded = true,
        }
    }

    fn event(&mut self, at: usize, event: Event) {
        if let Some(task) = event.task {
            self.tasks.entry(task).or_default().named = true;
        }
        let least = &mut self.finds[at].event;
        if least.as_ref().is_none_or(|least| event.id < least.id) {
            *least = Some(Box::new(Stored {
                id: event.id,
                task: event.task,
                hash: *event.payload_hash.as_bytes(),
                kind: event.kind,
            }));
        }
    }

    pub fn read(mut self, data: &Path, found: &Found, open: Open<'_>) -> Result<Accounted, String> {
        if self.undecoded {
            return Err("a stored body".to_owned());
        }
        let absent = |work: &Work| work.named && work.state.is_none();
        if self.tasks.values().any(absent) {
            return Err("a stored task".to_owned());
        }
        if found.serves {
            let main = data.join(SPOOL).join(tod_intake_spool::FILE_NAME);
            let read = self.spooled(&main, open);
            read.map_err(|why| format!("spool: {}", reason(why)))?;
        }
        let (mut rows, mut counted) = (String::new(), [0_u64; Class::NAMES.len()]);
        for (at, line) in self.lines.iter().enumerate() {
            let class = least_far(line.keys.map(|key| self.class(line, &self.finds[key])));
            counted[class as usize] += 1;
            if class != Class::Done {
                let name = Class::NAMES[class as usize];
                rows += &format!("line={} class={name}\n", at + 1);
            }
        }
        let hashed = self.lines.iter().filter(|line| line.hash.is_some()).count();
        let mut counts = format!("ids={} hashed={hashed}", self.lines.len());
        for (name, count) in Class::NAMES.iter().zip(counted) {
            counts += &format!(" {name}={count}");
        }
        Ok(Accounted { rows, counts })
    }

    fn spooled(&mut self, main: &Path, open: Open<'_>) -> Result<(), NotJudged> {
        let file = open(main)?.ok_or(NotJudged::Read(ErrorKind::NotFound))?;
        let log = open(&stores::beside(main, "-wal"))?;
        let mut each = |row: &[Value<'_>]| {
            let [Blob(source), Integer(_), Blob(key), Blob(kind)] = row else {
                return false;
            };
            let named = delivery(source, key).and_then(|key| self.keys.get(&key));
            if let Some(at) = named {
                self.finds[*at].spooled_kinds.insert(kind.to_vec());
            }
            true
        };
        read_first_values(&file, log.as_ref(), SPOOLED, "delivery", &mut each)
    }

    fn class(&self, line: &Line, find: &Find) -> Class {
        let Some(event) = &find.event else {
            let mut kinds = find.spooled_kinds.iter();
            return match kinds.any(|kind| line.takes(kind)) {
                true => Class::Spooled,
                false if find.spooled_kinds.is_empty() => Class::Absent,
                false => Class::Other,
            };
        };
        let hashed = line.hash.is_none_or(|hash| hash == event.hash);
        if !hashed || !line.takes(event.kind.as_str().as_bytes()) {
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
    use super::least_far;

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
