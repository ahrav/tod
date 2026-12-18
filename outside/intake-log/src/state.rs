//! What one handle holds in memory: every source's deliveries with their positions and its acknowledged
//! position. A `Mutant` replaces single steps of `push`, `ack` and `read`.

use std::collections::BTreeMap;

use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::ports::intake::{Arrival, Batch};
use tod_core::records::{CorrelationId, DeliveryKey, Position, SourceId, TaskId};

use crate::mutant::Mutant;

#[derive(Default)]
struct Source {
    /// The deliveries with their positions, rising.
    deliveries: Vec<(u64, Arrival)>,
    /// The last position a push took, 0 before the first push.
    last: u64,
    /// The acknowledged position, 0 for the start.
    acked: u64,
    /// The source's first arrival, which `Mutant::KindOfFirst` and `Mutant::KeyOfFirst` read.
    first: Option<Arrival>,
    /// The advancing acknowledgements, which `Mutant::FirstAckOnly` counts.
    acks: u64,
}

pub(crate) struct State {
    base: u64,
    mutant: Option<Mutant>,
    sources: BTreeMap<String, Source>,
    /// The reads of each source that `fail_next_reads` set to fail.
    armed: BTreeMap<String, u64>,
    /// The last position any source took, which `Mutant::CountsAcrossSources` numbers from.
    count: u64,
    /// The reads of this handle, which `Mutant::EverySecondReadEmpty` counts.
    reads: u64,
    /// The source, `after`, `max` and end of the read before, which `Mutant::SecondReadMovesOn` compares.
    previous: Option<(String, u64, usize, u64)>,
    /// The payload last pushed under each key, which `Mutant::PayloadOfSameKey` reads.
    payloads: BTreeMap<DeliveryKey, Vec<u8>>,
}

/// The answer of a read and the position that a variant acknowledged through while it read.
pub(crate) struct Read {
    pub answer: Result<Batch, PortError>,
    pub acked: Option<u64>,
}

pub(crate) fn position(value: u64) -> Position {
    Position::new(value).unwrap_or(Position::START)
}

fn refused(detail: &str) -> PortError {
    PortError::new(PortErrorKind::Refused, detail)
}

const PAST: &str = "the read's position lies past every position the source has reached";

impl State {
    pub fn new(base: u64, mutant: Option<Mutant>) -> Self {
        Self {
            base,
            mutant,
            sources: BTreeMap::new(),
            armed: BTreeMap::new(),
            count: 0,
            reads: 0,
            previous: None,
            payloads: BTreeMap::new(),
        }
    }

    fn name(&self, source: &SourceId) -> String {
        let name = source.as_str();
        match self.mutant {
            Some(Mutant::OneLogForAll) => String::new(),
            Some(Mutant::SourceCutAt16) => name[..name.floor_char_boundary(16)].to_owned(),
            Some(Mutant::SourceFoldsCase) => name.to_ascii_lowercase(),
            _ => name.to_owned(),
        }
    }

    pub fn acked(&self, source: &SourceId) -> u64 {
        self.sources
            .get(&self.name(source))
            .map_or(0, |held| held.acked)
    }

    pub fn last(&self, source: &SourceId) -> u64 {
        self.sources
            .get(&self.name(source))
            .map_or(0, |held| held.last)
    }

    pub fn fail_next_reads(&mut self, source: &SourceId, reads: u64) {
        self.armed.insert(self.name(source), reads);
    }

    fn floor(&self) -> u64 {
        match self.mutant {
            Some(Mutant::CountsAcrossSources) => self.count.max(self.base),
            _ => self.base,
        }
    }

    /// Whether the source's last position is the last a `u64` holds, so a push has no position to take.
    pub fn exhausted(&self, source: &SourceId) -> bool {
        self.last(source).max(self.floor()) == u64::MAX
    }

    /// `push` appends a delivery and returns its position, the source's last position plus one, from the base
    /// plus one. The caller checks `exhausted` first.
    pub fn push(&mut self, source: &SourceId, arrival: Arrival) -> u64 {
        let (mutant, floor) = (self.mutant, self.floor());
        if mutant == Some(Mutant::PayloadOfSameKey) {
            self.payloads
                .insert(arrival.key().clone(), arrival.payload().to_vec());
        }
        let held = self.sources.entry(self.name(source)).or_default();
        let arrival = stored(mutant, &arrival, held.first.as_ref());
        held.first.get_or_insert_with(|| arrival.clone());
        if matches!(
            mutant,
            Some(Mutant::DropsRepeatOfPendingKey | Mutant::RepeatReplacesPending)
        ) {
            let acked = held.acked;
            let pending = held
                .deliveries
                .iter_mut()
                .find(|(at, pending)| *at > acked && pending.key() == arrival.key());
            if let Some((at, pending)) = pending {
                if mutant == Some(Mutant::RepeatReplacesPending) {
                    *pending = arrival;
                }
                return *at;
            }
        }
        if mutant == Some(Mutant::RestartsWhenDrained) && held.last > 0 && held.acked >= held.last {
            held.deliveries.clear();
            (held.last, held.acked) = (0, 0);
        }
        let position = held.last.max(floor).saturating_add(1);
        held.last = position;
        self.count = self.count.max(position);
        let (from, place) = match mutant {
            Some(Mutant::OrderByKey) => {
                let place = held
                    .deliveries
                    .partition_point(|(_, earlier)| earlier.key() <= arrival.key());
                (0, place)
            }
            Some(Mutant::NewestFirst) => {
                let acked = held.acked;
                (held.deliveries.partition_point(|(at, _)| *at <= acked), 0)
            }
            _ => {
                held.deliveries.push((position, arrival));
                return position;
            }
        };
        let (mut positions, mut arrivals): (Vec<u64>, Vec<Arrival>) =
            held.deliveries.drain(from..).unzip();
        positions.push(position);
        arrivals.insert(place, arrival);
        let taken = positions[place];
        held.deliveries.extend(positions.into_iter().zip(arrivals));
        taken
    }

    /// Whether `Mutant::AckPastLastRefused` refuses this acknowledgement.
    pub fn refuses_ack(&self, source: &SourceId, through: u64) -> bool {
        self.mutant == Some(Mutant::AckPastLastRefused) && through > self.last(source)
    }

    /// `ack` raises the source's acknowledged position to `through` where `through` is above it.
    pub fn ack(&mut self, source: &SourceId, through: u64) {
        let (mutant, base) = (self.mutant, self.base);
        if mutant == Some(Mutant::AckKeepsNothing) {
            return;
        }
        let name = self.name(source);
        if mutant == Some(Mutant::AckReachesAll) {
            for held in self.sources.values_mut() {
                held.acked = held.acked.max(through);
            }
        }
        let held = self.sources.entry(name).or_default();
        let advances = through > held.acked;
        match mutant {
            Some(Mutant::AckPastLastClamped) => held.acked = held.acked.max(through.min(held.last)),
            Some(Mutant::AckMovesBack) => held.acked = through,
            Some(Mutant::AckAtStartResets) if through == 0 => held.acked = 0,
            Some(Mutant::AckOneLess) if advances => held.acked = held.acked.max(through - 1),
            Some(Mutant::AckOneMore) if advances => held.acked = through.saturating_add(1),
            Some(Mutant::RepeatedAckAdvances) if through == held.acked && through > 0 => {
                held.acked = through.saturating_add(1);
            }
            Some(Mutant::FirstAckOnly) if advances => {
                held.acks += 1;
                if held.acks == 1 {
                    held.acked = through;
                }
            }
            Some(Mutant::AckIgnoresTheLast) if held.last > 0 && through >= held.last => {}
            Some(Mutant::RenumbersAfterAck) if advances => {
                held.deliveries.retain(|(at, _)| *at > through);
                renumber(held, base);
            }
            Some(Mutant::AckOneLess | Mutant::AckOneMore | Mutant::FirstAckOnly) => {}
            _ if advances => held.acked = through,
            _ => {}
        }
    }

    /// `Mutant::RenumbersAtOpen` runs this behind an open's replay.
    pub fn renumber_at_open(&mut self) {
        let base = self.base;
        for held in self.sources.values_mut() {
            let acked = held.acked;
            held.deliveries.retain(|(at, _)| *at > acked);
            renumber(held, base);
        }
    }

    /// `read` answers an armed failure first, refuses an `after` above both the source's last position and its
    /// acknowledged position, and otherwise returns up to `max` deliveries above the greater of `after` and the
    /// acknowledged position.
    pub fn read(&mut self, source: &SourceId, after: u64, max: usize) -> Read {
        let mutant = self.mutant;
        let name = self.name(source);
        self.reads += 1;
        let known = self.sources.contains_key(&name);
        let mut held = self.sources.remove(&name).unwrap_or_default();
        let mut side = None;
        let armed = self.armed.get_mut(&name).filter(|left| **left > 0);
        let answer = if let Some(left) = armed {
            *left -= 1;
            match mutant {
                Some(Mutant::FailedReadAcks) if after > held.acked => {
                    held.acked = after;
                    side = Some(after);
                }
                Some(Mutant::FailedReadDropsFirst) => {
                    let acked = held.acked;
                    if let Some(first) = held.deliveries.iter().position(|(at, _)| *at > acked) {
                        held.deliveries.remove(first);
                    }
                }
                _ => {}
            }
            let detail = "the read was set to fail";
            Err(PortError::new(PortErrorKind::Unavailable, detail))
        } else {
            self.answer(&name, known, &mut held, &mut side, after, max)
        };
        if known || held.acked > 0 {
            self.sources.insert(name, held);
        }
        Read {
            answer,
            acked: side,
        }
    }

    fn answer(
        &mut self,
        name: &str,
        known: bool,
        held: &mut Source,
        side: &mut Option<u64>,
        after: u64,
        max: usize,
    ) -> Result<Batch, PortError> {
        let mutant = self.mutant;
        let (last, acked) = (held.last, held.acked);
        let reached = last.max(acked);
        if mutant == Some(Mutant::RefusesUnknownSource) && !known {
            return Err(refused(
                "the source holds no delivery and no acknowledgement",
            ));
        }
        if mutant == Some(Mutant::RefusesBelowAck) && after < acked {
            return Err(refused(
                "the read's position lies below the acknowledged position",
            ));
        }
        let at_last = mutant == Some(Mutant::RefusesAtLast) && after > 0 && after == reached;
        if after > reached || at_last {
            return match mutant {
                Some(Mutant::NeverRefuses) => Ok(batch(after, Vec::new())),
                Some(Mutant::RefusedAsUnavailable) => {
                    Err(PortError::new(PortErrorKind::Unavailable, PAST))
                }
                Some(Mutant::RefusedReadAcks) => {
                    held.acked = after;
                    *side = Some(after);
                    Err(refused(PAST))
                }
                _ => Err(refused(PAST)),
            };
        }
        let mut start = after.max(acked);
        match (mutant, &self.previous) {
            (Some(Mutant::IgnoresAck), _) => start = after,
            (Some(Mutant::IgnoresAfter), _) => start = acked,
            (Some(Mutant::StartsAtAfter), _) if after > acked => start = after - 1,
            (Some(Mutant::StartsAfterLesser), _) => start = after.min(acked),
            (Some(Mutant::SecondReadMovesOn), Some((before, a, m, end)))
                if before == name && *a == after && *m == max =>
            {
                start = start.max(*end);
            }
            _ => {}
        }
        let take = match mutant {
            Some(Mutant::OneMoreThanMax) => max.saturating_add(1),
            Some(Mutant::IgnoresMax) => usize::MAX,
            Some(Mutant::NoneIsOne) if max == 0 => 1,
            Some(Mutant::MaxAboveSixIsUnbounded) if max > 6 => usize::MAX,
            Some(Mutant::EverySecondReadEmpty) if self.reads.is_multiple_of(2) => 0,
            Some(Mutant::EmptyBelowAck) if after < acked => 0,
            Some(Mutant::EmptyAtMaxOne) if max == 1 => 0,
            Some(Mutant::MaxKeptIn32Bits) => max & 0xffff_ffff,
            Some(Mutant::PageOfOne) => max.min(1),
            Some(Mutant::PageOfTwo) => max.min(2),
            _ => max,
        };
        let first = held.deliveries.partition_point(|(at, _)| *at <= start)
            + usize::from(mutant == Some(Mutant::SkipsOne));
        let kept = |index: usize, at: u64| match mutant {
            Some(Mutant::HoldsBackTheLast) => at != last,
            Some(Mutant::SkipsEveryEighth) => !(index + 1).is_multiple_of(8),
            _ => true,
        };
        let mut entries: Vec<(u64, Arrival)> = held
            .deliveries
            .iter()
            .enumerate()
            .skip(first)
            .filter(|(index, (at, _))| kept(*index, *at))
            .take(take)
            .map(|(_, entry)| entry.clone())
            .collect();
        match mutant {
            Some(Mutant::SwapsInLongBatch) if entries.len() >= 7 => {
                let end = entries.len() - 1;
                let (earlier, later) = (entries[end - 1].1.clone(), entries[end].1.clone());
                (entries[end - 1].1, entries[end].1) = (later, earlier);
            }
            Some(Mutant::ReachesOnePast) => {
                for entry in &mut entries {
                    entry.0 = entry.0.saturating_add(1);
                }
            }
            Some(Mutant::ReachesSourceLast) => {
                if let Some(entry) = entries.last_mut() {
                    entry.0 = last;
                }
            }
            Some(Mutant::PayloadOfSameKey) => {
                for (_, arrival) in &mut entries {
                    if let Some(payload) = self.payloads.get(arrival.key()) {
                        *arrival = rebuilt(arrival, arrival.subjects().to_vec(), payload.clone());
                    }
                }
            }
            _ => {}
        }
        if entries.is_empty() {
            start = match mutant {
                Some(Mutant::EmptyReadAtStart) => 0,
                Some(Mutant::EmptyReadAtAck) => acked,
                Some(Mutant::EmptyReadAtAfter) => after,
                Some(Mutant::EmptyReadAtLast) if last > 0 => last,
                _ => start,
            };
            if mutant == Some(Mutant::EmptyReadAcks) && after > acked {
                held.acked = after;
                *side = Some(after);
            }
        } else {
            // A variant's entries can stand at or below its start; the batch then starts below its first.
            start = start.min(entries[0].0 - 1);
        }
        let end = entries.last().map_or(start, |entry| entry.0);
        match mutant {
            Some(Mutant::ReadAcks) if end > acked => {
                held.acked = end;
                *side = Some(end);
            }
            Some(Mutant::FullReadAcks) if end == last && last > acked && !entries.is_empty() => {
                held.acked = last;
                *side = Some(last);
            }
            Some(Mutant::ReadDropsFirst) => {
                if let Some((gone, _)) = entries.first() {
                    held.deliveries.retain(|(at, _)| at != gone);
                }
            }
            _ => {}
        }
        self.previous = Some((name.to_owned(), after, max, end));
        Ok(batch(start, entries))
    }
}

fn batch(start: u64, entries: Vec<(u64, Arrival)>) -> Batch {
    let entries = entries
        .into_iter()
        .map(|(at, arrival)| (position(at), arrival))
        .collect();
    Batch::new(position(start), entries).expect("positions that rise from the read's start")
}

fn renumber(held: &mut Source, base: u64) {
    for (index, entry) in held.deliveries.iter_mut().enumerate() {
        entry.0 = base + 1 + index as u64;
    }
    held.last = base + held.deliveries.len() as u64;
    held.acked = 0;
}

fn rebuilt(
    arrival: &Arrival,
    subjects: Vec<tod_core::records::SubjectId>,
    payload: Vec<u8>,
) -> Arrival {
    with_ids(
        Arrival::new(
            arrival.key().clone(),
            arrival.kind().clone(),
            subjects,
            payload,
        ),
        arrival.correlation_id(),
        arrival.task(),
    )
}

fn with_ids(
    mut arrival: Arrival,
    correlation: Option<CorrelationId>,
    task: Option<TaskId>,
) -> Arrival {
    if let Some(id) = correlation {
        arrival = arrival.with_correlation_id(id);
    }
    if let Some(id) = task {
        arrival = arrival.with_task(id);
    }
    arrival
}

/// The arrival as a variant keeps it; the adapter keeps it as pushed.
fn stored(mutant: Option<Mutant>, arrival: &Arrival, first: Option<&Arrival>) -> Arrival {
    let Some(mutant) = mutant else {
        return arrival.clone();
    };
    let mut key = arrival.key().clone();
    let mut kind = arrival.kind().clone();
    let mut subjects = arrival.subjects().to_vec();
    let mut payload = arrival.payload().to_vec();
    let (mut correlation, mut task) = (arrival.correlation_id(), arrival.task());
    match mutant {
        Mutant::DropsSubjects => subjects.clear(),
        Mutant::DropsCorrelation => correlation = None,
        Mutant::DropsTask => task = None,
        Mutant::PayloadCutAtNul => {
            let end = payload.iter().position(|byte| *byte == 0);
            payload.truncate(end.unwrap_or(payload.len()));
        }
        Mutant::PayloadLossyUtf8 => {
            payload = String::from_utf8_lossy(&payload).into_owned().into_bytes()
        }
        Mutant::PayloadCrlfToLf => {
            let mut kept = Vec::with_capacity(payload.len());
            for (index, byte) in payload.iter().enumerate() {
                if !(*byte == b'\r' && payload.get(index + 1) == Some(&b'\n')) {
                    kept.push(*byte);
                }
            }
            payload = kept;
        }
        Mutant::PayloadTrimmed => {
            let end = payload.trim_ascii_end().len();
            payload.truncate(end);
        }
        Mutant::PayloadLengthInOneByte => payload.truncate(payload.len() % 256),
        Mutant::EmptyPayloadReadsAsZero if payload.is_empty() => payload.push(0),
        Mutant::SubjectsAsSet => {
            subjects.sort_unstable();
            subjects.dedup();
        }
        Mutant::SubjectsReversed => subjects.reverse(),
        Mutant::KeepsTwoSubjects => subjects.truncate(2),
        Mutant::KindOfFirst => kind = first.map_or(kind, |first| first.kind().clone()),
        Mutant::KeyOfFirst => key = first.map_or(key, |first| first.key().clone()),
        Mutant::CorrelationNeedsTask if task.is_none() => correlation = None,
        Mutant::TaskNeedsCorrelation if correlation.is_none() => task = None,
        Mutant::SwapsCorrelationAndTask => {
            let moved = |bytes: [u8; 16]| format!("{:032x}", u128::from_be_bytes(bytes));
            (correlation, task) = (
                task.and_then(|id| moved(id.to_bytes()).parse().ok()),
                correlation.and_then(|id| moved(id.to_bytes()).parse().ok()),
            );
        }
        Mutant::LongKeyCut if key.as_str().len() > 64 => {
            let text = key.as_str();
            key = DeliveryKey::new(&text[..text.floor_char_boundary(64)]).expect("a shorter key");
        }
        _ => {}
    }
    with_ids(
        Arrival::new(key, kind, subjects, payload),
        correlation,
        task,
    )
}
