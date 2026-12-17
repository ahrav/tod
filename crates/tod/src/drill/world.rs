use std::collections::BTreeSet;
use std::fs;
use std::io::{self, Write};
use std::path::Path;
use std::sync::Arc;

use tod_core::port_error::PortError;
use tod_core::ports::clock::{Clock, InMemoryClock};
use tod_core::ports::entropy::{Entropy, InMemoryEntropy};
use tod_core::ports::intake::Arrival;
use tod_core::ports::record_store::{Record, RecordKind, RecordStore, Versioned};
use tod_core::predicates::{DestinationLog, HeldWrite, Snapshot, SourceLog};
use tod_core::records::{
    CompartmentId, DeliveryKey, DestinationId, EventKind, Key, Position, Receipt, SourceCursor,
    Timestamp, WorkerId,
};
use tod_kernel::{Kernel, KernelError};
use tod_store_sqlite::HostClock;

use super::verdict::{Facts, Judge, Judged, Verdict, line};
use super::{Drill, Recovery, cancel_wait, stop_intake};
use crate::load;
use crate::serve::Stops;
use crate::serve::layout::{Layout, SINK};
use crate::serve::setup::{self, Opened};
use crate::serve::stop::Stop;
use crate::serve::wire::{self, Fixed};
use crate::stores::Scratch;

pub const DESTINATION: &str = "test";
pub const START: Timestamp = Timestamp::from_millis(1_767_225_600_000);
pub const KIND: &str = "drill";
pub const TAKE: usize = 64;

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
    pub clock: Arc<InMemoryClock>,
    opened: Opened,
    pub kernel: Kernel,
    appended: Vec<(Position, DeliveryKey)>,
    compartment: CompartmentId,
}

impl World {
    pub fn build(dir: &Path, drill: Drill, ids: u64) -> Option<Self> {
        let run = Scratch::new(dir, drill.name()).ok()?;
        let clock = Arc::new(InMemoryClock::new(START));
        let read = clock.clone();
        let store_clock: HostClock = Arc::new(move || read.now());
        let entropy = Arc::new(InMemoryEntropy::new(ids));
        let publish = BTreeSet::from([DestinationId::new(DESTINATION).ok()?]);
        let stops: Stops = Arc::new(|_: Stop<'_>| {});
        let layout = Layout::new(run.path()).ok()?;
        let ids: (&dyn Clock, &dyn Entropy) = (&*clock, &*entropy);
        let opened = setup::set_up(&layout, &store_clock, &publish, ids, &stops).ok()?;
        let worker = WorkerId::mint(START, entropy.next_u128())?;
        let ports = wire::service_ports(&opened, &Fixed::default(), clock.clone(), entropy);
        let compartment = cursor(&*opened.records).ok()?.compartment;
        Some(Self {
            run,
            layout,
            clock,
            opened,
            kernel: Kernel::new(ports, worker),
            appended: Vec::new(),
            compartment,
        })
    }

    pub fn cursor(&self) -> Result<SourceCursor, Missed> {
        cursor(&*self.opened.records)
    }

    pub fn append(&mut self, arrival: &Arrival) -> Result<(), Missed> {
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
        let sink = DestinationLog::new(destination, writes, Vec::new());
        Ok(Snapshot::new(at, rows, [log], [sink]))
    }

    pub fn observe(&self, judge: &mut Judge) -> Result<(), Missed> {
        judge.step(self.snapshot()?);
        Ok(())
    }

    pub fn remove(self) -> bool {
        drop((self.kernel, self.opened));
        load::removed(&self.run, self.compartment).is_ok()
    }
}

fn cursor(records: &dyn RecordStore) -> Result<SourceCursor, Missed> {
    let row = records.get(&Key::SourceCursor(setup::source()))?;
    match row.map(Versioned::into_record) {
        Some(Record::SourceCursor(cursor)) => Ok(cursor),
        _ => Err(Missed),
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
    let key = line.strip_prefix(r#"{"key":""#)?.get(..64)?;
    if !key.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    let byte = |at: usize| u8::from_str_radix(&key[2 * at..2 * at + 2], 16).ok();
    let bytes: Vec<u8> = (0..32).map(byte).collect::<Option<_>>()?;
    let Ok(Key::Operation(operation)) = Key::from_bytes(RecordKind::Operation, &bytes) else {
        return None;
    };
    let tail = line.strip_suffix("\"}\n")?;
    let (_, receipt) = tail.rsplit_once(r#""receipt":""#)?;
    Some(HeldWrite::new(operation, Receipt::new(receipt).ok()?))
}

pub fn arrival(key: &str) -> Result<Arrival, Missed> {
    let delivery = DeliveryKey::new(key).map_err(|_| Missed)?;
    let kind = EventKind::new(KIND).map_err(|_| Missed)?;
    Ok(Arrival::new(
        delivery,
        kind,
        Vec::new(),
        key.as_bytes().to_vec(),
    ))
}

pub fn draw(draws: &dyn Entropy, below: u64) -> u64 {
    (draws.next_u128() % u128::from(below)) as u64
}

pub struct Played {
    pub world: World,
    pub judge: Judge,
    pub facts: Facts,
}

pub fn play(drill: Drill, seed: u64, dir: &Path, recovery: Recovery) -> Option<Played> {
    let mut world = World::build(dir, drill, !seed)?;
    let (mut judge, draws) = (Judge::default(), InMemoryEntropy::new(seed));
    let facts = match drill {
        Drill::StopIntake => {
            let schedule = stop_intake::Schedule::draw(&draws);
            stop_intake::play(&mut world, &mut judge, &schedule, recovery)
        }
        Drill::CancelWait => {
            let schedule = cancel_wait::Schedule::draw(&draws);
            cancel_wait::play(&mut world, &mut judge, &schedule, recovery)
        }
    };
    Some(Played {
        world,
        judge,
        facts,
    })
}

pub fn judge(drill: Drill, seed: u64, dir: &Path, recovery: Recovery) -> Judged {
    let Some(played) = play(drill, seed, dir, recovery) else {
        return Judged::unbuilt();
    };
    let judged = played.judge.judged(drill, played.facts);
    if judged.verdict() != Verdict::Pass || played.world.remove() {
        return judged;
    }
    let facts = Facts {
        unbuilt: true,
        ..judged.facts
    };
    Judged { facts, ..judged }
}

pub fn run(
    drill: Drill,
    seed: u64,
    parent: &Path,
    recovery: Recovery,
    out: &mut dyn Write,
) -> io::Result<()> {
    let print = |out: &mut dyn Write, judged: &Judged| {
        writeln!(out, "{}", line(drill, seed, judged)).and_then(|()| out.flush())
    };
    let mut written = None;
    let _ = load::within(parent, |dir| {
        let judged = judge(drill, seed, dir, recovery);
        let done = print(out, &judged);
        let pass = judged.verdict() == Verdict::Pass && done.is_ok();
        written = Some(done);
        match pass {
            true => Ok(()),
            false => Err(io::Error::from(io::ErrorKind::Other)),
        }
    });
    written.unwrap_or_else(|| print(out, &Judged::unbuilt()))
}
