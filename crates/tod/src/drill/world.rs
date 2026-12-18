use std::collections::BTreeSet;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use tod_core::port_error::PortError;
use tod_core::ports::clock::{Clock, InMemoryClock};
use tod_core::ports::entropy::{Entropy, InMemoryEntropy};
use tod_core::ports::intake::Arrival;
use tod_core::ports::record_store::{RecordKind, RecordStore};
use tod_core::predicates::{DestinationLog, HeldWrite, Snapshot, SourceLog};
use tod_core::records::{
    CompartmentId, CorrelationId, DeliveryKey, DestinationId, EventId, EventKind, Key, OperationId,
    Position, Receipt, SourceCursor, Timestamp, WorkerId,
};
use tod_destination_file::{Call, HookedDestination};
use tod_kernel::{Kernel, KernelError};
use tod_store_sqlite::HostClock;

use super::verdict::{Facts, Judge, Judged, Verdict, line};
use super::{Drill, Recovery, cancel_wait, kill, stop_intake};
use crate::load;
use crate::serve::Stops;
use crate::serve::layout::{Layout, SINK};
use crate::serve::setup::{self, Opened};
use crate::serve::stop::Stop;
use crate::serve::wire::{self, Fixed};
use crate::stores::Scratch;

pub const DESTINATION: &str = "test";
pub const START: Timestamp = Timestamp::from_millis(1_767_225_600_000);
pub(super) const KIND: &str = "drill";
pub(super) const TAKE: usize = 64;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Missed;

impl From<KernelError> for Missed {
    fn from(_: KernelError) -> Self {
        Self
    }
}

impl From<PortError> for Missed {
    fn from(_: PortError) -> Self {
        Self
    }
}

pub struct World {
    run: Scratch,
    layout: Layout,
    pub(super) clock: Arc<InMemoryClock>,
    opened: Opened,
    pub(super) kernel: Kernel,
    pub(super) hook: Arc<HookedDestination>,
    holder_sends: Vec<OperationId>,
    appended: Vec<(Position, DeliveryKey)>,
    compartment: CompartmentId,
}

impl World {
    pub fn build(dir: &Path, drill: Drill, id_seed: u64) -> Option<Self> {
        let run = Scratch::new(dir, drill.name()).ok()?;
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
        let mut ports = wire::service_ports(&opened, &Fixed::default(), clock.clone(), entropy);
        let sink = layout.data().join(SINK);
        let hook = Arc::new(HookedDestination::open(&sink, Box::new(|_, _, _| {})).ok()?);
        ports.destination = hook.clone();
        let compartment = load::cursor(&*opened.records).ok()?.compartment;
        Some(Self {
            run,
            layout,
            clock,
            opened,
            kernel: Kernel::new(ports, worker),
            hook,
            holder_sends: Vec::new(),
            appended: Vec::new(),
            compartment,
        })
    }

    pub(super) fn root(&self) -> &Path {
        self.run.path()
    }

    /// The snapshot's destination log counts `id` as one send of the holder, ahead of the hook's sends.
    pub(super) fn holder_sent(&mut self, id: OperationId) {
        self.holder_sends.push(id);
    }

    fn marker(&self) -> PathBuf {
        self.run.path().join(kill::MARKER)
    }

    pub(super) fn mark(&self) -> Result<(), Missed> {
        let made = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(self.marker());
        made.map(drop).map_err(|_| Missed)
    }

    pub(super) fn cursor(&self) -> Result<SourceCursor, Missed> {
        load::cursor(&*self.opened.records).map_err(|_| Missed)
    }

    pub(super) fn append(&mut self, arrival: &Arrival) -> Result<(), Missed> {
        let at = self.opened.spool.append(&setup::source(), arrival)?;
        self.appended.push((at, arrival.key().clone()));
        Ok(())
    }

    pub fn snapshot(&self) -> Result<Snapshot, Missed> {
        let records = &*self.opened.records;
        let at = records.now()?;
        let mut rows = Vec::new();
        for kind in RecordKind::ALL {
            rows.extend(records.scan(kind)?);
        }
        let source = setup::source();
        let stored = self.cursor()?.position;
        let acked = self.opened.spool.acked(&source)?;
        let through = |at: Position| self.appended.iter().filter(|(put, _)| *put <= at).count();
        let pushed = self.appended.iter().map(|(_, key)| key.clone()).collect();
        let log = SourceLog::new(source, pushed, through(stored), through(acked));
        let writes = held_writes(&self.layout.data().join(SINK))?;
        let destination = DestinationId::new(DESTINATION).map_err(|_| Missed)?;
        let mut sends = self.holder_sends.clone();
        sends.extend(self.hook.calls().into_iter().filter_map(|call| match call {
            Call::Deliver(operation) => Some(operation),
            Call::Lookup(_) | Call::Synced(_) => None,
        }));
        let sink = DestinationLog::new(destination, writes, sends);
        Ok(Snapshot::new(at, rows, [log], [sink]))
    }

    pub fn observe(&self, judge: &mut Judge) -> Result<(), Missed> {
        judge.step(self.snapshot()?);
        Ok(())
    }

    pub fn remove(self) -> bool {
        let marker = self.marker();
        drop((self.kernel, self.hook, self.opened));
        let unmarked = self.run.remove(&[marker], &[]);
        unmarked.is_ok() && load::removed(&self.run, self.compartment).is_ok()
    }
}

fn held_writes(sink: &Path) -> Result<Vec<HeldWrite>, Missed> {
    let text = fs::read_to_string(sink).map_err(|_| Missed)?;
    let lines = text
        .split_inclusive('\n')
        .filter(|line| line.ends_with('\n'));
    lines.map(held_write).collect::<Option<_>>().ok_or(Missed)
}

fn held_write(line: &str) -> Option<HeldWrite> {
    let (key, rest) = line.strip_prefix(r#"{"key":""#)?.split_at_checked(64)?;
    let hex = |byte: u8| matches!(byte, b'0'..=b'9' | b'a'..=b'f');
    if !rest.starts_with('"') || !key.bytes().all(hex) {
        return None;
    }
    let byte = |at: usize| u8::from_str_radix(&key[2 * at..2 * at + 2], 16).ok();
    let bytes: Vec<u8> = (0..32).map(byte).collect::<Option<_>>()?;
    let Ok(Key::Operation(operation)) = Key::from_bytes(RecordKind::Operation, &bytes) else {
        return None;
    };
    let (_, receipt) = line.strip_suffix("\"}\n")?.rsplit_once(r#""receipt":""#)?;
    Some(HeldWrite::new(operation, Receipt::new(receipt).ok()?))
}

pub(super) fn arrival(key: &str) -> Result<Arrival, Missed> {
    let delivery = DeliveryKey::new(key).map_err(|_| Missed)?;
    let kind = EventKind::new(KIND).map_err(|_| Missed)?;
    let payload = key.as_bytes().to_vec();
    Ok(Arrival::new(delivery, kind, Vec::new(), payload))
}

pub(super) fn taken(
    world: &mut World,
    judge: &mut Judge,
    key: &str,
    correlation: Option<CorrelationId>,
) -> Result<EventId, Missed> {
    let arrival = match correlation {
        Some(id) => arrival(key)?.with_correlation_id(id),
        None => arrival(key)?,
    };
    world.append(&arrival)?;
    world.observe(judge)?;
    let took = world.kernel.intake(&setup::source(), TAKE);
    world.observe(judge)?;
    took?.stored.first().copied().ok_or(Missed)
}

pub(super) fn draw(draws: &dyn Entropy, below: u64) -> u64 {
    (draws.next_u128() % u128::from(below)) as u64
}

pub(super) fn ended(drill: Drill, judge: &mut Judge, facts: &Facts) {
    if !(drill == Drill::KillAfterAccept && facts.unseen) {
        judge.end(drill.end());
    }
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
    let mut world = World::build(dir, drill, !seed)?;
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
    facts.missed |= played.is_err();
    ended(drill, &mut judge, &facts);
    Some(Played {
        world,
        judge,
        facts,
        seen,
    })
}

pub fn judge(drill: Drill, seed: u64, dir: &Path, recovery: Recovery, holder: &Path) -> Judged {
    let Some(played) = play(drill, seed, dir, recovery, holder) else {
        return Judged::unbuilt();
    };
    let mut judged = played.judge.judged(drill, played.facts);
    if judged.verdict() == Verdict::Pass {
        judged.facts.unbuilt = !played.world.remove();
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
    use std::fs::OpenOptions;
    use std::io::Write;

    use tod_core::ports::destination::Destination;
    use tod_core::predicates::HeldWrite;
    use tod_core::records::{
        ContentHash, DestinationId, EffectKind, Operation, OperationId, Receipt, ScopeId, Serves,
        TaskId, Timestamp,
    };

    use super::{DESTINATION, World, held_write};
    use crate::drill::Drill;
    use crate::serve::layout::SINK;
    use crate::stores::Scratch;

    #[test]
    fn the_snapshot_holds_each_complete_line_of_the_sink_as_a_held_write() {
        let binary = std::env::current_exe().expect("the test binary");
        let case = Scratch::new(binary.parent().unwrap(), "drill-sink").expect("a case");
        let world = World::build(case.path(), Drill::CancelWait, 5).expect("a world");
        let destination = DestinationId::new(DESTINATION).unwrap();
        let task = TaskId::mint(Timestamp::from_millis(1), 7).unwrap();
        let kind = EffectKind::new("post").unwrap();
        let id = OperationId::derive(world.compartment, task, Serves::Goal, &kind, &destination);
        let at = Timestamp::from_millis(1);
        let (hash, scope) = (ContentHash::of(b"x"), ScopeId::STORE);
        let operation = Operation::new(id, task, hash, destination, scope, world.compartment, at);
        let receipt = world
            .opened
            .sink
            .deliver(&operation, b"x")
            .expect("a write");
        assert_eq!(receipt, Receipt::new("line-1").unwrap());
        let sink = world.layout.data().join(SINK);
        let mut file = OpenOptions::new().append(true).open(&sink).unwrap();
        file.write_all(br#"{"key":"ab"#).expect("a torn line");
        let snapshot = world.snapshot().expect("a snapshot");
        let log = snapshot
            .destinations()
            .values()
            .next()
            .expect("the sink's log");
        assert_eq!(log.writes, [HeldWrite::new(id, receipt)]);
        assert!(log.sends.is_empty());
        let line = std::fs::read_to_string(&sink).unwrap();
        let first = line.split_inclusive('\n').next().unwrap();
        assert_eq!(held_write(first).map(|write| write.operation), Some(id));
        let upper = format!(
            "{}{}{}",
            &first[..8],
            first[8..72].to_uppercase(),
            &first[72..]
        );
        let unquoted = format!("{}{}", &first[..72], &first[73..]);
        for refused in [upper.as_str(), unquoted.as_str(), "{}\n"] {
            assert_eq!(held_write(refused), None, "{refused}");
        }
        assert!(world.remove(), "the run's names are removed");
        case.remove(&[], &[case.path().to_path_buf()])
            .expect("the case is removed");
    }
}
