//! `run` drives the adapter, or a variant of it, and the port's in-memory adapter with the same seeded call
//! sequences and reports the first call of each sequence whose answers differ.
//!
//! A sequence is 20 to 100 calls over five sources: pushes, reads, acknowledgements and, in a sequence over one
//! handle, the control that fails the next reads. A sequence over several handles also closes every handle
//! and opens new ones, and moves from one handle to another. A read's `after` and an acknowledgement's
//! `through` are the start, a position that a read or a push of the source returned, or a position outside
//! the caller's duty: past the source's last, another source's, or the greatest. Each sequence ends with a
//! read of every source from the start and a reading of its acknowledged position.

use std::fs;

use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::ports::intake::{Arrival, Batch, InMemoryIntake, Intake};
use tod_core::records::{Position, SourceId};

use crate::mutant::Mutant;
use crate::scratch::Scratch;
use crate::sequence::{self, Rng};
use crate::state::position;
use crate::{Durability, IntakeLog};

/// The calls of a run by kind and answer.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Totals {
    pub sequences: u64,
    pub pushes: u64,
    pub reads_answered: u64,
    pub reads_refused: u64,
    pub reads_failed: u64,
    pub arrivals_read: u64,
    pub acks: u64,
    /// The reads whose `after` is neither the start nor a position that a read of the source returned.
    pub reads_outside: u64,
    /// The acknowledgements whose `through` is neither the start nor a position that a read of the source
    /// returned.
    pub acks_outside: u64,
    pub armed: u64,
    pub reopens: u64,
    pub moves: u64,
    pub closing_reads: u64,
}

/// The first call of a sequence whose answers differ.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Difference {
    pub sequence: u64,
    /// The call's number in its sequence, from 1.
    pub call: usize,
    /// Whether the call lies inside the caller's duty.
    pub inside: bool,
    pub what: String,
    pub in_memory: String,
    pub adapter: String,
}

type Answer = Result<(Vec<Arrival>, u64), PortErrorKind>;

/// The positions of one source that the in-memory adapter's answers gave.
#[derive(Default)]
struct Seen {
    /// The positions that reads reached.
    read: Vec<u64>,
    /// The positions that pushes took.
    pushed: Vec<u64>,
}

/// One handle of the adapter that a run compares with the in-memory adapter.
pub trait Handle {
    fn intake(&self) -> &dyn Intake;

    /// # Errors
    ///
    /// `push` propagates the adapter's push errors unchanged.
    fn push(&self, source: &SourceId, arrival: Arrival) -> Result<Position, PortError>;

    /// # Errors
    ///
    /// `acked` propagates the adapter's errors unchanged.
    fn acked(&self, source: &SourceId) -> Result<Position, PortError>;

    /// Sets the next `reads` reads of `source` on this handle to fail.
    fn fail_next_reads(&self, source: &SourceId, reads: u64);
}

/// The adapter that a run compares with the in-memory adapter.
pub trait Subject {
    /// `create` makes a new store for one sequence and returns the base: its k-th position of a source is the
    /// base plus k.
    fn create(&mut self) -> u64;

    /// A further handle of the store that the last `create` made.
    fn open(&self) -> Box<dyn Handle>;

    /// The runner drops all handles before calling `remove` on the store from the last `create`.
    fn remove(&mut self);

    /// Whether a handle has the control `fail_next_reads`.
    fn fails(&self) -> bool;

    /// Whether the adapter answers the base where the in-memory adapter answers the start position: as the
    /// position an empty read of a source with no push reaches, and as that source's acknowledged position.
    fn base_is_start(&self) -> bool {
        false
    }
}

impl Handle for IntakeLog {
    fn intake(&self) -> &dyn Intake {
        self
    }

    fn push(&self, source: &SourceId, arrival: Arrival) -> Result<Position, PortError> {
        Self::push(self, source, arrival)
    }

    fn acked(&self, source: &SourceId) -> Result<Position, PortError> {
        Self::acked(self, source)
    }

    fn fail_next_reads(&self, source: &SourceId, reads: u64) {
        Self::fail_next_reads(self, source, reads);
    }
}

/// `Logs` makes one log of this crate's adapter, or of a variant of it, for each sequence.
struct Logs {
    scratch: Scratch,
    mutant: Option<Mutant>,
    base: u64,
}

impl Subject for Logs {
    fn create(&mut self) -> u64 {
        let path = self.scratch.log();
        drop(IntakeLog::create(&path, self.base, Durability::Unsynced).expect("a new log"));
        self.base
    }

    fn open(&self) -> Box<dyn Handle> {
        let path = self.scratch.log();
        Box::new(IntakeLog::opened(&path, Durability::Unsynced, self.mutant).expect("the log"))
    }

    fn remove(&mut self) {
        fs::remove_file(self.scratch.log()).expect("the sequence's log");
    }

    fn fails(&self) -> bool {
        true
    }
}

struct Pair<'a> {
    subject: &'a dyn Subject,
    base: u64,
    reference: InMemoryIntake,
    handles: Vec<Box<dyn Handle>>,
    current: usize,
}

fn kind_of<T>(answer: Result<T, PortError>) -> Result<T, PortErrorKind> {
    answer.map_err(|error| error.kind())
}

fn shown<T: std::fmt::Debug>(answer: &T) -> String {
    format!("{answer:?}")
}

fn brief(answer: &Answer) -> String {
    match answer {
        Ok((arrivals, at)) => {
            let keys: Vec<String> = arrivals
                .iter()
                .map(|arrival| {
                    let key = arrival.key().as_str();
                    let payload = arrival.payload();
                    format!(
                        "{}/{}/{}s{}{}/{}b{:02x?}",
                        &key[..key.len().min(4)],
                        &arrival.kind().as_str()[..1],
                        arrival.subjects().len(),
                        arrival.correlation_id().map_or("", |_| "c"),
                        arrival.task().map_or("", |_| "t"),
                        payload.len(),
                        &payload[..payload.len().min(2)]
                    )
                })
                .collect();
            format!("{} arrivals [{}] at {at}", arrivals.len(), keys.join(" "))
        }
        Err(kind) => format!("{kind:?}"),
    }
}

impl Pair<'_> {
    fn open(&self) -> Box<dyn Handle> {
        self.subject.open()
    }

    fn handle(&self) -> &dyn Handle {
        self.handles[self.current].as_ref()
    }

    /// The adapter's position for the in-memory adapter's `at`: the start and the greatest stay, and every
    /// other one stands the base higher.
    const fn up(&self, at: u64) -> u64 {
        match at {
            0 | u64::MAX => at,
            _ => at.saturating_add(self.base),
        }
    }

    /// The in-memory adapter's position for the adapter's `at`. A position at or below the base has none and
    /// maps to a number no sequence reaches.
    fn down(&self, at: u64) -> u64 {
        match at {
            0 | u64::MAX => at,
            _ if at > self.base => at - self.base,
            _ if at == self.base && self.subject.base_is_start() => 0,
            _ => u64::MAX - 1,
        }
    }

    fn fields(&self, batch: Result<Batch, PortError>, mine: bool) -> Answer {
        kind_of(batch).map(|batch| {
            let at = batch.position().get();
            let at = if mine { self.down(at) } else { at };
            (batch.arrivals().to_vec(), at)
        })
    }

    fn read(&self, source: &SourceId, after: u64, max: usize) -> (Answer, Answer) {
        let reference = self.reference.read(source, position(after), max);
        let mine = self
            .handle()
            .intake()
            .read(source, position(self.up(after)), max);
        (self.fields(reference, false), self.fields(mine, true))
    }
}

/// `differs` records the call where the two answers are unequal and no earlier call of the sequence was.
fn differs<T: PartialEq>(
    found: &mut Option<Difference>,
    inside: bool,
    what: String,
    answers: (&T, &T),
    brief: impl Fn(&T) -> String,
) {
    let (in_memory, adapter) = (brief(answers.0), brief(answers.1));
    if answers.0 != answers.1 && found.is_none() {
        *found = Some(Difference {
            sequence: 0,
            call: 0,
            inside,
            what,
            in_memory,
            adapter,
        });
    }
}

/// A read's `after` or an acknowledgement's `through` in the in-memory adapter's numbers, and whether it lies
/// inside the caller's duty: the start or a position that a read of the source returned.
fn place(rng: &mut Rng, seen: &[Seen], source: usize, acked: u64, inside: bool) -> (u64, bool) {
    let own = &seen[source];
    if inside {
        let at = if rng.chance(70) {
            rng.pick(&own.read).unwrap_or(0)
        } else {
            0
        };
        return (at, true);
    }
    let last = own.pushed.last().copied().unwrap_or(0);
    let at = match rng.below(100) {
        0..45 => rng.pick(&own.read).unwrap_or(0),
        45..62 => 0,
        62..74 => rng.pick(&own.pushed).unwrap_or(0),
        74..85 => last + 1 + rng.below(3),
        85..91 => {
            let other = &seen[rng.below(seen.len() as u64) as usize];
            rng.pick(&other.pushed).unwrap_or(1)
        }
        91..97 => acked.saturating_add(rng.below(2)),
        97..99 => 1 + rng.below(1 << 40),
        _ => u64::MAX,
    };
    (at, at == 0 || own.read.contains(&at))
}

/// One sequence over a new log at `path`. It returns the first call whose answers differ, with its number.
fn sequence(
    subject: &mut dyn Subject,
    inside_only: bool,
    seed: u64,
    totals: &mut Totals,
) -> Option<Difference> {
    let mut rng = Rng::new(seed);
    let base = subject.create();
    let fails = subject.fails();
    let mut pair = Pair {
        subject,
        base,
        reference: InMemoryIntake::new(),
        handles: Vec::new(),
        current: 0,
    };
    pair.handles.push(pair.open());
    let sources = sequence::sources();
    let mut seen: Vec<Seen> = sources.iter().map(|_| Seen::default()).collect();
    let one_handle = rng.chance(40);
    let calls = 20 + rng.below(81) as usize;
    let mut found = None;
    for call in 1..=calls {
        let index = match rng.below(10) {
            0..4 => 0,
            4..6 => 1,
            6 => 2,
            7 => 3,
            _ => 4,
        };
        let source = &sources[index];
        let draw = rng.below(100);
        match draw {
            0..35 => {
                let arrival = sequence::arrival(&mut rng);
                let reference = pair.reference.push(source, arrival.clone()).get();
                let mine = kind_of(pair.handle().push(source, arrival));
                let mine = mine.map(|at| pair.down(at.get()));
                seen[index].pushed.push(reference);
                totals.pushes += 1;
                let what = format!("push into source {index}");
                differs(&mut found, true, what, (&Ok(reference), &mine), shown);
            }
            35..77 => {
                let acked = pair.reference.acked(source).get();
                let (after, inside) = place(&mut rng, &seen, index, acked, inside_only);
                let max = sequence::max(&mut rng);
                let (reference, mine) = pair.read(source, after, max);
                match &reference {
                    Ok((arrivals, at)) => {
                        totals.reads_answered += 1;
                        totals.arrivals_read += arrivals.len() as u64;
                        seen[index].read.push(*at);
                    }
                    Err(PortErrorKind::Refused) => totals.reads_refused += 1,
                    Err(_) => totals.reads_failed += 1,
                }
                totals.reads_outside += u64::from(!inside);
                let what = format!("read of source {index} after {after} with max {max}");
                differs(&mut found, inside, what, (&reference, &mine), brief);
            }
            77..92 => {
                let acked = pair.reference.acked(source).get();
                let (through, inside) = place(&mut rng, &seen, index, acked, inside_only);
                let reference = kind_of(pair.reference.ack(source, position(through)));
                let raised = position(pair.up(through));
                let mine = kind_of(pair.handle().intake().ack(source, raised));
                totals.acks += 1;
                totals.acks_outside += u64::from(!inside);
                let what = format!("ack of source {index} through {through}");
                differs(&mut found, inside, what, (&reference, &mine), shown);
            }
            92..96 if one_handle && fails => {
                let reads = rng.below(3);
                pair.reference.fail_next_reads(source, reads);
                pair.handle().fail_next_reads(source, reads);
                totals.armed += 1;
            }
            92..96 if one_handle => {}
            92..96 => {
                pair.handles.clear();
                for _ in 0..=rng.below(3) {
                    pair.handles.push(pair.open());
                }
                pair.current = 0;
                totals.reopens += 1;
            }
            _ if one_handle => {}
            _ => {
                if pair.handles.len() < 3 && rng.chance(50) {
                    pair.handles.push(pair.open());
                }
                pair.current = rng.below(pair.handles.len() as u64) as usize;
                totals.moves += 1;
            }
        }
        if let Some(difference) = &mut found {
            difference.call = call;
            return found;
        }
    }
    for (index, source) in sources.iter().enumerate() {
        pair.reference.fail_next_reads(source, 0);
        pair.handle().fail_next_reads(source, 0);
        let (reference, mine) = pair.read(source, 0, usize::MAX);
        totals.closing_reads += 1;
        let what = format!("closing read of source {index}");
        differs(&mut found, true, what, (&reference, &mine), brief);
        let reference = pair.reference.acked(source).get();
        let mine = kind_of(pair.handle().acked(source)).map(|at| pair.down(at.get()));
        let what = format!("closing acknowledged position of source {index}");
        differs(&mut found, true, what, (&Ok(reference), &mine), shown);
    }
    if let Some(difference) = &mut found {
        difference.call = calls + 1;
    }
    found
}

/// Which positions a sequence passes as a read's `after` and an acknowledgement's `through`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Duty {
    /// The start and the positions that a read of the same source returned.
    Inside,
    /// Those, and positions outside the caller's duty.
    Any,
}

/// `run` drives `sequences` sequences under `seed`, each over a new log whose positions start from `base`, and
/// returns the calls it made and the first differing call of each sequence that has one. With `first_only` it
/// stops at the first sequence that differs.
///
/// # Panics
///
/// When a log cannot be made, opened or removed.
#[must_use]
pub fn run(
    seed: u64,
    sequences: u64,
    mutant: Option<Mutant>,
    (base, duty): (u64, Duty),
    first_only: bool,
) -> (Totals, Vec<Difference>) {
    let mut subject = Logs {
        scratch: Scratch::new("compare"),
        mutant,
        base,
    };
    run_over(&mut subject, seed, sequences, duty, first_only)
}

/// `run_over` is `run` over the adapter `subject`.
pub fn run_over(
    subject: &mut dyn Subject,
    seed: u64,
    sequences: u64,
    duty: Duty,
    first_only: bool,
) -> (Totals, Vec<Difference>) {
    let mut totals = Totals::default();
    let mut differences = Vec::new();
    for index in 1..=sequences {
        let seed = sequence::sequence_seed(seed, index);
        let found = sequence(subject, duty == Duty::Inside, seed, &mut totals);
        subject.remove();
        totals.sequences += 1;
        if let Some(mut difference) = found {
            difference.sequence = index;
            differences.push(difference);
            if first_only {
                break;
            }
        }
    }
    (totals, differences)
}
