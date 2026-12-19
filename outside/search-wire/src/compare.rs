use std::collections::BTreeSet;
use std::sync::Arc;

use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::ports::search::{InMemorySearch, Search};
use tod_core::records::{CompartmentId, Key, ScopeId, SubjectId, TaskId, Timestamp};

use crate::provider::{Fault, Provider};
use crate::wire::SHARDS;

pub struct Rng(u64);

impl Rng {
    #[must_use]
    pub const fn new(seed: u64) -> Self {
        Self(seed)
    }

    pub fn draw(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mixed = (self.0 ^ (self.0 >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        let mixed = (mixed ^ (mixed >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        mixed ^ (mixed >> 31)
    }

    pub fn below(&mut self, bound: usize) -> usize {
        (self.draw() % bound as u64) as usize
    }
}

pub const CALLS: usize = 24;
const TEXTS: [&str; 7] = [
    "amber",
    "birch",
    "amberly",
    "am",
    "birch amber",
    "zircon",
    "",
];
const ASKED: [&str; 7] = ["amber", "birch", "am", "b", "amberly", "zircon", "ch am"];
const LIMITS: [usize; 8] = [0, 1, 2, 3, 5, 6, 9, usize::MAX];

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Tally {
    pub sequences: u64,
    pub calls: u64,
    pub differing: u64,
    pub first: Option<u64>,
    pub errors: u64,
    pub wrong_ok: u64,
    pub wrong_kind: u64,
    pub quiet_err: u64,
    pub odd_kind: u64,
}

struct World {
    compartments: Vec<CompartmentId>,
    keys: Vec<Key>,
}

fn world() -> World {
    let at = Timestamp::from_millis(7);
    let mint = "a time inside the id range";
    let compartment = |n: u128| CompartmentId::of(ScopeId::mint(at, n).expect(mint));
    let subject = |n: u128| Key::Subject(SubjectId::mint(at, n).expect(mint));
    let task = |n: u128| Key::Task(TaskId::mint(at, n).expect(mint));
    World {
        compartments: (1..4).map(compartment).collect(),
        keys: (10..18).map(subject).chain((10..12).map(task)).collect(),
    }
}

enum Call {
    Index(CompartmentId, Key, &'static str),
    Query(CompartmentId, &'static str, usize),
}

fn call(rng: &mut Rng, world: &World) -> Call {
    let compartment = world.compartments[rng.below(world.compartments.len())];
    if rng.below(2) == 0 {
        let key = world.keys[rng.below(world.keys.len())].clone();
        Call::Index(compartment, key, TEXTS[rng.below(TEXTS.len())])
    } else {
        let text = ASKED[rng.below(ASKED.len())];
        Call::Query(compartment, text, LIMITS[rng.below(LIMITS.len())])
    }
}

fn whole(truth: &[Key], limit: usize, keys: &[Key]) -> bool {
    let distinct: BTreeSet<&Key> = keys.iter().collect();
    let known = keys.iter().all(|key| truth.contains(key));
    distinct.len() == keys.len() && known && keys.len() == limit.min(truth.len())
}

pub type Make<'a> = &'a dyn Fn(Arc<Provider>) -> Box<dyn Search>;

pub fn plain(seed: u64, sequences: u64, make: Make) -> Tally {
    let world = world();
    let mut tally = Tally::default();
    for sequence in 0..sequences {
        let mut rng = Rng::new(seed.wrapping_mul(1_000_003).wrapping_add(sequence));
        let (twin, search) = (InMemorySearch::default(), make(Arc::default()));
        for _ in 0..CALLS {
            let same = match call(&mut rng, &world) {
                Call::Index(compartment, key, text) => {
                    let kept = twin.index(compartment, key.clone(), text);
                    search.index(compartment, key, text) == kept
                }
                Call::Query(compartment, text, limit) => {
                    let truth = twin
                        .query(compartment, text, usize::MAX)
                        .unwrap_or_default();
                    let answer = search.query(compartment, text, limit);
                    answer.is_ok_and(|keys| whole(&truth, limit, &keys))
                }
            };
            tally.calls += 1;
            if !same {
                tally.differing += 1;
                tally.first.get_or_insert(sequence);
            }
        }
        tally.sequences += 1;
    }
    tally
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Upset {
    Fault(Fault),
    Deny,
    Down(u8),
    Cut,
    Lag,
    Stall,
    Rewind,
}

const FAULTS: [Fault; 9] = [
    Fault::NotReached,
    Fault::Status(429),
    Fault::Status(503),
    Fault::Status(500),
    Fault::Dropped,
    Fault::Lost,
    Fault::Garbled,
    Fault::ShortList,
    Fault::OddDoc,
];

fn upset(rng: &mut Rng) -> Option<Upset> {
    if rng.below(3) != 0 {
        return None;
    }
    Some(match rng.below(15) {
        at @ 0..9 => Upset::Fault(FAULTS[at]),
        9 => Upset::Deny,
        10 => Upset::Down((rng.below(usize::from(SHARDS))) as u8),
        11 => Upset::Cut,
        12 => Upset::Lag,
        13 => Upset::Stall,
        _ => Upset::Rewind,
    })
}

fn lay(provider: &Provider, upset: Upset, compartment: CompartmentId) {
    match upset {
        Upset::Fault(fault) => provider.arm(fault),
        Upset::Deny => provider.deny(&compartment.scope().to_bytes(), true),
        Upset::Down(shard) => provider.down(shard, true),
        Upset::Cut => provider.cut_after(Some(1)),
        Upset::Lag => provider.lag(true),
        Upset::Stall => provider.stall(true),
        Upset::Rewind => provider.rewind(1),
    }
}

fn expected(upset: Upset) -> Option<PortErrorKind> {
    match upset {
        Upset::Deny => Some(PortErrorKind::Refused),
        Upset::Fault(Fault::NotReached | Fault::Status(429 | 503)) => {
            Some(PortErrorKind::Unavailable)
        }
        Upset::Fault(_) => Some(PortErrorKind::OutcomeUnknown),
        _ => None,
    }
}

fn judge(tally: &mut Tally, error: &PortError, upset: Option<Upset>) {
    tally.errors += 1;
    match upset.map(expected) {
        None => tally.quiet_err += 1,
        Some(Some(kind)) if kind != error.kind() => tally.odd_kind += 1,
        Some(_) => {}
    }
}

fn wrong(tally: &Tally) -> u64 {
    tally.wrong_ok + tally.wrong_kind + tally.quiet_err + tally.odd_kind
}

pub fn faulty(seed: u64, sequences: u64, make: Make) -> Tally {
    let world = world();
    let mut tally = Tally::default();
    for sequence in 0..sequences {
        let mut rng = Rng::new(seed.wrapping_mul(1_000_003).wrapping_add(sequence));
        let provider = Arc::new(Provider::default());
        let (twin, search) = (InMemorySearch::default(), make(provider.clone()));
        let before = wrong(&tally);
        for _ in 0..CALLS {
            let call = call(&mut rng, &world);
            let upset = upset(&mut rng);
            let (Call::Index(compartment, ..) | Call::Query(compartment, ..)) = &call;
            if let Some(upset) = upset {
                lay(&provider, upset, *compartment);
            }
            tally.calls += 1;
            match call {
                Call::Index(compartment, key, text) => {
                    let writes = provider.writes();
                    let answer = search.index(compartment, key.clone(), text);
                    let (applied, unseen) = (provider.writes() > writes, provider.behind());
                    provider.settle();
                    if applied {
                        let _ = twin.index(compartment, key.clone(), text);
                    }
                    match answer {
                        Ok(()) if !applied || unseen => tally.wrong_ok += 1,
                        Ok(()) => {}
                        Err(error) => {
                            judge(&mut tally, &error, upset);
                            let unknown = error.kind() == PortErrorKind::OutcomeUnknown;
                            tally.wrong_kind += u64::from(applied && !unknown);
                            let again = applied && search.index(compartment, key, text).is_err();
                            tally.quiet_err += u64::from(again);
                        }
                    }
                }
                Call::Query(compartment, text, limit) => {
                    let truth = twin
                        .query(compartment, text, usize::MAX)
                        .unwrap_or_default();
                    let answer = search.query(compartment, text, limit);
                    provider.settle();
                    match answer {
                        Ok(keys) if !whole(&truth, limit, &keys) => tally.wrong_ok += 1,
                        Ok(_) => {}
                        Err(error) => judge(&mut tally, &error, upset),
                    }
                }
            }
        }
        tally.sequences += 1;
        if wrong(&tally) > before {
            tally.differing += 1;
            tally.first.get_or_insert(sequence);
        }
    }
    tally
}
