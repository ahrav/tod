//! The seed and index determine the call sequence.

use tod_core::records::{
    CompartmentId, ContentHash, DestinationId, EffectKind, Operation, OperationId, OperationState,
    ScopeId, Serves, SubjectId, TaskId, Timestamp,
};

/// SplitMix64.
#[derive(Debug, Clone)]
pub struct Rng(u64);

impl Rng {
    #[must_use]
    pub fn new(seed: u64, index: u64) -> Self {
        let mut rng = Self(seed ^ index.wrapping_mul(0x9e37_79b9_7f4a_7c15));
        rng.draw();
        rng
    }

    pub fn draw(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut mixed = self.0;
        mixed = (mixed ^ (mixed >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        mixed = (mixed ^ (mixed >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        mixed ^ (mixed >> 31)
    }

    pub fn below(&mut self, bound: u64) -> u64 {
        self.draw() % bound
    }

    fn index(&mut self, length: usize) -> usize {
        self.below(length as u64) as usize
    }
}

#[derive(Debug, Clone)]
pub enum Call {
    Deliver {
        record: Operation,
        payload: usize,
        handle: usize,
    },
    Lookup {
        record: Operation,
        handle: usize,
    },
    Reopen,
}

#[derive(Debug, Clone)]
pub struct Sequence {
    pub payloads: Vec<Vec<u8>>,
    pub operations: Vec<(DestinationId, OperationId)>,
    pub calls: Vec<Call>,
}

const MINT: &str = "a time inside the id range";

fn destination(rng: &mut Rng) -> DestinationId {
    let text = match rng.below(6) {
        0 | 1 => "tracker".to_owned(),
        2 => "mail".to_owned(),
        3 => "d".repeat(DestinationId::MAX_LEN),
        4 => "r\u{e9}clamations \u{2192} \u{1f4ee}\n\0".to_owned(),
        _ => format!("sink-{}", rng.below(4)),
    };
    DestinationId::new(&text).expect("a valid destination")
}

fn payload(rng: &mut Rng, earlier: &[Vec<u8>]) -> Vec<u8> {
    let length = match rng.below(12) {
        0 => 0,
        1..=4 => rng.below(40) as usize,
        5 | 6 => rng.below(600) as usize,
        7 => 4090 + rng.below(12) as usize,
        8 => 65_530 + rng.below(12) as usize,
        9 => rng.below(150_000) as usize,
        _ => {
            if let Some(base) = earlier.last() {
                let mut longer = base.clone();
                longer.push(rng.draw() as u8);
                return longer;
            }
            1
        }
    };
    let text = rng.below(3) == 0;
    (0..length)
        .map(|_| {
            if text {
                b"ab\n\r "[rng.index(5)]
            } else {
                rng.draw() as u8
            }
        })
        .collect()
}

const STATES: [OperationState; 5] = [
    OperationState::Dispatched,
    OperationState::Unknown,
    OperationState::Intended,
    OperationState::Confirmed,
    OperationState::Failed,
];

impl Sequence {
    /// One to three destinations, up to ten operations of one compartment, up to eight payloads and up to 48
    /// calls on two handles: 45 in 100 a delivery, 47 a lookup, 8 a reopen of both handles. A record names its
    /// operation's id and destination. Its task is either of two where the operation serves a finding, its
    /// payload hash is that of any payload, its creation time is one of two, and its state is `Dispatched` in
    /// three calls of four and any of the five else.
    #[must_use]
    pub fn new(seed: u64, index: u64) -> Self {
        let mut rng = Rng::new(seed, index);
        let at = Timestamp::from_millis(0);
        let mint = |rng: &mut Rng| (u128::from(rng.draw()) << 64) | u128::from(rng.draw());
        let scope = ScopeId::mint(at, mint(&mut rng)).expect(MINT);
        let compartment = CompartmentId::of(scope);
        let tasks = [(); 2].map(|()| TaskId::mint(at, mint(&mut rng)).expect(MINT));
        let subjects = [(); 3].map(|()| SubjectId::mint(at, mint(&mut rng)).expect(MINT));
        let destinations: Vec<DestinationId> =
            (0..=rng.below(3)).map(|_| destination(&mut rng)).collect();
        let kinds =
            ["comment", "label", "close"].map(|kind| EffectKind::new(kind).expect("a valid label"));

        // Each operation: its id, its destination, and the tasks whose records carry the id.
        let mut operations: Vec<(OperationId, DestinationId, Vec<TaskId>)> = Vec::new();
        for _ in 0..=rng.below(10) {
            let to = destinations[rng.index(destinations.len())].clone();
            let kind = &kinds[rng.index(kinds.len())];
            let (serves, holders) = if rng.below(3) == 0 {
                (Serves::Goal, vec![tasks[0]])
            } else {
                (
                    Serves::Finding(subjects[rng.index(subjects.len())]),
                    tasks.to_vec(),
                )
            };
            let id = OperationId::derive(compartment, holders[0], serves, kind, &to);
            if operations.iter().all(|(held, _, _)| *held != id) {
                operations.push((id, to, holders));
            }
        }

        let mut payloads: Vec<Vec<u8>> = Vec::new();
        for _ in 0..=rng.below(8) {
            let next = payload(&mut rng, &payloads);
            payloads.push(next);
        }

        let mut calls = Vec::new();
        for _ in 0..=rng.below(48) {
            let draw = rng.below(100);
            if draw >= 92 {
                calls.push(Call::Reopen);
                continue;
            }
            let (id, to, holders) = &operations[rng.index(operations.len())];
            let payload = rng.index(payloads.len());
            let task = holders[rng.index(holders.len())];
            let hash = ContentHash::of(&payloads[payload]);
            let created = Timestamp::from_millis(rng.below(2) * 86_400_000);
            let mut record =
                Operation::new(*id, task, hash, to.clone(), scope, compartment, created);
            record.state = if rng.below(4) == 0 {
                STATES[rng.index(STATES.len())]
            } else {
                STATES[0]
            };
            let handle = rng.index(2);
            calls.push(if draw < 45 {
                Call::Deliver {
                    record,
                    payload,
                    handle,
                }
            } else {
                Call::Lookup { record, handle }
            });
        }
        let operations = operations.into_iter().map(|(id, to, _)| (to, id)).collect();
        Self {
            payloads,
            operations,
            calls,
        }
    }
}

/// The record and the payload of the delivery `n` of a numbered run: a goal-serving task of its own for each
/// `n`, and a payload whose length and bytes follow from `n`.
#[must_use]
pub fn numbered(n: u64) -> (Operation, Vec<u8>) {
    let at = Timestamp::from_millis(0);
    let scope = ScopeId::mint(at, 1).expect(MINT);
    let compartment = CompartmentId::of(scope);
    let task = TaskId::mint(at, u128::from(n) + 2).expect(MINT);
    let kind = EffectKind::new("numbered").expect("a valid label");
    let to = DestinationId::new("tracker").expect("a valid destination");
    let id = OperationId::derive(compartment, task, Serves::Goal, &kind, &to);
    let length = (n.wrapping_mul(7919) % 200_000) as usize;
    let payload: Vec<u8> = (0..length).map(|at| (at as u64 ^ n) as u8).collect();
    let mut record = Operation::new(
        id,
        task,
        ContentHash::of(&payload),
        to,
        scope,
        compartment,
        at,
    );
    record.state = OperationState::Dispatched;
    (record, payload)
}
