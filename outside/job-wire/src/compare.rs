use std::collections::HashSet;

use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::ports::compute::Instance;
use tod_core::ports::sandbox::{ResourceHandle, ResourceKind};
use tod_core::records::{CorrelationId, TaskId, Timestamp};

use crate::rig::{Event, Subject};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Op {
    Provision {
        owner: u8,
        ahead: u64,
    },
    LostProvision {
        owner: u8,
        ahead: u64,
    },
    Held {
        owner: u8,
    },
    Release {
        instance: u64,
    },
    End {
        instance: u64,
    },
    Tick {
        millis: u64,
    },
    Submit {
        instance: u64,
        job: u8,
        command: u8,
    },
    Faulted {
        event: Event,
        instance: u64,
        job: u8,
    },
    Log {
        job: u8,
        from: u64,
        max: usize,
    },
    Probe {
        kind: u8,
        value: u64,
    },
    Recovery {
        kind: u8,
    },
    Append {
        job: u8,
        piece: u8,
    },
    Finish {
        job: u8,
    },
    Cut(bool),
}

pub const COMMANDS: [&[u8]; 5] = [b"\x01one", b"\x01two", b"", b"\x00", b"\x02\x01"];
pub const FROMS: [u64; 9] = [0, 1, 2, 3, 7, 4096, 4097, 1 << 32, u64::MAX];
pub const MAXES: [usize; 7] = [0, 1, 2, 5, 4096, 10_000, usize::MAX];
pub const AHEADS: [u64; 5] = [0, 1, 500, 1_000, 5_000];
pub const TICKS: [u64; 4] = [0, 1, 499, 1_000];
const EVENTS: [Event; 3] = [
    Event::LoseSubmitAnswer,
    Event::DropSubmit,
    Event::DeclineSubmit,
];

#[must_use]
pub fn piece(which: u8) -> Vec<u8> {
    match which % 4 {
        0 => b"ab".to_vec(),
        1 => b"\xff\0".to_vec(),
        2 => b"0123456789".to_vec(),
        _ => (0..5_000_u32).map(|n| (n % 251) as u8).collect(),
    }
}

pub struct Draws(u64);

impl Draws {
    #[must_use]
    pub const fn new(seed: u64) -> Self {
        Self(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1)
    }

    pub const fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }

    pub const fn below(&mut self, bound: u64) -> u64 {
        self.next() % bound
    }

    fn pick<T: Copy>(&mut self, from: &[T]) -> T {
        from[self.below(from.len() as u64) as usize]
    }
}

pub fn sequence(draws: &mut Draws, length: usize) -> Vec<Op> {
    let mut cut = false;
    let mut ops = Vec::with_capacity(length);
    for _ in 0..length {
        let owner = draws.below(3) as u8;
        let instance = draws.below(6);
        let job = draws.below(6) as u8;
        let op = match draws.below(20) {
            0..=2 => Op::Provision {
                owner,
                ahead: draws.pick(&AHEADS),
            },
            3 => Op::LostProvision {
                owner,
                ahead: draws.pick(&AHEADS),
            },
            4 => Op::Held { owner },
            5 => Op::Release { instance },
            6 => Op::End { instance },
            7 => Op::Tick {
                millis: draws.pick(&TICKS),
            },
            8..=10 => Op::Submit {
                instance,
                job,
                command: draws.below(COMMANDS.len() as u64) as u8,
            },
            11 if !cut => Op::Faulted {
                event: draws.pick(&EVENTS),
                instance,
                job,
            },
            11..=13 => Op::Log {
                job,
                from: draws.pick(&FROMS),
                max: draws.pick(&MAXES),
            },
            14 | 15 => Op::Probe {
                kind: draws.below(3) as u8,
                value: if draws.below(2) == 0 {
                    instance
                } else {
                    u64::from(job)
                },
            },
            16 => Op::Recovery {
                kind: draws.below(3) as u8,
            },
            17 => Op::Append {
                job,
                piece: draws.below(4) as u8,
            },
            18 => Op::Finish { job },
            _ => {
                cut = !cut;
                Op::Cut(cut)
            }
        };
        ops.push(op);
    }
    ops
}

fn kind<T>(answer: Result<T, PortError>) -> Result<T, PortErrorKind> {
    answer.map_err(|error| error.kind())
}

fn owner(n: u8) -> TaskId {
    TaskId::mint(Timestamp::from_millis(5), u128::from(n) + 1).expect("a time inside the id range")
}

#[must_use]
pub fn job(n: u8) -> CorrelationId {
    let minted = CorrelationId::mint(Timestamp::from_millis(7), u128::from(n) + 1);
    minted.expect("a time inside the id range")
}

fn digest(bytes: &[u8]) -> u64 {
    let step = |hash: u64, byte: &u8| (hash ^ u64::from(*byte)).wrapping_mul(0x0100_0000_01b3);
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, step)
}

pub fn play(subject: &Subject, ops: &[Op]) -> Vec<String> {
    let mut clock = 0_u64;
    let mut finished = HashSet::new();
    let mut lines = Vec::with_capacity(ops.len());
    let (compute, sandbox, controls) = (&subject.compute, &subject.sandbox, &subject.controls);
    for op in ops {
        let line = match *op {
            Op::Provision { owner: n, ahead } | Op::LostProvision { owner: n, ahead } => {
                if matches!(op, Op::LostProvision { .. }) {
                    controls.arm(Event::LoseProvisionAnswer);
                }
                let until = Timestamp::from_millis(clock + ahead);
                format!("{:?}", kind(compute.provision(owner(n), until)))
            }
            Op::Held { owner: n } => format!("{:?}", kind(compute.held(owner(n)))),
            Op::Release { instance } => {
                format!("{:?}", kind(compute.release(Instance::new(instance))))
            }
            Op::End { instance } => {
                controls.end(Instance::new(instance));
                "ended".to_owned()
            }
            Op::Tick { millis } => {
                clock += millis;
                "tick".to_owned()
            }
            Op::Submit {
                instance,
                job: n,
                command,
            } => {
                let command = COMMANDS[command as usize];
                let answer = sandbox.submit(Instance::new(instance), job(n), command);
                format!("{:?}", kind(answer))
            }
            Op::Faulted {
                event,
                instance,
                job: n,
            } => {
                controls.arm(event);
                let answer = sandbox.submit(Instance::new(instance), job(n), COMMANDS[0]);
                format!("{:?}", kind(answer))
            }
            Op::Log { job: n, from, max } => match kind(sandbox.log(job(n), from, max)) {
                Ok(log) => {
                    let (count, sum) = (log.bytes.len(), digest(&log.bytes));
                    format!("Ok({count} bytes, digest {sum:016x}, next {})", log.next)
                }
                Err(kind) => format!("Err({kind:?})"),
            },
            Op::Probe { kind, value } => {
                let handle = match kind {
                    0 => ResourceHandle::Job(job(value as u8)),
                    1 => ResourceHandle::Workspace(Instance::new(value)),
                    _ => ResourceHandle::Cache(Instance::new(value)),
                };
                format!("{:?}", sandbox.probe(handle))
            }
            Op::Recovery { kind } => {
                format!("{:?}", sandbox.recovery(ResourceKind::ALL[kind as usize]))
            }
            Op::Append {
                job: n,
                piece: which,
            } => {
                format!("appended {}", controls.append(job(n), &piece(which)))
            }
            Op::Finish { job: n } if finished.contains(&n) => "finished before".to_owned(),
            Op::Finish { job: n } => {
                let arrival = controls.finish(job(n), b"done");
                if arrival.is_some() {
                    finished.insert(n);
                }
                format!("{arrival:?}")
            }
            Op::Cut(cut) => {
                controls.cut(cut);
                "cut".to_owned()
            }
        };
        controls.set_clock(clock);
        lines.push(line);
    }
    lines
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Difference {
    pub sequence: usize,
    pub place: usize,
    pub op: Op,
    pub memory: String,
    pub other: String,
}

#[derive(Debug, Default)]
pub struct Report {
    pub sequences: usize,
    pub differ: usize,
    pub first: Option<Difference>,
    pub kinds: Vec<(String, usize)>,
}

fn name(op: &Op) -> String {
    let text = format!("{op:?}");
    let end = text.find([' ', '(']).unwrap_or(text.len());
    text[..end].to_owned()
}

/// `compare` counts each differing sequence once in `kinds`, under the operation kind that produced the first
/// mismatched answer.
pub fn compare(
    memory: &dyn Fn() -> Subject,
    other: &dyn Fn() -> Subject,
    seed: u64,
    sequences: usize,
    length: usize,
) -> Report {
    let mut draws = Draws::new(seed);
    let mut report = Report {
        sequences,
        ..Report::default()
    };
    for sequence_number in 0..sequences {
        let ops = sequence(&mut draws, length);
        let (left, right) = (play(&memory(), &ops), play(&other(), &ops));
        let Some(place) = (0..ops.len()).find(|&place| left[place] != right[place]) else {
            continue;
        };
        report.differ += 1;
        let kind = name(&ops[place]);
        match report.kinds.iter_mut().find(|(known, _)| *known == kind) {
            Some((_, count)) => *count += 1,
            None => report.kinds.push((kind, 1)),
        }
        report.first.get_or_insert_with(|| Difference {
            sequence: sequence_number,
            place,
            op: ops[place],
            memory: left[place].clone(),
            other: right[place].clone(),
        });
    }
    report
}
