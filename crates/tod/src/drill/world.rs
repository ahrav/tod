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
use tod_core::ports::record_store::{RecordKind, RecordStore};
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
use crate::serve::layout::{Layout, SINK};
use crate::serve::setup::{self, Opened};
use crate::serve::stop::Stop;
use crate::serve::wire::{self, Fixed};
use crate::stores::Scratch;

pub const START: Timestamp = Timestamp::from_millis(1_767_225_600_000);
pub(super) const KIND: &str = "drill";
pub(super) const TAKE: usize = 64;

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
    opened: Opened,
    pub(super) kernel: Kernel,
    pub(super) worker: WorkerId,
    pub(super) hook: Arc<HookedDestination>,
    pub(super) holder_send: Option<OperationId>,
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
        let opened = setup::set_up(&layout, &store_clock, &publish, ids, &stops).ok()?;
        let worker = WorkerId::mint(START, entropy.next_u128())?;
        let compartment = wire::registered(&opened, &publish).ok()?;
        let base = opened.spool.acked(&setup::source()).ok()?;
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
    pub(super) fn mark(&self) -> Result<(), Missed> {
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
        Ok((bytes.as_deref() == Some(sent.payload())).then_some(event.id))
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
        self.read(|_| {})
    }

    fn read(&self, overrun: impl FnOnce(&Snapshot)) -> Result<Snapshot, Missed> {
        let records = &*self.opened.records;
        let at = records.now()?;
        let mut rows = Vec::new();
        for kind in RecordKind::ALL {
            rows.extend(records.scan(kind)?);
        }
        #[cfg(test)]
        (self.inspect)(&mut rows);
        let source = setup::source();
        let last = self.opened.spool.last(&source)?;
        let ordinal = |at: Position| match at.get().checked_sub(self.base.get()) {
            Some(n) if at > last => Ok(usize::try_from(n).unwrap_or(usize::MAX)),
            Some(n) => usize::try_from(n).map_err(|_| Missed),
            None if at == Position::START => Ok(0),
            _ => Err(Missed),
        };
        let stored = self.cursor()?.position;
        let acked = self.opened.spool.acked(&source)?;
        let log = SourceLog::new(
            source,
            self.appended.clone(),
            ordinal(stored)?,
            ordinal(acked)?,
        );
        if stored > last {
            overrun(&Snapshot::new(at, rows, [log], []));
            return Err(Missed);
        }
        if acked > last {
            return Err(Missed);
        }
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

    pub fn observe<'a>(&self, judge: &'a mut Judge) -> Result<&'a Snapshot, Missed> {
        let snapshot = self.read(|evidence| judge.source_overrun(evidence))?;
        judge.step(snapshot);
        judge.last().ok_or(Missed)
    }

    pub(super) fn finish(
        &self,
        drill: Drill,
        judge: &mut Judge,
        facts: &mut Facts,
        script: Result<(), Missed>,
    ) {
        if script.is_err() {
            facts.missed = true;
            if self.observe(judge).is_err() || drill != Drill::KillAfterAccept {
                return;
            }
        }
        if drill != Drill::KillAfterAccept || !facts.unseen {
            judge.end(drill);
        }
    }

    pub fn remove(self) -> bool {
        let marker = self.marker();
        drop((self.kernel, self.hook, self.opened, self.dir));
        let unmarked = self.run.remove(&[marker], &[]);
        unmarked.is_ok() && load::removed(&self.run, self.compartment).is_ok()
    }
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

pub fn played(
    drill: Drill,
    seed: u64,
    mut world: World,
    recovery: Recovery,
    holder: &Path,
) -> Played {
    let (mut judge, draws) = (Judge::default(), InMemoryEntropy::new(seed));
    let mut facts = Facts {
        unseen: true,
        ..Facts::default()
    };
    let mut seen = kill::Seen::default();
    let played = match drill {
        Drill::StopIntake => {
            let schedule = stop_intake::Schedule::draw(&draws);
            stop_intake::script(&mut world, &mut judge, &schedule, recovery, &mut facts)
        }
        Drill::CancelWait => {
            let schedule = cancel_wait::Schedule::draw(&draws);
            cancel_wait::script(&mut world, &mut judge, &schedule, recovery, &mut facts)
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
    world.finish(drill, &mut judge, &mut facts, played);
    Played {
        world,
        judge,
        facts,
        seen,
    }
}

pub fn judge(drill: Drill, seed: u64, dir: &Path, recovery: Recovery, holder: &Path) -> Judged {
    let played = play(drill, seed, dir, recovery, holder);
    played.map_or_else(Judged::unbuilt, |played| judged(drill, played))
}

pub fn judged(drill: Drill, played: Played) -> Judged {
    let judged = played.judge.judged(drill, played.facts);
    if judged.verdict() == Verdict::Pass && !played.world.remove() {
        return Judged::unbuilt();
    }
    judged
}

pub fn run(
    drill: Drill,
    seed: u64,
    parent: &Path,
    recovery: Recovery,
    holder: &Path,
    out: &mut dyn Write,
) -> io::Result<()> {
    let print = |out: &mut dyn Write, judged: &Judged| {
        writeln!(out, "{}", line(drill, seed, judged)).and_then(|()| out.flush())
    };
    let mut written = None;
    let _ = load::within(parent, |dir| {
        let judged = judge(drill, seed, dir, recovery, holder);
        let done = written.insert(print(out, &judged));
        if judged.verdict() == Verdict::Pass && done.is_ok() {
            Ok(())
        } else {
            Err(io::Error::from(io::ErrorKind::Other))
        }
    });
    written.unwrap_or_else(|| print(out, &Judged::unbuilt()))
}

#[cfg(test)]
mod tests {
    use std::fs::{self, OpenOptions};
    use std::io::Write;
    use std::os::unix::fs::MetadataExt;
    use std::path::Path;

    use tod_core::ports::destination::Destination;
    use tod_core::ports::intake::Intake;
    use tod_core::ports::record_store::{Expect, Record, RecordStore, Transaction};
    use tod_core::predicates::{HeldWrite, Snapshot};
    use tod_core::records::{
        ContentHash, DestinationId, EffectKind, Key, Operation, OperationId, Position, Receipt,
        ScopeId, Serves, TaskId, Timestamp,
    };

    use super::{
        DESTINATION, Missed, World, arrival, held_write, held_writes, hex, judge, judged, played,
    };
    use crate::drill::verdict::{Judge, Judged, Verdict};
    use crate::drill::{Drill, Recovery};
    use crate::serve::layout::SINK;
    use crate::serve::setup;
    use crate::stores::Scratch;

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
        let snapshot = world.snapshot().expect("a snapshot");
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
        let world = World::build(case.path(), Drill::KillAfterAccept, 7).expect("a world");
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
    fn a_sink_longer_than_the_hooks_bound_fails_the_snapshot() {
        let case = case("drill-long");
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
        let world = World::build(case.path(), Drill::KillAfterAccept, 10).expect("a world");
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
        assert!(world.remove(), "the run's names are removed");
        finish(&case);
    }

    #[test]
    fn each_snapshot_goes_to_check_state_with_the_spools_ordinals() {
        let case = case("drill-ordinals");
        let mut world = World::build(case.path(), Drill::StopIntake, 2).expect("a world");
        let source = setup::source();
        let base = world.opened.spool.acked(&source).unwrap();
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
        super::cancel_wait::taken(&mut world, &mut Judge::default(), "k", None).unwrap();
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
}
