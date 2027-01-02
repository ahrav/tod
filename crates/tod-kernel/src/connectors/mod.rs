//! `docs/decisions/449-the-host-s-list-holds-each-connector-s-declaration-and-one-h.md` specifies the source read
//! and its checks. `docs/decisions/449-a-kept-read-is-a-note-that-cites-its-connection-over-a-store.md` specifies the
//! kept note, its id and its stored form.
//! `docs/decisions/450-a-question-answers-from-a-task-s-kept-reads-under-current-ac.md` specifies the question, the
//! reuse rule and the statement entry.
//! `docs/decisions/476-a-source-read-judges-its-lease-once-more-behind-the-connecto.md` specifies the lease check after
//! the connector call.

use std::collections::BTreeMap;
use std::collections::btree_map::Entry;
use std::fmt;

use tod_core::ports::connector::Window;
use tod_core::ports::connector::{Cover, Freshness, Read, Revision};
use tod_core::ports::record_store::{Expect, Record, Transaction};
use tod_core::records::{ConnectionId, ConnectionState, Key, Locator, Note, NoteId, Task, TaskId};
use tod_core::records::{CorrelationId, Cost, RunId, Timestamp, TraceId, TraceKind};
use tod_core::retention::{HeldAnswer, Registered, Retention, Use, Withheld};
use tod_core::trace::{TraceContext, TracePayload};
use tod_core::verbs::Lease;

use crate::entries::{asked, derive};
use crate::trace::kind_only;
use crate::{DenialKind, Kernel, KernelError, commit_error, unavailable};

const KEPT_READ: &str = "kept-read";

const POSITIONS: u8 = 8;

const VERSION_LINE: &str = "tod kept read v1";

const REUSE: &str = "reuse";

const STATEMENT_LINE: &str = "tod reuse v1";

#[derive(Debug, Default)]
pub struct Connectors(BTreeMap<ConnectionId, Registered>);

impl Connectors {
    /// `register` inserts `registered` and returns `true` when `id` is vacant; otherwise it preserves the existing
    /// entry and returns `false`.
    #[must_use]
    pub fn register(&mut self, id: ConnectionId, registered: Registered) -> bool {
        let Entry::Vacant(entry) = self.0.entry(id) else {
            return false;
        };
        entry.insert(registered);
        true
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostRefusal {
    /// `Kernel::read` denied read access to the connection's row.
    Gate,
    /// `admitted_entry` requires `ConnectionState::Admitted` before it looks up the registration.
    State,
    /// The connection's id is vacant in `Connectors`.
    Unlisted,
}

#[derive(Debug)]
pub enum Reading {
    /// A check of the host ended the read before the connector call.
    Refused(HostRefusal),
    Answered {
        held: HeldAnswer,
        kept: Option<NoteId>,
        /// For `Whole(Unstated)`, `withheld` holds the error from `held.bytes(Use::Keep)`. For every other cover
        /// `withheld` is `None`.
        withheld: Option<Withheld>,
    },
    Reused(Kept),
}

impl Reading {
    /// A reused answer supplies the bytes from the task's blob.
    #[must_use]
    pub fn turn_bytes(&self) -> Option<Result<&[u8], Withheld>> {
        match self {
            Self::Refused(_) => None,
            Self::Answered { held, .. } => held.bytes(Use::Turn),
            Self::Reused(kept) => Some(Ok(&kept.bytes)),
        }
    }

    #[must_use]
    pub const fn resource(&self) -> Option<&Locator> {
        match self {
            Self::Refused(_) => None,
            Self::Answered { held, .. } => Some(held.reference()),
            Self::Reused(kept) => Some(&kept.reference),
        }
    }
}

/// The debug text of `Kept` shows its note's id and the count of its bytes.
pub struct Kept {
    pub note: NoteId,
    pub reference: Locator,
    pub observed: Timestamp,
    pub window: Option<Window>,
    pub revision: Option<Revision>,
    bytes: Vec<u8>,
}

impl fmt::Debug for Kept {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut text = f.debug_struct("Kept");
        let length = self.bytes.len();
        text.field("note", &self.note).field("length", &length);
        text.finish_non_exhaustive()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Need {
    pub connection: ConnectionId,
    pub read: Read,
    /// The usable window of a kept answer `kept` ends at the earlier of `kept.window`'s end and
    /// `kept.observed.as_millis().saturating_sub(allowance_ms)`.
    pub allowance_ms: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reuse {
    Fresh,
    /// `Reuse::Shared` enables sharing only when `Registered::retention` returns `Retention::Durable`.
    Shared,
}

#[derive(Debug)]
pub struct Consulted {
    pub readings: Vec<Reading>,
    pub statement: TraceId,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Unchecked {
    Part,
    Stale,
    Denied,
    Unavailable,
    Refused,
    Withheld,
    Window,
}

#[derive(Default)]
struct Consult {
    readings: Vec<(Option<Timestamp>, Reading)>,
    newest: Option<(NoteId, Revision)>,
    reused: Vec<(NoteId, Option<Window>)>,
    read: Vec<(Option<NoteId>, Option<Window>)>,
    changed: Option<NoteId>,
    unchecked: Vec<Unchecked>,
}

impl Consult {
    fn reuse(&mut self, walked: Vec<Kept>, need: &Need) -> Vec<Option<Window>> {
        let newest = walked.last();
        self.newest = newest.and_then(|kept| Some((kept.note, kept.revision.clone()?)));
        let (taken, missing) = cover(need.read.window, need.allowance_ms, &walked);
        let pairs = taken.into_iter().zip(walked);
        for (parts, kept) in pairs.filter(|(parts, _)| !parts.is_empty()) {
            self.reused.extend(parts.iter().map(|p| (kept.note, *p)));
            self.readings.push((start(parts[0]), Reading::Reused(kept)));
        }
        self.reused.sort_by_key(|(_, part)| start(*part));
        missing
    }

    fn call(&mut self, reading: Reading, part: Option<Window>) -> Result<(), KernelError> {
        match &reading {
            Reading::Answered { held, kept, .. } => {
                let words = words(held, part);
                if let Some((note, revision)) = &self.newest
                    && !words.contains(&Unchecked::Stale)
                    && held.revision().is_some_and(|stated| stated != revision)
                {
                    self.changed = Some(*note);
                }
                self.read.push((*kept, part));
                self.unchecked.extend(words);
            }
            Reading::Refused(_) => self.unchecked.push(Unchecked::Refused),
            Reading::Reused(_) => return Err(KernelError::Unavailable),
        }
        self.readings.push((start(part), reading));
        Ok(())
    }

    fn finish(mut self, connection: &ConnectionId) -> (Vec<Reading>, Vec<u8>) {
        let name = connection.as_str();
        let mut text = format!("{STATEMENT_LINE}\n");
        for (note, part) in self.reused {
            text += &format!("reused {name} {note} {}\n", bounds(part));
        }
        for (kept, part) in self.read {
            let note = kept.map_or_else(|| String::from("-"), |note| note.to_string());
            text += &format!("read {name} {note} {}\n", bounds(part));
        }
        if let Some(note) = self.changed {
            text += &format!("changed {name} {note}\n");
        }
        for unchecked in self.unchecked {
            let word = match unchecked {
                Unchecked::Part => "part",
                Unchecked::Stale => "stale",
                Unchecked::Denied => "denied",
                Unchecked::Unavailable => "unavailable",
                Unchecked::Refused => "refused",
                Unchecked::Withheld => "withheld",
                Unchecked::Window => "window",
            };
            text += &format!("unchecked {name} {word}\n");
        }
        self.readings.sort_by_key(|(from, _)| *from);
        let readings = self.readings.into_iter().map(|(_, reading)| reading);
        (readings.collect(), text.into_bytes())
    }
}

impl Kernel {
    /// # Errors
    ///
    /// If `task.exposed` is false, `consult_connector` returns `Err(KernelError::Unavailable)` before
    /// `admitted_entry`. Blob validation reports `TraceError::MissingPart(index)` for an absent blob and
    /// `TraceError::PartMismatch(index)` for a hash mismatch. `walk_kept` returns `Err(KernelError::Unavailable)`
    /// for a served note whose `sources` differ from `cited` or whose `compartment` differs from
    /// `task.compartment`.
    pub fn consult_connector(
        &self,
        connectors: &Connectors,
        lease: &Lease,
        run: RunId,
        need: &Need,
        reuse: Reuse,
    ) -> Result<Consulted, KernelError> {
        let (task, _) = self.running(lease)?;
        if !task.exposed {
            return Err(KernelError::Unavailable);
        }
        let mut consult = Consult::default();
        match self.admitted_entry(connectors, task.id, &need.connection)? {
            Err(refusal) => consult.call(Reading::Refused(refusal), None)?,
            Ok(registered) => {
                let shared = reuse == Reuse::Shared && registered.retention() == Retention::Durable;
                let walked = shared.then(|| self.walk_kept(&task, need)).transpose()?;
                let missing = consult.reuse(walked.unwrap_or_default(), need);
                for part in missing {
                    let mut read = need.read.clone();
                    read.window = part;
                    let reading =
                        self.read_connector(connectors, lease, run, &need.connection, &read)?;
                    consult.call(reading, part)?;
                }
            }
        }
        let (readings, payload) = consult.finish(&need.connection);
        let zero = Cost::from_billionths(0);
        let context = TraceContext::new(task.id, run, zero, task.scope, task.compartment);
        let kind = TraceKind::new(REUSE).expect("`reuse` is a valid kind label");
        let statement = self.record_trace(&context, kind, TracePayload::Bytes(payload))?;
        Ok(Consulted {
            readings,
            statement,
        })
    }

    fn walk_kept(&self, task: &Task, need: &Need) -> Result<Vec<Kept>, KernelError> {
        let mut walked = Vec::new();
        let cited = [Key::Connection(need.connection.clone())];
        for position in 0..POSITIONS {
            let id = kept_note_id(task.id, &need.connection, &need.read.resource, position);
            let note = match self.read(task.id, &Key::Note(id)) {
                Ok(Record::Note(n)) if n.sources == cited && n.compartment == task.compartment => n,
                Ok(_) => return Err(KernelError::Unavailable),
                Err(KernelError::Denied(DenialKind::Read)) => break,
                Err(error) => return Err(error),
            };
            let blob = self.verified_blob(note.compartment, usize::from(position), note.body);
            let kept = kept_answer(id, blob.map_err(kind_only)?);
            walked.extend(kept.filter(|kept| kept.reference == need.read.resource));
        }
        Ok(walked)
    }

    /// If `admitted_entry` returns a refusal, `read_connector` returns `Ok(Reading::Refused(refusal))` before
    /// calling the connector.
    ///
    /// # Errors
    ///
    /// If `task.exposed` is false, `read_connector` returns `Err(KernelError::Unavailable)` before `admitted_entry`.
    /// `commit_error` maps `Fenced` to `LeaseLost` and `Conflict` to `Contended`. After `record_asked`, `read_connector`
    /// returns `Err(KernelError::Unavailable)` if `held.exposed` is false and `Err(KernelError::Contended)` if
    /// `held.scope` or `held.compartment` differs from the value in `task`.
    pub fn read_connector(
        &self,
        connectors: &Connectors,
        lease: &Lease,
        run: RunId,
        connection: &ConnectionId,
        read: &Read,
    ) -> Result<Reading, KernelError> {
        let (task, _) = self.running(lease)?;
        if !task.exposed {
            return Err(KernelError::Unavailable);
        }
        let admitted = || self.admitted_entry(connectors, task.id, connection);
        if let Err(refusal) = admitted()? {
            return Ok(Reading::Refused(refusal));
        }
        let request = self.mint(CorrelationId::mint)?;
        let mut entry = asked(&task, run, ("source-read", request), self.now()?);
        entry.inputs = vec![Key::Connection(connection.clone())];
        self.record_asked(Some(lease), &[], entry)?;
        let (held, _) = self.running(lease)?;
        if !held.exposed {
            return Err(KernelError::Unavailable);
        }
        if (held.scope, held.compartment) != (task.scope, task.compartment) {
            return Err(KernelError::Contended);
        }
        let registered = match admitted()? {
            Ok(registered) => registered,
            Err(refusal) => return Ok(Reading::Refused(refusal)),
        };
        let held = registered.read(read);
        self.running(lease)?;
        let (kept, withheld) = self.keep(lease, &task, connection, read, &held)?;
        Ok(Reading::Answered {
            held,
            kept,
            withheld,
        })
    }

    /// If `Kernel::read` returns another record kind for the connection key, `admitted_entry` returns
    /// `Err(KernelError::Unavailable)`.
    fn admitted_entry<'a>(
        &self,
        connectors: &'a Connectors,
        task: TaskId,
        connection: &ConnectionId,
    ) -> Result<Result<&'a Registered, HostRefusal>, KernelError> {
        let row = match self.read(task, &Key::Connection(connection.clone())) {
            Ok(Record::Connection(row)) => row,
            Ok(_) => return Err(KernelError::Unavailable),
            Err(KernelError::Denied(DenialKind::Read)) => return Ok(Err(HostRefusal::Gate)),
            Err(error) => return Err(error),
        };
        if row.state != ConnectionState::Admitted {
            return Ok(Err(HostRefusal::State));
        }
        Ok(connectors.0.get(connection).ok_or(HostRefusal::Unlisted))
    }

    fn keep(
        &self,
        lease: &Lease,
        task: &Task,
        connection: &ConnectionId,
        read: &Read,
        held: &HeldAnswer,
    ) -> Result<(Option<NoteId>, Option<Withheld>), KernelError> {
        if held.cover() != Cover::Whole(Freshness::Unstated) {
            return Ok((None, None));
        }
        let (content, withheld) = match held.bytes(Use::Keep) {
            Some(Ok(bytes)) => (Some(bytes), None),
            Some(Err(withheld)) if withheld.declaration == Retention::ReferenceOnly => {
                (None, Some(withheld))
            }
            Some(Err(withheld)) => return Ok((None, Some(withheld))),
            None => return Ok((None, None)),
        };
        let Some(window) = kept_window(read.window, held.window()) else {
            return Ok((None, withheld));
        };
        let Some(id) = self.free_position(task.id, connection, &read.resource)? else {
            return Ok((None, withheld));
        };
        let now = self.now()?;
        let (blobs, records) = (&self.ports.blob_store, &self.ports.record_store);
        let stored = stored_form(held, window, content);
        let body = blobs.put(task.compartment, &stored).map_err(unavailable)?;
        let mut note = Note::new(id, body, task.scope, task.compartment, now);
        note.sources = vec![Key::Connection(connection.clone())];
        let commit = Transaction::new()
            .fence(lease.task, lease.token)
            .put(Record::Note(note), Expect::Absent);
        records.commit(commit).map_err(commit_error)?;
        Ok((Some(id), withheld))
    }

    fn free_position(
        &self,
        task: TaskId,
        connection: &ConnectionId,
        resource: &Locator,
    ) -> Result<Option<NoteId>, KernelError> {
        for position in 0..POSITIONS {
            let id = kept_note_id(task, connection, resource, position);
            if self.load::<Note>(&Key::Note(id))?.is_none() {
                return Ok(Some(id));
            }
        }
        Ok(None)
    }
}

fn kept_note_id(
    task: TaskId,
    connection: &ConnectionId,
    resource: &Locator,
    position: u8,
) -> NoteId {
    let mut field = Vec::new();
    for part in [
        connection.as_str().as_bytes(),
        resource.as_str().as_bytes(),
        &[position],
    ] {
        field.extend_from_slice(&(part.len() as u64).to_le_bytes());
        field.extend_from_slice(part);
    }
    derive(NoteId::mint, KEPT_READ, task, &field)
}

/// `Some(None)` distinguishes two unspecified windows from a containment failure (`None`).
fn kept_window(asked: Option<Window>, stated: Option<Window>) -> Option<Option<Window>> {
    match (asked, stated) {
        (Some(asked), Some(stated)) if !asked.holds(&stated) => None,
        _ => Some(stated.or(asked)),
    }
}

fn stored_form(held: &HeldAnswer, window: Option<Window>, content: Option<&[u8]>) -> Vec<u8> {
    debug_assert_eq!(held.cover(), Cover::Whole(Freshness::Unstated));
    let form = content.map_or("notice", |_| "answer");
    let window = window.map_or_else(
        || String::from("none"),
        |window| format!("{} {}", window.from().as_millis(), window.to().as_millis()),
    );
    let sized = |text: &str| format!("{} {text}", text.len());
    let revision = held.revision().map(Revision::as_str);
    let revision = revision.map_or_else(|| String::from("none"), sized);
    let observed = held.observed().as_millis();
    let reference = sized(held.reference().as_str());
    let head = format!(
        "{VERSION_LINE}\n{form}\nobserved {observed}\nfreshness unstated\nwindow {window}\n\
         reference {reference}\nrevision {revision}\n"
    );
    [head.as_bytes(), content.unwrap_or_default()].concat()
}

/// The first vector groups covered parts by index in `walked`. Each group and the second vector hold their parts in
/// ascending order of start, and a part is `None` only where the question has no window.
type Taken = (Vec<Vec<Option<Window>>>, Vec<Option<Window>>);

fn cover(asked: Option<Window>, allowance_ms: u64, walked: &[Kept]) -> Taken {
    let mut taken = vec![Vec::new(); walked.len()];
    let Some(asked) = asked else {
        let Some(newest) = walked.iter().rposition(|kept| kept.window.is_none()) else {
            return (taken, vec![None]);
        };
        taken[newest].push(None);
        return (taken, Vec::new());
    };
    let mut free = vec![(asked.from().as_millis(), asked.to().as_millis())];
    for (index, kept) in walked.iter().enumerate().rev() {
        let Some(window) = kept.window else {
            continue;
        };
        let cut = kept.observed.as_millis().saturating_sub(allowance_ms);
        let usable = (window.from().as_millis(), cut.min(window.to().as_millis()));
        let mut left = Vec::new();
        for (from, to) in free {
            let (cut_from, cut_to) = (from.max(usable.0), to.min(usable.1));
            if let Some(part) = span(cut_from, cut_to) {
                taken[index].push(Some(part));
                let sides = [(from, cut_from), (cut_to, to)].into_iter();
                left.extend(sides.filter(|(from, to)| from < to));
            } else {
                left.push((from, to));
            }
        }
        free = left;
    }
    let missing = free.into_iter().filter_map(|(from, to)| span(from, to));
    (taken, missing.map(Some).collect())
}

fn span(from: u64, to: u64) -> Option<Window> {
    Window::new(Timestamp::from_millis(from), Timestamp::from_millis(to))
}

fn start(part: Option<Window>) -> Option<Timestamp> {
    part.map(|part| part.from())
}

fn bounds(part: Option<Window>) -> String {
    let millis = |part: Window| format!("{} {}", part.from().as_millis(), part.to().as_millis());
    part.map_or_else(|| String::from("- -"), millis)
}

#[deny(
    clippy::wildcard_enum_match_arm,
    clippy::match_wildcard_for_single_variants
)]
fn words(held: &HeldAnswer, asked: Option<Window>) -> Vec<Unchecked> {
    let mut words = match held.cover() {
        Cover::Whole(Freshness::Unstated) => vec![],
        Cover::Whole(Freshness::Behind) => vec![Unchecked::Stale],
        Cover::Part(Freshness::Unstated) => vec![Unchecked::Part],
        Cover::Part(Freshness::Behind) => vec![Unchecked::Part, Unchecked::Stale],
        Cover::Denied => vec![Unchecked::Denied],
        Cover::Unavailable => vec![Unchecked::Unavailable],
    };
    if matches!(held.bytes(Use::Turn), Some(Err(_))) {
        words.push(Unchecked::Withheld);
    }
    let outside = match held.cover() {
        Cover::Whole(_) => kept_window(asked, held.window()).is_none(),
        Cover::Part(_) | Cover::Denied | Cover::Unavailable => false,
    };
    if outside {
        words.push(Unchecked::Window);
    }
    words
}

fn kept_answer(note: NoteId, mut stored: Vec<u8>) -> Option<Kept> {
    let mut blob = Blob(&stored);
    (blob.line("")? == VERSION_LINE && blob.line("")? == "answer").then_some(())?;
    let observed = Timestamp::from_millis(blob.line("observed ")?.parse().ok()?);
    (blob.line("")? == "freshness unstated").then_some(())?;
    let window = blob.line("window ")?;
    let window = match window.split_once(' ') {
        Some((from, to)) => Some(span(from.parse().ok()?, to.parse().ok()?)?),
        None => (window == "none").then_some(None)?,
    };
    let reference = Locator::new(blob.sized("reference ")??).ok()?;
    let revision = blob.sized("revision ")?.map(Revision::new);
    stored.drain(..stored.len() - blob.0.len());
    Some(Kept {
        note,
        reference,
        observed,
        window,
        revision: revision.transpose().ok()?,
        bytes: stored,
    })
}

struct Blob<'a>(&'a [u8]);

impl<'a> Blob<'a> {
    fn line(&mut self, word: &str) -> Option<&'a str> {
        let end = self.0.iter().position(|byte| *byte == b'\n')?;
        let line = std::str::from_utf8(&self.0[..end]).ok()?;
        self.0 = &self.0[end + 1..];
        line.strip_prefix(word)
    }

    /// `sized` returns `Some(None)` for an absent value and `None` when it cannot parse the field.
    fn sized(&mut self, word: &str) -> Option<Option<&'a str>> {
        let rest = self.0.strip_prefix(word.as_bytes())?;
        if let Some(rest) = rest.strip_prefix(b"none\n") {
            self.0 = rest;
            return Some(None);
        }
        let space = rest.iter().position(|byte| *byte == b' ')?;
        let len: usize = std::str::from_utf8(&rest[..space]).ok()?.parse().ok()?;
        let text = rest.get(space + 1..)?.get(..len)?;
        self.0 = rest.get(space + 1 + len..)?.strip_prefix(b"\n")?;
        Some(Some(std::str::from_utf8(text).ok()?))
    }
}

#[cfg(test)]
mod tests {
    use tod_core::records::{ConnectionId, Locator, TaskId, Timestamp};

    use super::kept_note_id;
    use super::{Consult, Kept, Unchecked, cover, kept_answer, span};

    #[test]
    fn a_kept_note_id_has_a_known_answer() {
        let at = Timestamp::from_millis(1_800_000_000_000);
        let task = TaskId::mint(at, 0x7a5c).expect("a task id inside the range");
        let connection = ConnectionId::new("tracker").expect("a connection id");
        let resource = Locator::new("deploys\napi").expect("a resource");
        let id = kept_note_id(task, &connection, &resource, 3).to_string();
        assert_eq!(
            id, "01a3185c5000e181782e0a63196ba75a",
            "the kept-read id of {task}, tracker, the resource and position 3"
        );
    }

    #[test]
    fn a_statement_has_a_known_form() {
        let at = Timestamp::from_millis(1_800_000_000_000);
        let task = TaskId::mint(at, 0x7a5c).expect("a task id inside the range");
        let connection = ConnectionId::new("tracker").expect("a connection id");
        let resource = Locator::new("deploys\napi").expect("a resource");
        let kept = kept_note_id(task, &connection, &resource, 3);
        let read = kept_note_id(task, &connection, &resource, 4);
        let consult = Consult {
            reused: vec![(kept, span(34_200_000, 35_760_000))],
            read: vec![(Some(read), span(35_760_000, 36_360_000))],
            changed: Some(kept),
            ..Consult::default()
        };
        let telemetry = ConnectionId::new("telemetry").expect("a connection id");
        let (_, payload) = consult.finish(&telemetry);
        let want = "tod reuse v1\n\
            reused telemetry 01a3185c5000e181782e0a63196ba75a 34200000 35760000\n\
            read telemetry 01a3185c50003ba37adef1be371ab047 35760000 36360000\n\
            changed telemetry 01a3185c5000e181782e0a63196ba75a\n";
        let text = String::from_utf8(payload).expect("a statement is text");
        assert_eq!(text, want, "the statement of the literal example");
        let consult = Consult {
            changed: Some(kept),
            unchecked: vec![Unchecked::Part, Unchecked::Withheld],
            ..Consult::default()
        };
        let (_, payload) = consult.finish(&telemetry);
        let want = "tod reuse v1\n\
            changed telemetry 01a3185c5000e181782e0a63196ba75a\n\
            unchecked telemetry part\n\
            unchecked telemetry withheld\n";
        let text = String::from_utf8(payload).expect("a statement is text");
        assert_eq!(text, want, "changed stands ahead of the unchecked words");
    }

    #[test]
    fn a_kept_answer_prints_its_note_and_its_length_and_no_content() {
        let at = Timestamp::from_millis(1_800_000_000_000);
        let note = super::NoteId::mint(at, 1).expect("a note id inside the range");
        let kept = Kept {
            note,
            reference: Locator::new("deploys\napi").expect("a resource"),
            observed: at,
            window: None,
            revision: None,
            bytes: b"canary-41".to_vec(),
        };
        assert_eq!(
            format!("{kept:?}"),
            format!("Kept {{ note: {note:?}, length: 9, .. }}")
        );
    }

    #[test]
    fn a_cut_that_leaves_nothing_takes_no_part() {
        let at = Timestamp::from_millis(1_800_000_000_000);
        let task = TaskId::mint(at, 0x7a5c).expect("a task id inside the range");
        let connection = ConnectionId::new("tracker").expect("a connection id");
        let reference = Locator::new("deploys\napi").expect("a resource");
        let note = kept_note_id(task, &connection, &reference, 0);
        let kept = Kept {
            note,
            reference,
            observed: Timestamp::from_millis(150),
            window: span(100, 200),
            revision: None,
            bytes: Vec::new(),
        };
        let asked = span(100, 200);
        for allowance_ms in [50, 200] {
            let (taken, missing) = cover(asked, allowance_ms, std::slice::from_ref(&kept));
            let whole = (vec![Vec::new()], vec![asked]);
            assert_eq!(
                (taken, missing),
                whole,
                "a cut at or below the window's start leaves the whole question missing"
            );
        }
    }

    #[test]
    fn the_cover_takes_by_position_and_keeps_a_window_apart_from_none() {
        let at = Timestamp::from_millis(1_800_000_000_000);
        let task = TaskId::mint(at, 0x7a5c).expect("a task id inside the range");
        let connection = ConnectionId::new("tracker").expect("a connection id");
        let reference = Locator::new("deploys\napi").expect("a resource");
        let kept = |window| Kept {
            note: kept_note_id(task, &connection, &reference, 0),
            reference: reference.clone(),
            observed: Timestamp::from_millis(300),
            window,
            revision: None,
            bytes: Vec::new(),
        };
        let walked = [kept(span(100, 200)), kept(span(150, 250))];
        let overlap = (vec![vec![span(100, 150)], vec![span(150, 250)]], Vec::new());
        assert_eq!(
            cover(span(100, 250), 0, &walked),
            overlap,
            "the higher position takes the part that two kept windows hold"
        );
        let inside = (
            vec![vec![span(100, 200)]],
            vec![span(50, 100), span(200, 300)],
        );
        assert_eq!(
            cover(span(50, 300), 0, &walked[..1]),
            inside,
            "the two missing parts around a kept window stand in ascending order"
        );
        let walked = [kept(None), kept(None), kept(span(100, 200))];
        let unwindowed = (vec![Vec::new(), vec![None], Vec::new()], Vec::new());
        assert_eq!(
            cover(None, 50, &walked),
            unwindowed,
            "with no window the highest position that states none stands in"
        );
        assert_eq!(
            cover(None, 0, &walked[2..]),
            (vec![Vec::new()], vec![None]),
            "a kept window answers no question with no window"
        );
        assert_eq!(
            cover(span(100, 200), 0, &walked[..1]),
            (vec![Vec::new()], vec![span(100, 200)]),
            "a kept answer with no window holds no part of a windowed question"
        );
    }

    #[test]
    fn the_reader_takes_a_kept_answer_of_version_1_alone() {
        let at = Timestamp::from_millis(1_800_000_000_000);
        let task = TaskId::mint(at, 0x7a5c).expect("a task id inside the range");
        let connection = ConnectionId::new("tracker").expect("a connection id");
        let resource = Locator::new("deploys\napi").expect("a resource");
        let note = kept_note_id(task, &connection, &resource, 0);
        let form = |version: &str, word: &str, freshness: &str| {
            let head = format!(
                "{version}\n{word}\nobserved 300\nfreshness {freshness}\nwindow 100 200\n\
                 reference 11 deploys\napi\nrevision 5 api@2\ncontent"
            );
            head.into_bytes()
        };
        let kept = kept_answer(note, form("tod kept read v1", "answer", "unstated"));
        let kept = kept.expect("an answer of version 1 reads");
        let read = (kept.reference, kept.observed, kept.window, kept.bytes);
        let stored = (
            resource,
            Timestamp::from_millis(300),
            span(100, 200),
            b"content".to_vec(),
        );
        assert_eq!(
            read, stored,
            "the reader takes the stored values and the content"
        );
        let refused = [
            ("tod kept read v1", "notice", "unstated"),
            ("tod kept read v2", "answer", "unstated"),
            ("tod kept read v1", "answer", "behind"),
        ];
        for (version, word, freshness) in refused {
            let kept = kept_answer(note, form(version, word, freshness));
            assert!(
                kept.is_none(),
                "{version}, {word}, {freshness}: the reader refuses the blob"
            );
        }
    }
}
