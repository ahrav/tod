use std::collections::BTreeSet;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use tod_core::ports::blob_store::BlobStore;
use tod_core::ports::clock::{Clock, InMemoryClock};
use tod_core::ports::entropy::{Entropy, InMemoryEntropy};
use tod_core::ports::intake::Arrival;
use tod_core::ports::record_store::{Record, RecordKind, RecordStore};
use tod_core::predicates::{DestinationLog, HeldWrite, Snapshot, SourceLog};
use tod_core::records::{
    CompartmentId, ContentHash, DeliveryId, DeliveryKey, DestinationId, EventId, EventKind, Key,
    OperationId, Position, Receipt, SourceCursor, Timestamp, WorkerId,
};
use tod_destination_file::{Call, HookedDestination};
use tod_kernel::Kernel;
use tod_store_sqlite::HostClock;

use super::verdict::{Facts, Judge, Judged, Verdict, line};
use super::{DESTINATION, Drill, Recovery, cancel_wait, kill, stop_intake};
use crate::load;
use crate::serve::Stops;
use crate::serve::host::HostFns;
use crate::serve::layout::{Layout, SINK};
use crate::serve::setup::{self, Opened};
use crate::serve::stop::Stop;
use crate::serve::wire::{self, Fixed};
use crate::stores::{RECORDS, Scratch};

pub const START: Timestamp = Timestamp::from_millis(1_767_225_600_000);
pub(super) const KIND: &str = "drill";
pub(super) const TAKE: usize = 64;
/// `World::read` scans a record store whose file and log together hold at most this many bytes.
pub(super) const STORE_BUDGET: u64 = 8 << 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Missed;

impl<E: std::error::Error> From<E> for Missed {
    fn from(_: E) -> Self {
        Self
    }
}

pub struct World {
    #[cfg(test)]
    pub(super) inspect: Box<Inspect>,
    run: Scratch,
    dir: File,
    layout: Layout,
    pub(super) clock: Arc<InMemoryClock>,
    pub(super) kernel: Kernel,
    /// Field order releases `hook`'s `Arc` before `opened` drops its handles and lease. Any remaining strong
    /// reference keeps the `HookedDestination` alive.
    pub(super) hook: Arc<HookedDestination>,
    opened: Opened,
    pub(super) worker: WorkerId,
    pub(super) holder_send: Option<OperationId>,
    marked: bool,
    base: Position,
    appended: Vec<DeliveryKey>,
    compartment: CompartmentId,
}

#[cfg(test)]
type Inspect = dyn Fn(&mut [tod_core::ports::record_store::Versioned]);

impl World {
    pub fn build(dir: &Path, drill: Drill, id_seed: u64) -> Option<Self> {
        let run = Scratch::fresh(&load::private(dir).ok()?, drill.name()).ok()?;
        let dir = File::open(run.path()).ok()?;
        let clock = Arc::new(InMemoryClock::new(START));
        let read = clock.clone();
        let store_clock: HostClock = Arc::new(move || read.now());
        let entropy = Arc::new(InMemoryEntropy::new(id_seed));
        let publish = BTreeSet::from([DestinationId::new(DESTINATION).ok()?]);
        let stops: Stops = Arc::new(|_: Stop<'_>| {});
        let layout = Layout::new(run.path()).ok()?;
        let ids: (&dyn Clock, &dyn Entropy) = (&*clock, &*entropy);
        let opened = setup::set_up(
            &layout,
            &store_clock,
            &publish,
            ids,
            &stops,
            HostFns::system(),
        );
        let opened = opened.ok()?;
        let worker = WorkerId::mint(START, entropy.next_u128())?;
        let compartment = wire::registered(&opened, &publish).ok()?;
        let base = fresh_base(&opened)?;
        let mut ports = wire::service_ports(&opened, &Fixed::default(), clock.clone(), entropy);
        let hook = HookedDestination::over(Arc::clone(&opened.sink), Box::new(|_, _, _| {}));
        let hook = Arc::new(hook);
        ports.destination = hook.clone();
        Some(Self {
            #[cfg(test)]
            inspect: Box::new(|_| {}),
            run,
            dir,
            layout,
            clock,
            opened,
            kernel: Kernel::new(ports, worker),
            worker,
            hook,
            holder_send: None,
            marked: false,
            base,
            appended: Vec::new(),
            compartment,
        })
    }

    pub(super) fn root(&self) -> &Path {
        self.run.path()
    }

    fn marker(&self) -> PathBuf {
        self.run.path().join(kill::MARKER)
    }

    /// On Linux the marker's name resolves in the directory that the handle `dir` holds.
    pub(super) fn mark(&mut self) -> Result<(), Missed> {
        let held = format!("/proc/self/fd/{}/{}", self.dir.as_raw_fd(), kill::MARKER);
        let place = match cfg!(target_os = "linux") {
            true => PathBuf::from(held),
            false => self.marker(),
        };
        let made = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(place);
        self.marked |= made.is_ok();
        made.map(drop).map_err(|_| Missed)
    }

    pub(super) fn cursor(&self) -> Result<SourceCursor, Missed> {
        load::cursor(&*self.opened.records).map_err(|_| Missed)
    }

    pub(super) fn append(&mut self, arrival: &Arrival) -> Result<(), Missed> {
        self.opened.spool.append(&setup::source(), arrival)?;
        self.appended.push(arrival.key().clone());
        Ok(())
    }

    pub(super) fn stored(&self, judge: &Judge, sent: &Arrival) -> Result<Option<EventId>, Missed> {
        let delivery = DeliveryId::new(setup::source(), sent.key().clone());
        let last = judge.last().ok_or(Missed)?;
        let mut events = last.events().filter(|event| event.delivery_id == delivery);
        let (Some(event), None) = (events.next(), events.next()) else {
            return Ok(None);
        };
        let blobs = &self.opened.blobs;
        let bytes = blobs.get(self.compartment, &event.payload_hash)?;
        let registered = (self.compartment.scope(), self.compartment);
        let placed = (event.scope, event.compartment) == registered;
        Ok((placed && bytes.as_deref() == Some(sent.payload())).then_some(event.id))
    }

    /// `sink` returns text from the hook's descriptor only when the sink path identifies the same file.
    fn sink(&self) -> Result<String, Missed> {
        let (held, bytes) = self.hook.read()?;
        let named = fs::symlink_metadata(self.layout.data().join(SINK))?;
        if (named.dev(), named.ino()) != (held.dev(), held.ino()) {
            return Err(Missed);
        }
        Ok(String::from_utf8(bytes)?)
    }

    /// A stable record store, spool and sink let `snapshot` observe one consistent state across sequential reads.
    pub fn snapshot(&self) -> Result<Snapshot, Missed> {
        self.settled(&|| {}, &mut |_| {})
    }

    /// Each read calls `scanned` after scanning the record kinds and before reading the cursor, and `overrun`
    /// with the evidence of a stored cursor past the spool's last position.
    fn settled(
        &self,
        scanned: &dyn Fn(),
        overrun: &mut dyn FnMut(&Snapshot),
    ) -> Result<Snapshot, Missed> {
        let first = self.read(scanned, overrun)?;
        let again = self.read(scanned, overrun)?;
        (first == again).then_some(first).ok_or(Missed)
    }

    fn read(
        &self,
        scanned: &dyn Fn(),
        overrun: &mut dyn FnMut(&Snapshot),
    ) -> Result<Snapshot, Missed> {
        budgeted(self.layout.data())?;
        let records = &*self.opened.records;
        let at = records.now()?;
        let mut rows = Vec::new();
        for kind in RecordKind::ALL {
            rows.extend(records.scan(kind)?);
        }
        #[cfg(test)]
        (self.inspect)(&mut rows);
        scanned();
        let source = setup::source();
        let last = self.opened.spool.last(&source)?;
        let ordinal = |at: Position| match at.get().checked_sub(self.base.get()) {
            Some(n) if at > last => Ok(usize::try_from(n).unwrap_or(usize::MAX)),
            Some(n) => usize::try_from(n).map_err(|_| Missed),
            None if at == Position::START => Ok(0),
            _ => Err(Missed),
        };
        let mut cursors = rows.iter().filter_map(|row| match row.record() {
            Record::SourceCursor(cursor) => Some(cursor),
            _ => None,
        });
        let cursor = cursors.next().ok_or(Missed)?;
        if cursor.source != source || cursors.next().is_some() {
            return Err(Missed);
        }
        let stored = cursor.position;
        if stored > last {
            let log = SourceLog::new(source, self.appended.clone(), ordinal(stored)?, 0);
            overrun(&Snapshot::new(at, rows, [log], []));
            return Err(Missed);
        }
        let acked = self.opened.spool.acked(&source)?;
        if acked > last {
            return Err(Missed);
        }
        let (stored, acked) = (ordinal(stored)?, ordinal(acked)?);
        let log = SourceLog::new(source, self.appended.clone(), stored, acked);
        let writes = held_writes(&self.sink()?)?;
        let destination = DestinationId::new(DESTINATION).map_err(|_| Missed)?;
        let mut sends = Vec::from_iter(self.holder_send);
        sends.extend(self.hook.calls().into_iter().filter_map(|call| match call {
            Call::Deliver(operation) => Some(operation),
            Call::Lookup(_) | Call::Synced(_) => None,
        }));
        let sink = DestinationLog::new(destination, writes, sends);
        Ok(Snapshot::new(at, rows, [log], [sink]))
    }

    pub fn observe(&self, judge: &mut Judge) -> Result<(), Missed> {
        let snapshot = self.settled(&|| {}, &mut |evidence| judge.source_overrun(evidence));
        judge.unread = snapshot.is_err();
        judge.step(snapshot?);
        Ok(())
    }

    pub(super) fn finish(
        &self,
        drill: Drill,
        judge: &mut Judge,
        facts: &mut Facts,
        script: Result<(), Missed>,
    ) -> Option<Unread> {
        if script.is_err() {
            facts.missed = true;
            let witnessed = drill == Drill::KillAfterAccept && !facts.unseen;
            let unread = (judge.unread || !witnessed) && self.observe(judge).is_err();
            if unread || !witnessed {
                return (unread && witnessed).then_some(Unread);
            }
        }
        if drill != Drill::KillAfterAccept || !facts.unseen {
            judge.end(drill);
        }
        None
    }

    pub fn remove(self) -> bool {
        let marker = Vec::from_iter(self.marked.then(|| self.marker()));
        drop((self.kernel, self.hook, self.opened, self.dir));
        let unmarked = self.run.remove(&marker, &[]);
        unmarked.is_ok() && load::removed(&self.run, self.compartment).is_ok()
    }
}

pub(super) fn budgeted(data: &Path) -> Result<(), Missed> {
    let store = data.join(RECORDS);
    let log = store.join(format!("{}-wal", tod_store_sqlite::FILE_NAME));
    let store = store.join(tod_store_sqlite::FILE_NAME);
    if fs::metadata(store)?.len() + fs::metadata(log)?.len() > STORE_BUDGET {
        return Err(Missed);
    }
    Ok(())
}

fn held_writes(text: &str) -> Result<Vec<HeldWrite>, Missed> {
    let lines = text
        .split_inclusive('\n')
        .filter(|line| line.ends_with('\n'));
    let writes = lines.enumerate().map(|(n, line)| held_write(n + 1, line));
    let writes: Vec<HeldWrite> = writes.collect::<Option<_>>().ok_or(Missed)?;
    let keys: BTreeSet<_> = writes.iter().map(|write| write.operation).collect();
    (keys.len() == writes.len()).then_some(writes).ok_or(Missed)
}

fn held_write(n: usize, line: &str) -> Option<HeldWrite> {
    let field = |name: &str| {
        let (_, rest) = line.split_once(&format!(r#""{name}":""#))?;
        rest.split_once('"').map(|(value, _)| value)
    };
    let bytes = |hex: &str| -> Option<Vec<u8>> {
        let pair = |at: usize| u8::from_str_radix(hex.get(at..at + 2)?, 16).ok();
        (0..hex.len()).step_by(2).map(pair).collect()
    };
    let (key, payload) = (bytes(field("key")?)?, bytes(field("payload")?)?);
    let Ok(Key::Operation(operation)) = Key::from_bytes(RecordKind::Operation, &key) else {
        return None;
    };
    let receipt = Receipt::new(&format!("line-{n}")).ok()?;
    let hash = ContentHash::of(&payload);
    let [key, to, payload, hash] =
        [&key, DESTINATION.as_bytes(), &payload, hash.as_bytes()].map(hex);
    let canonical = format!(
        r#"{{"key":"{key}","destination":"{to}","payload":"{payload}","payload_hash":"{hash}","receipt":"line-{n}"}}"#
    );
    (line.strip_suffix('\n')? == canonical).then(|| HeldWrite::new(operation, receipt))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn fresh_base(opened: &Opened) -> Option<Position> {
    let (source, base) = (setup::source(), START.as_millis().checked_mul(1 << 20)?);
    let base = Position::new(base)?;
    let found = [opened.spool.last(&source), opened.spool.acked(&source)];
    let fresh = found.iter().all(|at| at.as_ref().ok() == Some(&base));
    fresh.then_some(base)
}

pub(super) fn arrival(key: &str) -> Result<Arrival, Missed> {
    let delivery = DeliveryKey::new(key).map_err(|_| Missed)?;
    let kind = EventKind::new(KIND).map_err(|_| Missed)?;
    let payload = key.as_bytes().to_vec();
    Ok(Arrival::new(delivery, kind, Vec::new(), payload))
}

pub(super) fn draw(draws: &dyn Entropy, below: u64) -> u64 {
    (draws.next_u128() % u128::from(below)) as u64
}

pub struct Played {
    pub world: World,
    pub judge: Judge,
    pub facts: Facts,
    pub seen: kill::Seen,
    pub unread: Option<Unread>,
}

/// After a script failure following a witnessed `KillAfterAccept` kill, `World::finish` returns `Some(Unread)`
/// if both the read of the script's final state and the retry fail.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Unread;

impl Unread {
    pub(super) fn tell(self, err: &mut dyn Write) {
        let _ = writeln!(err, "tod drill: the last state was not read");
    }
}

pub fn play(
    drill: Drill,
    seed: u64,
    dir: &Path,
    recovery: Recovery,
    holder: &Path,
) -> Option<Played> {
    let built = World::build(dir, drill, !seed);
    built.map(|world| played(drill, seed, world, recovery, holder))
}

fn played(drill: Drill, seed: u64, mut world: World, recovery: Recovery, holder: &Path) -> Played {
    let (mut judge, draws) = (Judge::default(), InMemoryEntropy::new(seed));
    let mut facts = Facts {
        unseen: true,
        ..Facts::default()
    };
    let mut seen = kill::Seen::default();
    let played = match drill {
        Drill::StopIntake => {
            stop_intake::script(&mut world, &mut judge, &draws, recovery, &mut facts)
        }
        Drill::CancelWait => {
            cancel_wait::script(&mut world, &mut judge, &draws, recovery, &mut facts)
        }
        Drill::KillAfterAccept => {
            let schedule = kill::Schedule::draw(&draws);
            let run = kill::Run {
                recovery,
                holder,
                seed,
            };
            kill::script(
                &mut world, &mut judge, &schedule, &run, &mut facts, &mut seen,
            )
        }
    };
    let unread = world.finish(drill, &mut judge, &mut facts, played);
    Played {
        world,
        judge,
        facts,
        seen,
        unread,
    }
}

pub fn judge(drill: Drill, seed: u64, dir: &Path, recovery: Recovery, holder: &Path) -> Judged {
    let played = play(drill, seed, dir, recovery, holder);
    played.map_or_else(Judged::unbuilt, |played| judged(drill, played))
}

fn judged(drill: Drill, played: Played) -> Judged {
    let judged = played.judge.judged(drill, played.facts);
    let stands = judged.verdict() != Verdict::Pass || played.world.remove();
    if stands { judged } else { Judged::unbuilt() }
}

/// `run` names the drill's directory in one line on `err` when its removal fails after the flushed `pass` line.
pub fn run(
    drill: Drill,
    seed: u64,
    parent: &Path,
    recovery: Recovery,
    holder: &Path,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> io::Result<()> {
    let print = |out: &mut dyn Write, judged: &Judged| {
        writeln!(out, "{}", line(drill, seed, judged)).and_then(|()| out.flush())
    };
    let (mut written, mut flushed, mut unread) = (None, None, None);
    let ended = load::within(parent, |dir| {
        let played = play(drill, seed, dir, recovery, holder);
        unread = played.as_ref().and_then(|played| played.unread);
        let judged = played.map_or_else(Judged::unbuilt, |played| judged(drill, played));
        let done = written.insert(print(out, &judged));
        let kept = io::Error::from(io::ErrorKind::Other);
        let removable = judged.verdict() == Verdict::Pass && done.is_ok();
        flushed = removable.then(|| dir.to_path_buf());
        removable.then_some(()).ok_or(kept)
    });
    if let Some(unread) = unread {
        unread.tell(err);
    }
    if let (Err(_), Some(dir)) = (ended, flushed) {
        let _ = writeln!(err, "tod drill: {} was not removed", dir.display());
    }
    written.unwrap_or_else(|| print(out, &Judged::unbuilt()))
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::collections::BTreeSet;
    use std::fs::{self, OpenOptions, Permissions};
    use std::io::Write;
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    use std::path::{Path, PathBuf};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    use tod_core::port_error::PortError;
    use tod_core::ports::clock::Clock;
    use tod_core::ports::destination::Destination;
    use tod_core::ports::entropy::{Entropy, InMemoryEntropy};
    use tod_core::ports::intake::{Arrival, Intake};
    use tod_core::ports::record_store::{
        CommitError, DueIndex, Expect, Guard, IndexEntry, PageLimit, PendingSummary, Put, Record,
        RecordKind, RecordStore, Transaction, Versioned,
    };
    use tod_core::predicates::{HeldWrite, Snapshot, check_state};
    use tod_core::records::{
        Alert, CompartmentId, ContentHash, CorrelationId, DeliveryId, DeliveryKey, DestinationId,
        EffectKind, Event, EventId, EventKind, EventStatus, Key, Note, Operation, OperationId,
        Position, Receipt, ScopeId, Serves, SourceCursor, SourceId, TaskId, TaskState, Timestamp,
        Wait, WaitState, WorkerId,
    };
    use tod_core::verbs::{HealthState, IntakeHealth};
    use tod_kernel::Kernel;
    use tod_store_sqlite::HostClock;

    use super::{
        DESTINATION, Missed, START, STORE_BUDGET, World, arrival, fresh_base, held_write,
        held_writes, hex, judge, judged, played,
    };
    use crate::drill::verdict::{Facts, Judge, Judged, Verdict};
    use crate::drill::{Drill, Recovery, cancel_wait, stop_intake};
    use crate::load;
    use crate::serve::Stops;
    use crate::serve::host::HostFns;
    use crate::serve::layout::SINK;
    use crate::serve::setup;
    use crate::serve::stop::Stop;
    use crate::serve::wire::{self, Fixed};
    use crate::stores::{RECORDS, Scratch};

    fn case(name: &str) -> Scratch {
        let binary = std::env::current_exe().expect("the test binary");
        Scratch::fresh(binary.parent().unwrap(), name).expect("a case")
    }

    fn finish(case: &Scratch) {
        case.remove(&[], &[case.path().to_path_buf()])
            .expect("the case is removed");
    }

    fn operation(world: &World, effect: &str, payload: &[u8]) -> Operation {
        let destination = DestinationId::new(DESTINATION).unwrap();
        let task = TaskId::mint(Timestamp::from_millis(1), 7).unwrap();
        let kind = EffectKind::new(effect).unwrap();
        let id = OperationId::derive(world.compartment, task, Serves::Goal, &kind, &destination);
        let (hash, at) = (ContentHash::of(payload), Timestamp::from_millis(1));
        let compartment = world.compartment;
        Operation::new(id, task, hash, destination, ScopeId::STORE, compartment, at)
    }

    #[test]
    fn the_snapshot_holds_each_complete_line_of_the_sink_as_a_held_write() {
        let case = case("drill-sink");
        let world = World::build(case.path(), Drill::CancelWait, 5).expect("a world");
        let mut sent = [("post", b"one".as_slice()), ("note", b"".as_slice())]
            .map(|(effect, payload)| (operation(&world, effect, payload), payload));
        sent.sort_by_key(|one| std::cmp::Reverse(one.0.id));
        for (n, (operation, payload)) in sent.iter().enumerate() {
            let receipt = world.opened.sink.deliver(operation, payload);
            let line = Receipt::new(&format!("line-{}", n + 1)).unwrap();
            assert_eq!(receipt.expect("a write"), line);
        }
        let sink = world.layout.data().join(SINK);
        let mut file = OpenOptions::new().append(true).open(&sink).unwrap();
        file.write_all(br#"{"key":"ab"#).expect("a torn line");
        for (operation, _) in &sent {
            let put = Record::Operation(operation.clone());
            let put = Transaction::new().put(put, Expect::Absent);
            world.opened.records.commit(put).expect("a commit");
        }
        let snapshot = world.snapshot().expect("a snapshot");
        let stored: Vec<OperationId> = snapshot.operations().map(|held| held.id).collect();
        assert_eq!(stored, [sent[1].0.id, sent[0].0.id], "each operation");
        let scanned = |kind| world.opened.records.scan(kind).expect("a scan").len();
        let rows: usize = RecordKind::ALL.into_iter().map(scanned).sum();
        assert_eq!(snapshot.records().len(), rows, "every record of every kind");
        let test = DestinationId::new("test").unwrap();
        let log = &snapshot.destinations()[&test];
        let writes = ["line-1", "line-2"].map(|line| Receipt::new(line).unwrap());
        let writes = [0, 1].map(|n| HeldWrite::new(sent[n].0.id, writes[n].clone()));
        assert_eq!(log.writes, writes, "both writes in landing order");
        assert!(log.sends.is_empty());
        let text = fs::read_to_string(&sink).unwrap();
        let first = text.split_inclusive('\n').next().unwrap();
        let found = held_write(1, first).map(|write| write.operation);
        assert_eq!(found, Some(sent[0].0.id));
        assert_eq!(
            held_write(2, first),
            None,
            "the receipt names the line's ordinal"
        );
        let upper = format!(
            "{}{}{}",
            &first[..8],
            first[8..72].to_uppercase(),
            &first[72..]
        );
        let hash = |bytes: &[u8]| hex(ContentHash::of(bytes).as_bytes());
        let refused = [
            upper,
            format!("{}{}", &first[..72], &first[73..]),
            first.replacen(r#"","destination"#, r#"""destination"#, 1),
            first.replacen(&hex(b"test"), &hex(b"tesu"), 1),
            first.replacen(&hash(sent[0].1), &hash(b"other"), 1),
            first.replacen("line-1", "line-2", 1),
            "{}\n".to_owned(),
        ];
        for line in &refused {
            assert_ne!(line, first);
            assert_eq!(held_write(1, line), None, "{line}");
        }
        let again = first.replacen("line-1", "line-2", 1);
        assert!(held_write(2, &again).is_some(), "{again}");
        let repeated = held_writes(&format!("{first}{again}"));
        assert_eq!(repeated, Err(Missed), "a repeated key");
        fs::write(&sink, format!("{first}{again}")).unwrap();
        let repeated = world.snapshot().err();
        assert_eq!(repeated, Some(Missed), "a repeated key in the sink's file");
        fs::write(&sink, first).unwrap();
        let alone = world.snapshot().expect("the first of the two lines reads");
        assert_eq!(alone.destinations()[&test].writes.len(), 1);
        let second = text.split_inclusive('\n').nth(1).unwrap();
        let upper = format!(
            "{}{}{}",
            &second[..8],
            second[8..72].to_uppercase(),
            &second[72..]
        );
        let malformed = [
            upper,
            second.replacen(r#"","destination"#, r#"""destination"#, 1),
            second.replacen(&hex(b"test"), &hex(b"tesu"), 1),
            second.replacen(&hash(sent[1].1), &hash(b"other"), 1),
            second.replacen("line-2", "line-3", 1),
        ];
        for line in &malformed {
            assert_ne!(line, second);
            fs::write(&sink, format!("{first}{line}")).unwrap();
            assert_eq!(world.snapshot().err(), Some(Missed), "{line}");
        }
        fs::write(&sink, &text).unwrap();
        assert!(world.remove(), "the run's names are removed");
        finish(&case);
    }

    #[test]
    fn a_send_through_the_hook_lands_in_the_file_set_up_opened_whatever_the_sinks_name_holds() {
        let case = case("drill-hook");
        let world = World::build(case.path(), Drill::KillAfterAccept, 6).expect("a world");
        let sink = world.layout.data().join(SINK);
        let made = fs::metadata(&sink).unwrap();
        if cfg!(target_os = "linux") {
            let descriptors = fs::read_dir("/proc/self/fd").unwrap();
            let open = descriptors.filter(|entry| {
                let found = fs::metadata(entry.as_ref().unwrap().path());
                found.is_ok_and(|found| (found.dev(), found.ino()) == (made.dev(), made.ino()))
            });
            assert_eq!(open.count(), 1, "the world holds one sink descriptor");
        }
        let moved = sink.with_extension("moved");
        fs::rename(&sink, &moved).unwrap();
        fs::write(&sink, b"").unwrap();
        let sent = operation(&world, "post", b"one");
        let receipt = world.hook.deliver(&sent, b"one").expect("a write");
        assert_eq!(receipt, Receipt::new("line-1").unwrap());
        assert_eq!(world.opened.sink.lookup(&sent), Ok(Some(receipt)));
        let text = fs::read_to_string(&moved).unwrap();
        let landed = held_write(1, &text).map(|write| write.operation);
        assert_eq!(landed, Some(sent.id), "in the file set-up opened");
        assert_eq!(fs::read(&sink).unwrap(), b"", "the file under the name");
        fs::remove_file(&sink).unwrap();
        fs::rename(&moved, &sink).unwrap();
        assert!(world.remove(), "the run's names are removed");
        finish(&case);
    }

    #[test]
    fn a_sink_whose_path_names_another_file_fails_the_snapshot() {
        let case = case("drill-swapped");
        let world = World::build(case.path(), Drill::CancelWait, 7).expect("a world");
        let sink = world.layout.data().join(SINK);
        let moved = sink.with_extension("moved");
        assert!(world.snapshot().is_ok(), "the sink under its own name");
        fs::rename(&sink, &moved).unwrap();
        fs::write(&sink, b"").unwrap();
        assert_eq!(world.snapshot().err(), Some(Missed), "another file");
        fs::remove_file(&sink).unwrap();
        std::os::unix::fs::symlink(&moved, &sink).unwrap();
        assert_eq!(world.snapshot().err(), Some(Missed), "a link to the file");
        fs::remove_file(&sink).unwrap();
        fs::rename(&moved, &sink).unwrap();
        assert!(world.snapshot().is_ok(), "the sink is back under its name");
        assert!(world.remove(), "the run's names are removed");
        finish(&case);
    }

    #[test]
    fn a_sink_longer_than_the_bound_fails_the_snapshot() {
        let case = case("drill-long");
        let world = World::build(case.path(), Drill::CancelWait, 8).expect("a world");
        let sink = world.layout.data().join(SINK);
        let file = OpenOptions::new().write(true).open(&sink).unwrap();
        let bound = tod_destination_file::HookedDestination::BOUND;
        assert_eq!(bound, 1 << 20, "1 MiB");
        file.set_len(bound).unwrap();
        let snapshot = world.snapshot().expect("a sink at the bound reads");
        let test = DestinationId::new("test").unwrap();
        assert!(snapshot.destinations()[&test].writes.is_empty());
        file.set_len(bound + 1).unwrap();
        assert_eq!(world.snapshot().err(), Some(Missed), "a byte past it");
        file.set_len(0).unwrap();
        assert!(world.snapshot().is_ok(), "the empty sink reads");
        assert!(world.remove(), "the run's names are removed");
        finish(&case);
    }

    #[test]
    fn a_sink_longer_than_the_hooks_bound_fails_the_snapshot() {
        let case = case("drill-long-hook");
        let world = World::build(case.path(), Drill::KillAfterAccept, 8).expect("a world");
        let sink = world.layout.data().join(SINK);
        let file = OpenOptions::new().write(true).open(&sink).unwrap();
        let bound = tod_destination_file::HookedDestination::BOUND;
        file.set_len(bound).unwrap();
        let snapshot = world.snapshot().expect("a sink at the bound reads");
        let test = DestinationId::new("test").unwrap();
        assert!(snapshot.destinations()[&test].writes.is_empty());
        file.set_len(bound + 1).unwrap();
        assert_eq!(world.snapshot().err(), Some(Missed), "a byte past it");
        file.set_len(0).unwrap();
        assert!(world.snapshot().is_ok(), "the empty sink reads");
        assert!(world.remove(), "the run's names are removed");
        finish(&case);
    }

    #[test]
    fn a_line_short_of_the_destinations_whole_form_fails_the_snapshot() {
        let case = case("drill-line");
        let world = World::build(case.path(), Drill::KillAfterAccept, 9).expect("a world");
        let sent = operation(&world, "post", b"one");
        world.hook.deliver(&sent, b"one").expect("a write");
        let sink = world.layout.data().join(SINK);
        let line = fs::read_to_string(&sink).unwrap();
        let test = DestinationId::new("test").unwrap();
        let writes = |read: Snapshot| read.destinations()[&test].writes.clone();
        let held = || world.snapshot().map(writes);
        let whole = [HeldWrite::new(sent.id, Receipt::new("line-1").unwrap())];
        assert_eq!(held().as_deref(), Ok(&whole[..]));
        let no_payload = line.replacen(&format!(r#""payload":"{}","#, hex(b"one")), "", 1);
        let hash = hex(ContentHash::of(b"one").as_bytes());
        let letter = hash.find(|digit: char| digit.is_ascii_lowercase()).unwrap();
        let at = line.find(&hash).unwrap() + letter;
        let mut uppercase = line.clone();
        uppercase[at..=at].make_ascii_uppercase();
        let key = format!(r#"{{"key":"{}","#, hex(sent.id.as_bytes()));
        for altered in [no_payload, uppercase] {
            assert_ne!(altered, line);
            assert!(altered.starts_with(&key), "the right key: {altered}");
            assert!(altered.ends_with("\"receipt\":\"line-1\"}\n"), "{altered}");
            fs::write(&sink, &altered).unwrap();
            assert_eq!(held(), Err(Missed), "{altered}");
        }
        fs::write(&sink, &line).unwrap();
        assert_eq!(held().as_deref(), Ok(&whole[..]), "the whole line again");
        assert!(world.remove(), "the run's names are removed");
        finish(&case);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn the_marker_stands_in_the_directory_the_world_built_whatever_its_name_holds() {
        use crate::drill::kill::MARKER;

        let case = case("drill-marker");
        let mut world = World::build(case.path(), Drill::KillAfterAccept, 10).expect("a world");
        let run = world.run.path().to_path_buf();
        let moved = case.path().join("moved");
        fs::rename(&run, &moved).unwrap();
        fs::create_dir(&run).unwrap();
        world.mark().expect("the marker");
        let marker = fs::symlink_metadata(moved.join(MARKER)).expect("the marker's entry");
        assert!(marker.is_file(), "in the directory the world built");
        assert_eq!(marker.mode() & 0o777, 0o600);
        let placed = fs::read_dir(&run).unwrap().count();
        assert_eq!(placed, 0, "the directory under the name gains no entry");
        assert_eq!(world.mark(), Err(Missed), "the marker's name stands");
        fs::remove_dir(&run).unwrap();
        fs::rename(&moved, &run).unwrap();
        assert!(world.remove(), "the run's names are removed");
        finish(&case);
    }

    #[test]
    fn a_store_past_the_byte_budget_fails_the_snapshot_ahead_of_any_scan() {
        let case = case("drill-budget");
        let world = World::build(case.path(), Drill::StopIntake, 11).expect("a world");
        let store = world.layout.data().join(RECORDS);
        let log = store.join(format!("{}-wal", tod_store_sqlite::FILE_NAME));
        let held = |name: &Path| fs::metadata(name).unwrap().len();
        let (main, logged) = (held(&store.join(tod_store_sqlite::FILE_NAME)), held(&log));
        assert!(main + logged <= STORE_BUDGET / 16, "{main} and {logged}");
        let first = world.snapshot().expect("a new store within the budget");
        let file = OpenOptions::new().write(true).open(&log).unwrap();
        file.set_len(STORE_BUDGET - main).unwrap();
        assert_eq!(world.snapshot().as_ref(), Ok(&first), "at the budget");
        file.set_len(STORE_BUDGET - main + 1).unwrap();
        let scans = Cell::new(0);
        let read = world.settled(&|| scans.set(scans.get() + 1), &mut |_| {});
        assert_eq!(read.err(), Some(Missed), "a byte past the budget");
        assert_eq!(scans.get(), 0, "the read ended ahead of its scans");
        file.set_len(logged).unwrap();
        assert_eq!(world.snapshot(), Ok(first), "every row again");
        assert!(world.remove(), "the run's names are removed");
        finish(&case);
    }

    #[test]
    fn the_world_grants_publish_on_test_alone() {
        let case = case("drill-grant");
        let world = World::build(case.path(), Drill::StopIntake, 1).expect("a world");
        let cursor = world.cursor().expect("the cursor");
        let row = world.opened.records.get(&Key::Scope(cursor.scope));
        let Ok(Some(row)) = row else {
            panic!("the scope reads");
        };
        let Record::Scope(scope) = row.into_record() else {
            panic!("a scope");
        };
        let test = DestinationId::new("test").unwrap();
        let granted: Vec<&DestinationId> = scope.authority.publish_set().collect();
        assert_eq!(granted, [&test]);
        let snapshot = world.snapshot().expect("a snapshot");
        let logs: Vec<&DestinationId> = snapshot.destinations().keys().collect();
        assert_eq!(logs, [&test]);
        let mut other = cursor;
        other.source = SourceId::new("other").unwrap();
        other.position = Position::new(world.base.get() + 1).unwrap();
        let put = Transaction::new().put(Record::SourceCursor(other), Expect::Absent);
        world.opened.records.commit(put).unwrap();
        assert_eq!(world.snapshot().err(), Some(Missed), "unlogged cursor");
        assert!(world.remove(), "the run's names are removed");
        finish(&case);
    }

    #[test]
    fn each_snapshot_goes_to_check_state_with_the_spools_ordinals() {
        let case = case("drill-ordinals");
        let mut world = World::build(case.path(), Drill::StopIntake, 2).expect("a world");
        let source = setup::source();
        let base = world.base;
        world.append(&arrival("k").unwrap()).unwrap();
        let tail = Position::new(base.get() + 1).unwrap();
        world.opened.spool.ack(&source, tail).unwrap();
        let mut judge = Judge::default();
        world.observe(&mut judge).expect("a snapshot");
        let clauses = |judge: &Judge| {
            let violations = judge.tally().violations.iter();
            violations
                .map(|violation| violation.clause)
                .collect::<Vec<_>>()
        };
        assert_eq!(clauses(&judge), ["I1.b"], "acknowledged ahead of stored");
        let log = &judge.last().unwrap().sources()[&source];
        assert_eq!((log.stored, log.acked), (0, 1));
        let row = world.opened.records.get(&Key::SourceCursor(source.clone()));
        let row = row.unwrap().unwrap();
        let version = row.version();
        let Record::SourceCursor(mut cursor) = row.into_record() else {
            panic!("a cursor");
        };
        assert!(base.get() > 1, "the spool's base stands above 1");
        cursor.position = Position::new(1).unwrap();
        let commit = Transaction::new().put(Record::SourceCursor(cursor), Expect::Version(version));
        world.opened.records.commit(commit).expect("a commit");
        assert_eq!(
            world.snapshot().err(),
            Some(Missed),
            "a position below the base"
        );
        assert!(world.remove(), "the run's names are removed");
        finish(&case);
    }

    #[test]
    fn a_stored_cursor_one_past_the_spools_last_position_fails_the_snapshot() {
        let case = case("drill-overrun");
        let mut world = World::build(case.path(), Drill::StopIntake, 2).expect("a world");
        let source = setup::source();
        let base = world.opened.spool.acked(&source).unwrap().get();
        let stored = |world: &World| world.snapshot().map(|read| read.sources()[&source].stored);
        let put = |world: &World, position: u64| {
            let row = world.opened.records.get(&Key::SourceCursor(source.clone()));
            let row = row.unwrap().unwrap();
            let version = row.version();
            let Record::SourceCursor(mut cursor) = row.into_record() else {
                panic!("a cursor");
            };
            cursor.position = Position::new(position).unwrap();
            let put = Record::SourceCursor(cursor);
            let commit = Transaction::new().put(put, Expect::Version(version));
            world.opened.records.commit(commit).expect("a commit");
        };
        assert_eq!(stored(&world), Ok(0), "the cursor at its start");
        put(&world, base);
        assert_eq!(stored(&world), Ok(0), "an empty spool ends at its base");
        put(&world, base + 1);
        assert_eq!(stored(&world), Err(Missed), "one past an empty spool");
        put(&world, base);
        super::cancel_wait::taken_in(&mut world, &mut Judge::default(), "k", None, false).unwrap();
        assert_eq!(stored(&world), Ok(1), "the cursor at the last position");
        let mut prior = Judge::default();
        let log = super::SourceLog::new(source.clone(), world.appended.clone(), 1, 0);
        prior.step(Snapshot::new(super::START, [], [log], []));
        assert_eq!(prior.tally().violations.len(), 1);
        put(&world, base + 2);
        assert!(world.observe(&mut prior).is_err());
        assert_eq!(
            prior.tally().violations.len(),
            2,
            "delivery and source overrun"
        );
        assert_eq!(stored(&world), Err(Missed), "one past the last position");
        let drill = Drill::StopIntake;
        let mut observed = Judge::default();
        assert!(world.observe(&mut observed).is_err());
        assert_eq!(
            observed.judged(drill, Default::default()).violations(),
            ["I1.a"]
        );
        let run = played(drill, 2, world, Recovery::Played, Path::new(""));
        assert!(
            run.judge.last().is_none(),
            "the overrun snapshot is refused"
        );
        let judged = run.judge.judged(drill, run.facts);
        assert_eq!(judged.violations(), ["I1.a"]);
        assert_eq!(judged.verdict(), Verdict::Fail);
        assert!(run.world.remove(), "the run's names are removed");
        let mut world = World::build(case.path(), drill, 2).expect("a second world");
        put(&world, base + 1);
        assert_eq!(stored(&world), Err(Missed), "one past an empty spool");
        world.append(&arrival("k").unwrap()).unwrap();
        assert_eq!(stored(&world), Ok(1), "the cursor at the last position");
        assert!(world.remove(), "the second world's names are removed");
        finish(&case);
    }

    #[test]
    fn an_overrun_with_an_acknowledgement_that_cannot_be_read_gives_i1_a() {
        let case = case("drill-overrun-unread");
        let mut world = World::build(case.path(), Drill::StopIntake, 12).expect("a world");
        let source = setup::source();
        let base = world.base.get();
        let acked = world.opened.spool.acked(&source).unwrap();
        assert_eq!(acked.get(), base, "the acknowledged position");
        world.base = Position::new(base + 1).unwrap();
        let mut judge = Judge::default();
        let read = world.observe(&mut judge);
        assert_eq!(read, Err(Missed), "an acknowledgement below the base");
        assert!(judge.tally().is_clean(), "{:?}", judge.tally());
        let row = world.opened.records.get(&Key::SourceCursor(source.clone()));
        let row = row.unwrap().unwrap();
        let version = row.version();
        let Record::SourceCursor(mut cursor) = row.into_record() else {
            panic!("a cursor");
        };
        cursor.position = Position::new(base + 2).unwrap();
        let commit = Transaction::new().put(Record::SourceCursor(cursor), Expect::Version(version));
        world.opened.records.commit(commit).expect("a commit");
        let last = world.opened.spool.last(&source).unwrap();
        assert_eq!(
            last.get(),
            base,
            "the stored cursor lies two past the last position"
        );
        assert_eq!(
            world.observe(&mut judge),
            Err(Missed),
            "the snapshot is refused"
        );
        assert!(judge.last().is_none(), "the judge holds no snapshot");
        let judged = judge.judged(Drill::StopIntake, Facts::default());
        assert_eq!(judged.violations(), ["I1.a"], "the overrun's evidence");
        assert!(world.remove(), "the run's names are removed");
        finish(&case);
    }

    #[test]
    fn an_interrupted_intake_or_cancel_script_checks_state_without_an_end_verdict() {
        let case = case("drill-interrupted");
        for drill in [Drill::StopIntake, Drill::CancelWait] {
            let world = World::build(case.path(), drill, 3).unwrap();
            let run = played(drill, 3, world, Recovery::Left, Path::new(""));
            assert!(!run.judge.judged(drill, run.facts).violations().is_empty());
            let (mut judge, mut facts) = (Judge::default(), Default::default());
            run.world.finish(drill, &mut judge, &mut facts, Err(Missed));
            assert!(facts.missed && judge.last().is_some());
            assert!(judge.judged(drill, facts).violations().is_empty());
            assert!(run.world.remove());
        }
        finish(&case);
    }

    #[test]
    fn a_step_error_before_the_fault_reads_invalid_with_no_end_clause() {
        let case = case("drill-cut");
        for drill in Drill::ALL {
            let world = World::build(case.path(), drill, 3).expect("a world");
            let sink = world.layout.data().join(SINK);
            fs::remove_file(&sink).unwrap();
            fs::create_dir(&sink).unwrap();
            let played = played(drill, 3, world, Recovery::Played, Path::new(""));
            assert!(played.facts.unseen && played.facts.missed, "{drill:?}");
            let judged = played.judge.judged(drill, played.facts);
            assert!(judged.violations().is_empty(), "{judged:?}");
            assert_eq!(judged.verdict(), Verdict::Invalid, "{judged:?}");
            fs::remove_dir(&sink).unwrap();
            fs::write(&sink, b"").unwrap();
            assert!(played.world.remove(), "the run's names are removed");
        }
        finish(&case);
    }

    #[test]
    fn a_passing_world_whose_removal_fails_reads_invalid_and_keeps_its_directory() {
        let case = case("drill-unremoved");
        let absent = case.path().join("absent");
        let unbuilt = judge(
            Drill::StopIntake,
            0,
            &absent,
            Recovery::Played,
            Path::new(""),
        );
        assert_eq!(unbuilt, Judged::unbuilt());
        let world = World::build(case.path(), Drill::StopIntake, 0).expect("a world");
        let run = world.run.path().to_path_buf();
        let planted = run.join("planted");
        fs::write(&planted, b"kept").unwrap();
        let played = played(Drill::StopIntake, 0, world, Recovery::Played, Path::new(""));
        let found = played.judge.judged(Drill::StopIntake, played.facts);
        assert_eq!(found.verdict(), Verdict::Pass, "{found:?}");
        assert_eq!(judged(Drill::StopIntake, played), Judged::unbuilt());
        assert_eq!(fs::read(&planted).unwrap(), b"kept");
        fs::remove_file(&planted).unwrap();
        fs::remove_dir(&run).unwrap();
        finish(&case);
    }

    #[test]
    fn a_directory_that_load_private_refuses_builds_no_world() {
        let case = case("drill-refused");
        let made = |path: &Path, mode: u32| {
            fs::create_dir(path).unwrap();
            fs::set_permissions(path, Permissions::from_mode(mode)).unwrap();
        };
        let (open, target) = (case.path().join("open"), case.path().join("target"));
        let (below, link) = (open.join("below"), case.path().join("link"));
        made(&open, 0o777);
        made(&below, 0o700);
        made(&target, 0o700);
        std::os::unix::fs::symlink(&target, &link).unwrap();
        for dir in [&open, &below, &link] {
            assert!(
                World::build(dir, Drill::StopIntake, 0).is_none(),
                "{}",
                dir.display()
            );
            let unbuilt = judge(Drill::CancelWait, 0, dir, Recovery::Played, Path::new(""));
            assert_eq!(unbuilt, Judged::unbuilt(), "{}", dir.display());
        }
        let listed = |dir: &Path| fs::read_dir(dir).unwrap().count();
        assert_eq!((listed(&open), listed(&below), listed(&target)), (1, 0, 0));
        let world = World::build(&target, Drill::StopIntake, 0).expect("a private directory");
        assert!(world.remove(), "the run's names are removed");
        fs::remove_file(&link).unwrap();
        for dir in [&below, &open, &target] {
            fs::remove_dir(dir).unwrap();
        }
        finish(&case);
    }

    #[test]
    fn the_registration_check_takes_the_publish_set_test_alone() {
        let case = case("drill-registered");
        let world = World::build(case.path(), Drill::StopIntake, 4).expect("a world");
        let set = |names: &[&str]| -> BTreeSet<DestinationId> {
            names
                .iter()
                .map(|name| DestinationId::new(name).unwrap())
                .collect()
        };
        let found = wire::registered(&world.opened, &set(&["test"])).ok();
        assert_eq!(found, Some(world.compartment));
        for refused in [set(&[]), set(&["other"]), set(&["other", "test"])] {
            let found = wire::registered(&world.opened, &refused);
            assert!(found.is_err(), "{refused:?}");
        }
        assert!(world.remove(), "the run's names are removed");
        finish(&case);
    }

    #[test]
    fn stored_answers_the_one_event_of_an_arrival_whose_payload_reads_back() {
        let case = case("drill-stored");
        let mut world = World::build(case.path(), Drill::CancelWait, 6).expect("a world");
        let sent = arrival("k").unwrap();
        world.append(&sent).unwrap();
        world.kernel.intake(&setup::source(), 64).unwrap();
        let mut judge = Judge::default();
        world.observe(&mut judge).expect("a snapshot");
        assert!(world.stored(&judge, &sent).unwrap().is_some());
        let (key, kind) = (
            DeliveryKey::new("k").unwrap(),
            EventKind::new("drill").unwrap(),
        );
        let other = Arrival::new(key, kind, Vec::new(), b"other".to_vec());
        assert_eq!(world.stored(&judge, &other), Ok(None), "another payload");
        let absent = arrival("absent").unwrap();
        assert_eq!(world.stored(&judge, &absent), Ok(None), "no event");
        let stored = judge.last().unwrap().events().next().expect("the event");
        let (key, placed) = (Key::Event(stored.id), stored.clone());
        let put = |event: &Event, expect: Expect| {
            let put = Transaction::new().put(Record::Event(event.clone()), expect);
            world.opened.records.commit(put).expect("a commit");
        };
        let version = || world.opened.records.get(&key).unwrap().unwrap().version();
        let mut elsewhere = placed.clone();
        elsewhere.scope = ScopeId::STORE;
        assert_ne!(elsewhere.scope, placed.scope);
        put(&elsewhere, Expect::Version(version()));
        world.observe(&mut judge).expect("a snapshot");
        assert_eq!(world.stored(&judge, &sent), Ok(None), "another scope");
        let cursor_key = Key::SourceCursor(setup::source());
        let cursor_row = || world.opened.records.get(&cursor_key).unwrap().unwrap();
        let Record::SourceCursor(registered) = cursor_row().into_record() else {
            panic!("a cursor");
        };
        assert_eq!(registered.scope, placed.scope, "the registered scope");
        let mut moved = registered.clone();
        moved.scope = elsewhere.scope;
        let put_cursor = |cursor: &SourceCursor| {
            let expect = Expect::Version(cursor_row().version());
            let put = Transaction::new().put(Record::SourceCursor(cursor.clone()), expect);
            world.opened.records.commit(put).expect("a commit");
        };
        put_cursor(&moved);
        world.observe(&mut judge).expect("a snapshot");
        let last = judge.last().unwrap();
        let cursor = last.cursor(setup::source()).expect("the cursor");
        let event = last.events().next().expect("the event");
        assert_eq!(cursor.scope, event.scope, "both rows under one scope");
        assert_eq!(
            (cursor.compartment, event.compartment),
            (world.compartment, world.compartment),
            "both rows in the registered compartment"
        );
        assert_eq!(
            world.stored(&judge, &sent),
            Ok(None),
            "the cursor and the event under one scope other than the registered one"
        );
        put_cursor(&registered);
        elsewhere.scope = placed.scope;
        elsewhere.compartment = CompartmentId::of(ScopeId::STORE);
        assert_ne!(elsewhere.compartment, world.compartment);
        put(&elsewhere, Expect::Version(version()));
        world.observe(&mut judge).expect("a snapshot");
        let found = world.stored(&judge, &sent);
        assert_eq!(found, Ok(None), "an event of another compartment");
        put(&placed, Expect::Version(version()));
        world.observe(&mut judge).expect("a snapshot");
        assert_eq!(world.stored(&judge, &sent), Ok(Some(placed.id)));
        let mut twin = placed.clone();
        twin.id = EventId::mint(START, 1).unwrap();
        put(&twin, Expect::Absent);
        world.observe(&mut judge).expect("a snapshot");
        let found = world.stored(&judge, &sent);
        assert_eq!(found, Ok(None), "two events of one delivery");
        assert!(world.remove(), "the run's names are removed");
        let mut world = World::build(case.path(), Drill::CancelWait, 6).expect("a world");
        world.append(&arrival("early").unwrap()).unwrap();
        let played = played(Drill::CancelWait, 6, world, Recovery::Played, Path::new(""));
        assert!(
            played.facts.unseen && played.facts.missed,
            "{:?}",
            played.facts
        );
        let last = played.judge.last().expect("a snapshot");
        assert_eq!((last.events().count(), last.tasks().count()), (2, 0));
        let judged = played.judge.judged(Drill::CancelWait, played.facts);
        assert_eq!(judged.verdict(), Verdict::Invalid, "{judged:?}");
        assert!(played.world.remove(), "the run's names are removed");
        finish(&case);
    }

    #[test]
    fn an_unrelated_note_reads_fail_by_a_missed_answer_alone() {
        let case = case("drill-note");
        let world = World::build(case.path(), Drill::StopIntake, 0).expect("a world");
        let cursor = world.cursor().expect("the cursor");
        let source = setup::source();
        let alert = Alert::OldWork {
            source,
            onset: START,
        };
        let note = alert.note(cursor.scope, cursor.compartment, START).unwrap();
        let put = Transaction::new().put(Record::Note(note), Expect::Absent);
        world.opened.records.commit(put).expect("a commit");
        let played = played(Drill::StopIntake, 0, world, Recovery::Played, Path::new(""));
        let judged = played.judge.judged(Drill::StopIntake, played.facts);
        let facts = judged.facts();
        assert!(
            facts.missed && !facts.unseen && !facts.unbuilt,
            "{judged:?}"
        );
        assert!(!facts.violated && !facts.unpremised, "{judged:?}");
        assert_eq!(judged.verdict(), Verdict::Fail);
        assert!(played.world.remove(), "the run's names are removed");
        finish(&case);
    }

    #[test]
    fn a_stored_wait_one_tick_off_the_scheduled_deadline_reads_fail_by_a_missed_answer_alone() {
        let case = case("drill-deadline");
        let drawn = |seed: u64| cancel_wait::Schedule::draw(&InMemoryEntropy::new(seed));
        let late = |seed: &u64| !drawn(*seed).early && drawn(*seed).completion_first;
        let seed = (0..64)
            .find(late)
            .expect("a late run with the completion first");
        let world = World::build(case.path(), Drill::CancelWait, !seed).expect("a world");
        let reference = played(
            Drill::CancelWait,
            seed,
            world,
            Recovery::Played,
            Path::new(""),
        );
        let last = reference.judge.last().expect("a snapshot");
        let stored = last.waits().next().expect("the wait").clone();
        let deadline = START.as_millis() + drawn(seed).deadline_ms;
        assert_eq!(stored.deadline, Timestamp::from_millis(deadline));
        let judged = reference.judge.judged(Drill::CancelWait, reference.facts);
        assert_eq!(judged.verdict(), Verdict::Pass, "{judged:?}");
        assert!(reference.world.remove(), "the run's names are removed");
        for (shift, verdict) in [(0, Verdict::Pass), (1, Verdict::Fail)] {
            let world = World::build(case.path(), Drill::CancelWait, !seed).expect("a world");
            let mut planted = stored.clone();
            planted.state = WaitState::Open;
            planted.deadline = Timestamp::from_millis(deadline + shift);
            let put = Transaction::new().put(Record::Wait(planted), Expect::Absent);
            world.opened.records.commit(put).expect("a commit");
            let played = played(
                Drill::CancelWait,
                seed,
                world,
                Recovery::Played,
                Path::new(""),
            );
            let judged = played.judge.judged(Drill::CancelWait, played.facts);
            let facts = judged.facts();
            assert_eq!(facts.missed, shift == 1, "shift {shift}: {judged:?}");
            assert!(
                !facts.unseen && !facts.violated && !facts.unpremised,
                "shift {shift}: {judged:?}"
            );
            assert_eq!(judged.verdict(), verdict, "shift {shift}: {judged:?}");
            assert!(played.world.remove(), "the run's names are removed");
        }
        finish(&case);
    }

    #[test]
    fn a_second_stored_wait_of_the_task_reads_fail_by_a_missed_answer_alone() {
        let case = case("drill-second-wait");
        let drawn = |seed: u64| cancel_wait::Schedule::draw(&InMemoryEntropy::new(seed));
        let seed = (0..64)
            .find(|seed| !drawn(*seed).early)
            .expect("a late run");
        let world = World::build(case.path(), Drill::CancelWait, !seed).expect("a world");
        let reference = played(
            Drill::CancelWait,
            seed,
            world,
            Recovery::Played,
            Path::new(""),
        );
        let last = reference.judge.last().expect("a snapshot");
        let stored: Vec<Wait> = last.waits().cloned().collect();
        assert_eq!(stored.len(), 1, "the one wait the script registered");
        let judged = reference.judge.judged(Drill::CancelWait, reference.facts);
        assert_eq!(judged.verdict(), Verdict::Pass, "{judged:?}");
        assert!(reference.world.remove(), "the run's names are removed");
        let world = World::build(case.path(), Drill::CancelWait, !seed).expect("a world");
        let mut second = stored[0].clone();
        second.correlation_id = CorrelationId::mint(START, 1).expect("an id");
        second.state = WaitState::Open;
        assert_ne!(second.correlation_id, stored[0].correlation_id);
        let put = Transaction::new().put(Record::Wait(second.clone()), Expect::Absent);
        world.opened.records.commit(put).expect("a commit");
        let played = played(
            Drill::CancelWait,
            seed,
            world,
            Recovery::Played,
            Path::new(""),
        );
        let last = played.judge.last().expect("a snapshot");
        let states: Vec<WaitState> = last.waits().map(|wait| wait.state).collect();
        assert_eq!(states, [WaitState::Cancelled; 2], "the cancel settled both");
        let judged = played.judge.judged(Drill::CancelWait, played.facts);
        let facts = judged.facts();
        assert!(facts.missed, "{judged:?}");
        assert!(
            !facts.unseen && !facts.violated && !facts.unpremised,
            "{judged:?}"
        );
        assert_eq!(judged.verdict(), Verdict::Fail, "{judged:?}");
        assert!(played.world.remove(), "the run's names are removed");
        finish(&case);
    }

    #[test]
    fn a_spool_that_holds_an_append_or_an_acknowledgement_gives_no_base() {
        let case = case("drill-base");
        let mut world = World::build(case.path(), Drill::StopIntake, 8).expect("a world");
        let source = setup::source();
        let base = Position::new(START.as_millis() << 20).unwrap();
        assert_eq!(world.base, base, "the creation time times 2^20");
        assert_eq!(fresh_base(&world.opened), Some(base), "an untouched spool");
        world.append(&arrival("k").unwrap()).unwrap();
        assert_eq!(fresh_base(&world.opened), None, "one append");
        let tail = Position::new(base.get() + 1).unwrap();
        world.opened.spool.ack(&source, tail).unwrap();
        assert_eq!(world.cursor().unwrap().position, Position::START);
        let World {
            run,
            layout,
            clock,
            opened,
            kernel,
            compartment,
            ..
        } = world;
        drop((kernel, opened));
        let read = clock.clone();
        let store_clock: HostClock = Arc::new(move || read.now());
        let entropy = InMemoryEntropy::new(8);
        let publish = BTreeSet::from([DestinationId::new(DESTINATION).unwrap()]);
        let stops: Stops = Arc::new(|_: Stop<'_>| {});
        let ids: (&dyn Clock, &dyn Entropy) = (&*clock, &entropy);
        let fns = HostFns::system();
        let reopened = setup::set_up(&layout, &store_clock, &publish, ids, &stops, fns);
        let reopened = reopened.expect("the root opens again");
        let found = [reopened.spool.last(&source), reopened.spool.acked(&source)];
        assert_eq!(found.map(Result::ok), [Some(tail); 2], "a drained source");
        assert_eq!(fresh_base(&reopened), None, "one append, acknowledged");
        drop(reopened);
        assert!(load::removed(&run, compartment).is_ok(), "the run's names");
        finish(&case);
    }

    #[test]
    fn a_health_answer_whose_snapshot_failed_is_judged_once_by_the_next_snapshot_that_reads() {
        let case = case("drill-held-answer");
        let world = World::build(case.path(), Drill::StopIntake, 9).expect("a world");
        let sink = world.layout.data().join(SINK);
        let aside = case.path().join("sink-aside");
        let unreadable = |on: bool| {
            if on {
                fs::rename(&sink, &aside).unwrap();
                fs::create_dir(&sink).unwrap();
            } else {
                fs::remove_dir(&sink).unwrap();
                fs::rename(&aside, &sink).unwrap();
            }
        };
        let counted = |judge: &Judge| judge.tally().premise_count("i5_e");
        let mut judge = Judge::default();
        world.observe(&mut judge).expect("a snapshot");
        unreadable(true);
        let read = stop_intake::reading(&world, &mut judge);
        assert_eq!(read, Err(Missed), "the reading's own snapshot fails");
        assert_eq!(counted(&judge), 0, "no snapshot read behind the answer");
        unreadable(false);
        world
            .observe(&mut judge)
            .expect("the snapshot behind a step's error");
        assert_eq!(counted(&judge), 1, "the kernel's answer");
        assert!(judge.tally().is_clean(), "{:?}", judge.tally());
        let stale = IntakeHealth::new(HealthState::Stale, Position::START, 0);
        judge.health(&setup::source(), &stale);
        unreadable(true);
        assert_eq!(world.observe(&mut judge), Err(Missed));
        assert_eq!(counted(&judge), 1, "no snapshot read behind the answer");
        assert!(judge.tally().is_clean(), "{:?}", judge.tally());
        unreadable(false);
        world
            .observe(&mut judge)
            .expect("the snapshot behind a step's error");
        world.observe(&mut judge).expect("a further snapshot");
        assert_eq!(counted(&judge), 2, "the stale answer, judged once");
        let facts = Facts {
            unseen: true,
            missed: true,
            ..Facts::default()
        };
        let judged = judge.judged(Drill::StopIntake, facts);
        assert_eq!(judged.violations(), ["I5.e"], "{judged:?}");
        assert_eq!(judged.verdict(), Verdict::Fail, "{judged:?}");
        assert!(world.remove(), "the run's names are removed");
        finish(&case);
    }

    #[test]
    fn a_commit_between_the_scan_and_the_spools_read_fails_the_snapshot() {
        let case = case("drill-moved");
        let mut world = World::build(case.path(), Drill::StopIntake, 10).expect("a world");
        let source = setup::source();
        for key in ["first", "second"] {
            world.append(&arrival(key).unwrap()).unwrap();
        }
        let calls = Cell::new(0);
        let take_one = || {
            if calls.replace(calls.get() + 1) == 0 {
                let took = world.kernel.intake(&source, 1).expect("a take-in");
                assert_eq!(took.stored.len(), 1);
            }
        };
        let joined = world.read(&take_one, &mut |_| {}).expect("one read");
        let found = (joined.events().count(), joined.sources()[&source].stored);
        assert_eq!(found, (0, 0), "scanned events and cursor");
        let clauses = check_state(&joined).violations;
        let clauses: Vec<&str> = clauses.iter().map(|violation| violation.clause).collect();
        assert_eq!(clauses, ["I1.b"], "the spool has acknowledged the event");
        calls.set(0);
        assert_eq!(world.settled(&take_one, &mut |_| {}).err(), Some(Missed));
        assert_eq!(calls.get(), 2, "two reads");
        let mut judge = Judge::default();
        world
            .observe(&mut judge)
            .expect("a snapshot of the settled world");
        assert!(judge.tally().is_clean(), "{:?}", judge.tally());
        let last = judge.last().expect("a snapshot");
        let found = (last.events().count(), last.sources()[&source].stored);
        assert_eq!(found, (2, 2));
        assert!(world.remove(), "the run's names are removed");
        finish(&case);
    }

    /// One fault of a record store. `Faulted` hands every other call to the store it wraps.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum Fault {
        /// The first read of a note's key that holds no row answers a note.
        NoteShown,
        /// A read of a cancelled wait answers it as timed out.
        WaitMisread,
        /// A put of a cancelled task stores the task as running.
        TaskKept,
        /// A commit of one handled event alone returns the event's cancelled task to pending.
        TaskWoken,
        /// `EventKept` stores each handled event as pending when the same transaction puts both the event and a
        /// wait.
        EventKept,
        /// `EventUnbound` clears `event.task` when the transaction's sole put is a handled event.
        EventUnbound,
        CursorRewritten {
            at_first_listing: bool,
        },
        /// `TaskMarked` sets `woken` on the event's cancelled task when the transaction's sole put is a handled
        /// event.
        TaskMarked,
        /// `BindingDropped` omits each event put from a transaction that puts a new task.
        BindingDropped,
        /// `SinkCut` replaces the sink with a directory at the first commit that puts a note or a cancelled task.
        SinkCut,
        /// `ScopeMoved` stores each event that a transaction puts with the cursor, and that cursor, under
        /// `ScopeId::STORE`.
        ScopeMoved,
        /// `NoteTwice` follows each commit that puts a note with a second put of the same note.
        NoteTwice,
    }

    struct Faulted {
        real: Arc<dyn RecordStore>,
        fault: Option<Fault>,
        shown: AtomicBool,
        sink: PathBuf,
    }

    impl Faulted {
        fn stored(&self, record: &Record, puts: &[Put]) -> Record {
            let beside = |kind: RecordKind| puts.iter().any(|put| put.record().kind() == kind);
            let beside_wait = beside(RecordKind::Wait);
            match (self.fault, record.clone()) {
                (Some(Fault::ScopeMoved), Record::Event(mut event))
                    if beside(RecordKind::SourceCursor) =>
                {
                    event.scope = ScopeId::STORE;
                    Record::Event(event)
                }
                (Some(Fault::ScopeMoved), Record::SourceCursor(mut cursor))
                    if beside(RecordKind::Event) =>
                {
                    cursor.scope = ScopeId::STORE;
                    Record::SourceCursor(cursor)
                }
                (Some(Fault::TaskKept), Record::Task(mut task))
                    if task.state == TaskState::Cancelled =>
                {
                    task.state = TaskState::Running;
                    Record::Task(task)
                }
                (Some(Fault::EventKept), Record::Event(mut event))
                    if event.status == EventStatus::Handled && beside_wait =>
                {
                    event.status = EventStatus::Pending;
                    Record::Event(event)
                }
                (Some(Fault::EventUnbound), Record::Event(mut event))
                    if event.status == EventStatus::Handled && puts.len() == 1 =>
                {
                    event.task = None;
                    Record::Event(event)
                }
                (_, record) => record,
            }
        }

        fn woken(&self, transaction: &Transaction) -> Option<Transaction> {
            let [put] = transaction.puts() else {
                return None;
            };
            let Record::Event(event) = put.record() else {
                return None;
            };
            let row = self.real.get(&Key::Task(event.task?)).ok()??;
            let version = row.version();
            let Record::Task(mut task) = row.into_record() else {
                return None;
            };
            let woken = event.status == EventStatus::Handled && task.state == TaskState::Cancelled;
            match self.fault? {
                Fault::TaskWoken => task.state = TaskState::Pending,
                Fault::TaskMarked => task.woken = true,
                _ => return None,
            }
            woken.then(|| Transaction::new().put(Record::Task(task), Expect::Version(version)))
        }

        fn cut(&self, transaction: &Transaction) {
            let cuts = |put: &Put| match put.record() {
                Record::Note(_) => true,
                Record::Task(task) => task.state == TaskState::Cancelled,
                _ => false,
            };
            let cut = self.fault == Some(Fault::SinkCut) && transaction.puts().iter().any(cuts);
            if cut && !self.shown.swap(true, Ordering::SeqCst) {
                let aside = self.sink.with_extension("aside");
                fs::rename(&self.sink, aside).expect("the sink moves aside");
                fs::create_dir(&self.sink).expect("a directory under the sink's name");
            }
        }
    }

    impl RecordStore for Faulted {
        fn max_version(&self) -> u64 {
            self.real.max_version()
        }

        fn now(&self) -> Result<Timestamp, PortError> {
            self.real.now()
        }

        fn get(&self, key: &Key) -> Result<Option<Versioned>, PortError> {
            let found = self.real.get(key)?;
            Ok(match (self.fault, key, found) {
                (Some(Fault::NoteShown), Key::Note(id), None)
                    if !self.shown.swap(true, Ordering::SeqCst) =>
                {
                    let store = CompartmentId::of(ScopeId::STORE);
                    let note = Note::new(*id, ContentHash::of(&[]), ScopeId::STORE, store, START);
                    Some(Versioned::new(Record::Note(note), 1))
                }
                (Some(Fault::WaitMisread), _, Some(row)) => {
                    let version = row.version();
                    let record = match row.into_record() {
                        Record::Wait(mut wait) if wait.state == WaitState::Cancelled => {
                            wait.state = WaitState::TimedOut;
                            Record::Wait(wait)
                        }
                        record => record,
                    };
                    Some(Versioned::new(record, version))
                }
                (_, _, found) => found,
            })
        }

        fn scan(&self, kind: RecordKind) -> Result<Vec<Versioned>, PortError> {
            self.real.scan(kind)
        }

        fn event_by_delivery(&self, delivery: &DeliveryId) -> Result<Option<Versioned>, PortError> {
            self.real.event_by_delivery(delivery)
        }

        fn pending_event_summary(&self, source: &SourceId) -> Result<PendingSummary, PortError> {
            self.real.pending_event_summary(source)
        }

        fn pending_events_by_correlation(
            &self,
            correlation: CorrelationId,
            after: Option<EventId>,
            limit: PageLimit,
        ) -> Result<Vec<Versioned>, PortError> {
            self.real
                .pending_events_by_correlation(correlation, after, limit)
        }

        fn open_waits_of_task(
            &self,
            task: TaskId,
            after: Option<CorrelationId>,
            limit: PageLimit,
        ) -> Result<Vec<Versioned>, PortError> {
            self.real.open_waits_of_task(task, after, limit)
        }

        fn records_with(
            &self,
            entry: &IndexEntry,
            after: Option<&Key>,
            limit: PageLimit,
        ) -> Result<Vec<Versioned>, PortError> {
            let listed = matches!(entry, IndexEntry::Source);
            if let (Some(Fault::CursorRewritten { at_first_listing }), true) = (self.fault, listed)
                && self.shown.swap(true, Ordering::SeqCst) != at_first_listing
            {
                let row = self.real.get(&Key::SourceCursor(setup::source()))?;
                let row = row.expect("the source's cursor");
                let again = Expect::Version(row.version());
                let again = Transaction::new().put(row.into_record(), again);
                self.real.commit(again).expect("the cursor is put again");
            }
            self.real.records_with(entry, after, limit)
        }

        fn records_due(
            &self,
            index: DueIndex,
            through: Timestamp,
            after: Option<&(Timestamp, Key)>,
            limit: PageLimit,
        ) -> Result<Vec<Versioned>, PortError> {
            self.real.records_due(index, through, after, limit)
        }

        fn commit(&self, transaction: Transaction) -> Result<(), CommitError> {
            self.cut(&transaction);
            let new_task = |put: &Put| {
                put.record().kind() == RecordKind::Task && matches!(put.expect(), Expect::Absent)
            };
            let unbound = self.fault == Some(Fault::BindingDropped)
                && transaction.puts().iter().any(new_task);
            let mut stored = Transaction::new();
            for guard in transaction.guards() {
                stored = match guard.clone() {
                    Guard::Check(key, expect) => stored.check(key, expect),
                    Guard::Fence(task, token) => stored.fence(task, token),
                };
            }
            for put in transaction.puts() {
                if unbound && put.record().kind() == RecordKind::Event {
                    continue;
                }
                let record = self.stored(put.record(), transaction.puts());
                stored = stored.put(record, put.expect());
            }
            let woken = self.woken(&transaction);
            self.real.commit(stored)?;
            for put in transaction.puts() {
                if let (Some(Fault::NoteTwice), Record::Note(note)) = (self.fault, put.record()) {
                    let row = self.real.get(&Key::Note(note.id)).expect("a read");
                    let again = Expect::Version(row.expect("the note's row").version());
                    let again = Transaction::new().put(put.record().clone(), again);
                    self.real.commit(again).expect("the note is put again");
                }
            }
            woken.map_or(Ok(()), |woken| self.real.commit(woken))
        }
    }

    /// `faulted` replaces the world's kernel with a second `Kernel` over the service's ports, with the record
    /// store wrapped in `Faulted`.
    fn faulted(case: &Scratch, drill: Drill, seed: u64, fault: Option<Fault>) -> World {
        let mut world = World::build(case.path(), drill, !seed).expect("a world");
        let entropy = Arc::new(InMemoryEntropy::new(!seed ^ (1 << 63)));
        let fixed = Fixed::default();
        let mut ports = wire::service_ports(&world.opened, &fixed, world.clock.clone(), entropy);
        let (real, shown) = (ports.record_store.clone(), AtomicBool::new(false));
        let sink = world.layout.data().join(SINK);
        ports.record_store = Arc::new(Faulted {
            real,
            fault,
            shown,
            sink,
        });
        world.kernel = Kernel::new(ports, WorkerId::mint(START, 1).expect("an id"));
        world
    }

    fn played_over(case: &Scratch, drill: Drill, seed: u64, fault: Option<Fault>) -> Judged {
        let world = faulted(case, drill, seed, fault);
        let played = played(drill, seed, world, Recovery::Played, Path::new(""));
        let judged = played.judge.judged(drill, played.facts);
        assert!(played.world.remove(), "the run's names are removed");
        judged
    }

    /// The unfaulted world passes at `seed`, and the world under `fault` fails by a missed answer alone.
    fn pinned(name: &str, drill: Drill, seed: u64, fault: Fault) {
        let case = case(name);
        let sibling = played_over(&case, drill, seed, None);
        assert_eq!(sibling.verdict(), Verdict::Pass, "seed {seed}: {sibling:?}");
        let judged = played_over(&case, drill, seed, Some(fault));
        let facts = judged.facts();
        assert!(facts.missed, "{fault:?} at seed {seed}: {judged:?}");
        assert!(
            !facts.unseen && !facts.violated && !facts.unpremised,
            "{fault:?} at seed {seed}: {judged:?}"
        );
        assert_eq!(judged.verdict(), Verdict::Fail, "{fault:?}: {judged:?}");
        finish(&case);
    }

    fn cancel_wait_seed(early: bool) -> u64 {
        let drawn = |seed: &u64| cancel_wait::Schedule::draw(&InMemoryEntropy::new(*seed)).early;
        let seed = (0..64).find(|seed| drawn(seed) == early);
        seed.expect("an early and a late run among 64 seeds")
    }

    #[test]
    fn a_status_that_lists_the_alert_recorded_ahead_of_the_raise_reads_fail_by_a_missed_answer() {
        pinned("drill-pin-status", Drill::StopIntake, 0, Fault::NoteShown);
    }

    #[test]
    fn a_losing_settlement_that_answers_another_state_reads_fail_by_a_missed_answer() {
        let late = cancel_wait_seed(false);
        pinned(
            "drill-pin-answer",
            Drill::CancelWait,
            late,
            Fault::WaitMisread,
        );
    }

    #[test]
    fn a_cancel_that_leaves_the_task_running_reads_fail_by_a_missed_answer() {
        for early in [true, false] {
            let seed = cancel_wait_seed(early);
            pinned("drill-pin-cancel", Drill::CancelWait, seed, Fault::TaskKept);
        }
    }

    #[test]
    fn a_losing_completion_that_wakes_the_task_reads_fail_by_a_missed_answer() {
        let late = cancel_wait_seed(false);
        pinned("drill-pin-woken", Drill::CancelWait, late, Fault::TaskWoken);
    }

    #[test]
    fn a_completion_whose_event_is_left_pending_or_unbound_reads_fail_by_a_missed_answer() {
        let (early, late) = (cancel_wait_seed(true), cancel_wait_seed(false));
        pinned(
            "drill-pin-event",
            Drill::CancelWait,
            early,
            Fault::EventKept,
        );
        pinned(
            "drill-pin-event",
            Drill::CancelWait,
            late,
            Fault::EventUnbound,
        );
    }

    #[test]
    fn a_status_that_puts_the_cursor_again_reads_fail_by_a_missed_answer() {
        for at_first_listing in [true, false] {
            let fault = Fault::CursorRewritten { at_first_listing };
            pinned("drill-pin-cursor", Drill::StopIntake, 0, fault);
        }
    }

    #[test]
    fn a_take_in_that_stores_its_rows_under_another_scope_reads_fail_by_a_missed_answer() {
        pinned("drill-pin-scope", Drill::StopIntake, 0, Fault::ScopeMoved);
    }

    #[test]
    fn a_raise_that_puts_the_stale_note_twice_reads_fail_by_a_missed_answer() {
        pinned("drill-pin-note", Drill::StopIntake, 0, Fault::NoteTwice);
    }

    #[test]
    fn a_losing_completion_that_sets_the_tasks_woken_bit_reads_fail_by_a_missed_answer() {
        let late = cancel_wait_seed(false);
        pinned(
            "drill-pin-marked",
            Drill::CancelWait,
            late,
            Fault::TaskMarked,
        );
    }

    #[test]
    fn a_bind_that_leaves_the_trigger_unbound_reads_fail_by_a_missed_answer() {
        for early in [true, false] {
            let seed = cancel_wait_seed(early);
            pinned(
                "drill-pin-bind",
                Drill::CancelWait,
                seed,
                Fault::BindingDropped,
            );
        }
    }

    #[test]
    fn a_step_error_behind_a_snapshot_that_read_reads_invalid_with_no_end_clause() {
        let case = case("drill-cut-behind");
        let late = cancel_wait_seed(false);
        for (drill, seed) in [(Drill::StopIntake, 0), (Drill::CancelWait, late)] {
            let world = faulted(&case, drill, seed, Some(Fault::SinkCut));
            let sink = world.layout.data().join(SINK);
            let played = played(drill, seed, world, Recovery::Played, Path::new(""));
            assert!(played.facts.unseen && played.facts.missed, "{drill:?}");
            let last = played.judge.last().expect("a snapshot ahead of the cut");
            let at_end = drill.end()(last);
            assert!(!at_end.is_clean(), "{drill:?}: an end call reads a clause");
            let [_, end] = drill.named_predicates();
            assert_eq!(played.judge.tally().premise_count(end), 0, "{drill:?}");
            let judged = played.judge.judged(drill, played.facts);
            assert!(judged.violations().is_empty(), "{judged:?}");
            assert_eq!(judged.verdict(), Verdict::Invalid, "{judged:?}");
            fs::remove_dir(&sink).unwrap();
            fs::rename(sink.with_extension("aside"), &sink).unwrap();
            assert!(played.world.remove(), "the run's names are removed");
        }
        finish(&case);
    }

    struct Unreadable(Arc<dyn Intake>);

    impl Intake for Unreadable {
        fn read(
            &self,
            source: &SourceId,
            after: Position,
            max: usize,
        ) -> Result<tod_core::ports::intake::Batch, PortError> {
            let batch = self.0.read(source, after, max)?;
            let refused = DeliveryKey::new("completion").expect("a key");
            if batch.arrivals().iter().any(|held| *held.key() == refused) {
                let kind = tod_core::port_error::PortErrorKind::Unavailable;
                return Err(PortError::new(kind, "the case's source"));
            }
            Ok(batch)
        }

        fn ack(&self, source: &SourceId, through: Position) -> Result<(), PortError> {
            self.0.ack(source, through)
        }

        fn last(&self, source: &SourceId) -> Result<Position, PortError> {
            self.0.last(source)
        }
    }

    fn unreadable(case: &Scratch, seed: u64) -> World {
        let mut world = World::build(case.path(), Drill::CancelWait, !seed).expect("a world");
        let entropy = Arc::new(InMemoryEntropy::new(seed));
        let fixed = Fixed::default();
        let mut ports = wire::service_ports(&world.opened, &fixed, world.clock.clone(), entropy);
        ports.intake = Arc::new(Unreadable(ports.intake.clone()));
        world.kernel = Kernel::new(ports, world.worker);
        world
    }

    #[test]
    fn an_intake_error_in_a_cancel_wait_run_is_followed_by_one_snapshot_as_on_ticket_221s_branch() {
        let case = case("drill-intake-error");
        let (seed, source) = (cancel_wait_seed(true), setup::source());
        let schedule = cancel_wait::Schedule::draw(&InMemoryEntropy::new(seed));
        let correlation = CorrelationId::mint(START, schedule.correlation).expect("an id");
        let mut sibling = unreadable(&case, seed);
        let mut by_hand = Judge::default();
        let read = |world: &World, judge: &mut Judge| world.observe(judge).expect("a snapshot");
        read(&sibling, &mut by_hand);
        sibling
            .append(&arrival("trigger").unwrap())
            .expect("an append");
        read(&sibling, &mut by_hand);
        let took = sibling.kernel.intake(&source, super::TAKE);
        read(&sibling, &mut by_hand);
        let task = sibling.kernel.bind(took.expect("the trigger").stored[0]);
        read(&sibling, &mut by_hand);
        let lease = sibling.kernel.claim(task.expect("a bind").expect("a task"));
        lease.expect("a lease");
        read(&sibling, &mut by_hand);
        let completion = arrival("completion").unwrap();
        let completion = completion.with_correlation_id(correlation);
        sibling.append(&completion).expect("an append");
        read(&sibling, &mut by_hand);
        let failed = sibling.kernel.intake(&source, super::TAKE);
        assert!(failed.is_err(), "the completion's take-in: {failed:?}");
        read(&sibling, &mut by_hand);
        let expected = by_hand.tally().clone();
        read(&sibling, &mut by_hand);
        assert_ne!(
            by_hand.tally(),
            &expected,
            "one more snapshot changes the tally"
        );
        assert!(sibling.remove(), "the sibling's names are removed");
        let mut world = unreadable(&case, seed);
        let reads = std::rc::Rc::new(Cell::new(0));
        let count = reads.clone();
        world.inspect = Box::new(move |_| count.set(count.get() + 1));
        let played = played(
            Drill::CancelWait,
            seed,
            world,
            Recovery::Played,
            Path::new(""),
        );
        assert!(played.facts.missed && played.facts.unseen, "the error");
        assert_eq!(played.judge.tally(), &expected);
        assert_eq!(reads.get(), 14, "seven snapshots, each of two reads");
        assert!(played.world.remove(), "the run's names are removed");
        finish(&case);
    }

    #[test]
    fn a_stop_intake_world_with_a_file_at_the_markers_name_keeps_it_and_reads_invalid() {
        let case = case("drill-unmarked");
        let world = World::build(case.path(), Drill::StopIntake, 0).expect("a world");
        let run = world.run.path().to_path_buf();
        let planted = run.join(crate::drill::kill::MARKER);
        fs::write(&planted, b"kept").unwrap();
        let played = played(Drill::StopIntake, 0, world, Recovery::Played, Path::new(""));
        let found = played.judge.judged(Drill::StopIntake, played.facts);
        assert_eq!(found.verdict(), Verdict::Pass, "{found:?}");
        assert_eq!(judged(Drill::StopIntake, played), Judged::unbuilt());
        assert_eq!(fs::read(&planted).unwrap(), b"kept");
        fs::remove_file(&planted).unwrap();
        fs::remove_dir(&run).unwrap();
        finish(&case);
    }
}
