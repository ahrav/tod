use std::time::Duration;

use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::ports::runner::{InMemoryRunner, RunEnd, RunPoll, Runner, Submitted, SuiteScript};
use tod_core::records::{CorrelationId, TaskId, Timestamp};
use tod_core::run::RunReply;

use crate::further::Script;
use crate::rig::Rig;
use crate::{MakePeer, ThreadRunner};

pub const REST_BOUND: Duration = Duration::from_secs(5);

pub trait Subject: Runner {
    fn rests(&self) -> bool;
}

impl Subject for ThreadRunner {
    fn rests(&self) -> bool {
        self.rest(REST_BOUND)
    }
}

#[cfg(feature = "mutants")]
impl Subject for crate::broken::BrokenRunner {
    fn rests(&self) -> bool {
        self.rest(REST_BOUND)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    Submit(Result<Submitted, PortErrorKind>),
    Poll(Result<RunPoll, PortErrorKind>),
    Done(Result<(), PortErrorKind>),
}

fn kind<T>(answer: Result<T, PortError>) -> Result<T, PortErrorKind> {
    answer.map_err(|error| error.kind())
}

pub struct Draws(u64);

impl Draws {
    #[must_use]
    pub fn new(seed: u64, sequence: u64) -> Self {
        Self(
            seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ sequence.wrapping_mul(0xD1B5_4A32_D192_ED03),
        )
    }

    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut mixed = self.0;
        mixed = (mixed ^ (mixed >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        mixed = (mixed ^ (mixed >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        mixed ^ (mixed >> 31)
    }

    fn below(&mut self, bound: u64) -> u64 {
        self.next() % bound
    }
}

fn id(draw: u128) -> CorrelationId {
    CorrelationId::mint(Timestamp::from_millis(0), draw).expect("time 0 lies inside the id range")
}

fn task(millis: u64, draw: u128) -> TaskId {
    TaskId::mint(Timestamp::from_millis(millis), draw).expect("a time inside the id range")
}

fn script(draws: &mut Draws) -> Option<Script> {
    let asks = u32::try_from(draws.below(3)).expect("below 3") + 1;
    Some(match draws.below(10) {
        0..=2 => Script::Suite(SuiteScript::Echo { asks }),
        3 | 4 => Script::Suite(SuiteScript::AskThenHang),
        5 | 6 => Script::Digest { asks: asks * 3 },
        7 | 8 => Script::Kinds,
        _ => return None,
    })
}

fn reply(draws: &mut Draws) -> RunReply {
    match draws.below(10) {
        0..=4 => RunReply::Correlation(id(0x900 + u128::from(draws.below(2)))),
        5 | 6 => RunReply::Stepped,
        7 | 8 => RunReply::Model(vec![9; 40]),
        _ => RunReply::Model(vec![3; 5000]),
    }
}

fn number(draws: &mut Draws, asked: u64) -> u64 {
    match draws.below(20) {
        0..=10 => asked,
        11 | 12 => asked + 1,
        13 | 14 => 1,
        15 => 0,
        16 => asked.saturating_sub(4),
        17 => asked + (1 << 32),
        _ => draws.below(6),
    }
}

#[derive(Debug, Clone)]
pub struct Difference {
    pub sequence: u64,
    pub call: u64,
    pub what: String,
    pub theirs: Outcome,
    pub mine: Outcome,
    pub unread_exit: bool,
}

#[derive(Debug, Default)]
pub struct Tally {
    pub sequences: u64,
    pub submits: u64,
    pub polls: u64,
    pub answers: u64,
    pub stops: u64,
    pub differing: u64,
    pub unread_exit: u64,
    pub differing_sequences: u64,
    pub asked: u64,
    pub idle: u64,
    pub ended: u64,
    pub accepted: u64,
    pub first: Option<Difference>,
    pub first_undeclared: Option<Difference>,
}

fn exited_at_the_reference(
    reference: &InMemoryRunner,
    run: CorrelationId,
    tasks: &[TaskId],
) -> bool {
    let exited = Ok(RunPoll::Ended(RunEnd::Exited));
    tasks
        .iter()
        .any(|task| reference.poll(run, *task) == exited)
}

fn unread_exit(theirs: &Outcome, mine: &Outcome) -> bool {
    let stopped = Outcome::Poll(Ok(RunPoll::Ended(RunEnd::Stopped)));
    let exited = Outcome::Poll(Ok(RunPoll::Ended(RunEnd::Exited)));
    let refused = Outcome::Done(Err(PortErrorKind::Refused));
    (*theirs == exited && *mine == stopped)
        || (*theirs == refused && *mine == Outcome::Done(Ok(())))
}

/// `drive` makes one sequence of calls from `seed` and `sequence` on a fresh in-memory runner and a fresh
/// subject, and returns each call whose two answers differ. With `rest`, it waits before each call until the
/// subject's peers rest.
pub fn drive(
    seed: u64,
    sequence: u64,
    subject_of: &dyn Fn(Box<MakePeer>) -> Box<dyn Subject>,
    rest: bool,
    tally: &mut Tally,
) -> Vec<Difference> {
    let mut draws = Draws::new(seed, sequence);
    let (their_rig, my_rig) = (Rig::default(), Rig::default());
    let reference = InMemoryRunner::default();
    reference.on_submit(their_rig.scripted_factory());
    let subject = subject_of(my_rig.thread_factory());
    let ids = [1, 2, 3].map(id);
    let tasks = [task(5, 1), task(5, 2), task(6, 1)];
    let mut asked = [0; 3];
    let mut owners = [None; 3];
    let mut pending = [false; 3];
    let mut found = Vec::new();
    let calls = 12 + draws.below(29);
    tally.sequences += 1;
    for call in 0..calls {
        let at = usize::try_from(draws.below(3)).expect("below 3");
        let run = ids[at];
        let mut owner = match draws.below(20) {
            0..=14 => tasks[0],
            15..=17 => tasks[1],
            _ => tasks[2],
        };
        let mut roll = draws.below(100);
        let mut forced = false;
        if draws.below(2) == 0
            && let Some(task) = owners[at]
        {
            owner = task;
            forced = pending[at];
            roll = if forced { 60 } else { 30 };
        }
        if rest {
            assert!(
                subject.rests(),
                "every peer of the subject rests within the bound"
            );
        }
        let (what, theirs, mine) = match roll {
            0..=19 => {
                let script = script(&mut draws);
                their_rig.set(script);
                my_rig.set(script);
                let theirs = Outcome::Submit(kind(reference.submit(run, owner)));
                if theirs == Outcome::Submit(Ok(Submitted::New)) {
                    owners[at] = Some(owner);
                }
                let mine = Outcome::Submit(kind(subject.submit(run, owner)));
                their_rig.set(None);
                my_rig.set(None);
                tally.submits += 1;
                (format!("submit with {script:?}"), theirs, mine)
            }
            20..=54 => {
                let theirs = kind(reference.poll(run, owner));
                pending[at] = matches!(theirs, Ok(RunPoll::Asked { .. }));
                match &theirs {
                    Ok(RunPoll::Asked { seq, .. }) => {
                        asked[at] = *seq;
                        tally.asked += 1;
                    }
                    Ok(RunPoll::Idle) => tally.idle += 1,
                    Ok(RunPoll::Ended(_)) => tally.ended += 1,
                    Err(_) => {}
                }
                let mine = Outcome::Poll(kind(subject.poll(run, owner)));
                tally.polls += 1;
                ("poll".to_owned(), Outcome::Poll(theirs), mine)
            }
            55..=84 => {
                let seq = if forced {
                    asked[at]
                } else {
                    number(&mut draws, asked[at])
                };
                let reply = reply(&mut draws);
                let what = format!("answer {seq} with {}", brief(&reply));
                let theirs = Outcome::Done(kind(reference.answer(run, owner, seq, reply.clone())));
                tally.accepted += u64::from(theirs == Outcome::Done(Ok(())));
                pending[at] &= theirs != Outcome::Done(Ok(()));
                let mine = Outcome::Done(kind(subject.answer(run, owner, seq, reply)));
                tally.answers += 1;
                (what, theirs, mine)
            }
            _ => {
                let theirs = Outcome::Done(kind(reference.stop(run, owner)));
                let mine = Outcome::Done(kind(subject.stop(run, owner)));
                tally.stops += 1;
                ("stop".to_owned(), theirs, mine)
            }
        };
        if theirs != mine {
            let unread_exit =
                unread_exit(&theirs, &mine) && exited_at_the_reference(&reference, run, &tasks);
            let what = format!(
                "{what} under id {} for task {}",
                at + 1,
                task_name(owner, &tasks)
            );
            found.push(Difference {
                sequence,
                call,
                what,
                theirs,
                mine,
                unread_exit,
            });
        }
    }
    tally.differing += found.len() as u64;
    tally.unread_exit += found.iter().filter(|found| found.unread_exit).count() as u64;
    tally.differing_sequences += u64::from(!found.is_empty());
    if tally.first.is_none() {
        tally.first = found.first().cloned();
    }
    if tally.first_undeclared.is_none() {
        tally.first_undeclared = found.iter().find(|found| !found.unread_exit).cloned();
    }
    found
}

fn brief(reply: &RunReply) -> String {
    match reply {
        RunReply::Model(bytes) => format!("Model of {} bytes", bytes.len()),
        RunReply::Correlation(id) => format!("Correlation {}", id.to_bytes()[15] & 1),
        other => format!("{other:?}"),
    }
}

fn task_name(task: TaskId, tasks: &[TaskId]) -> usize {
    tasks
        .iter()
        .position(|known| *known == task)
        .map_or(0, |at| at + 1)
}
