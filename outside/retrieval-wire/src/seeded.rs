use crate::cases::{ALL, ANA, config, make, provider};
use crate::flaw::Flaw;
use crate::provider::Controls;
use crate::step::Verdict;
use crate::wire::{Key, Version};
use crate::world::World;

pub mod apart;
mod check;
pub mod judged;
mod lay;
pub mod pair;

#[derive(Clone)]
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Self {
        Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }

    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 16
    }

    fn below(&mut self, bound: u64) -> u64 {
        self.next() % bound
    }

    fn one_in(&mut self, bound: u64) -> bool {
        self.below(bound) == 0
    }

    fn pick<T: Copy>(&mut self, items: &[T]) -> T {
        items[self.below(items.len() as u64) as usize]
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Rule {
    Limit,
    Count,
    Found,
    Whole,
    Hits,
    Content,
    Reads,
    Cancel,
    Record,
    Own,
    Ids,
    Denial,
    Version,
    Idle,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Tally {
    pub sequences: u64,
    pub steps: u64,
    pub goes: u64,
    pub stops: u64,
    pub cancels: u64,
    pub broken: u64,
    pub first: Option<u64>,
    pub rules: Vec<Rule>,
}

const HIDDEN: [Key; 1] = [Key("o2")];

pub fn sweep(seed: u64, sequences: u64, flaw: Flaw, upsets: bool) -> Tally {
    let mut rng = Rng::new(seed);
    let mut tally = Tally::default();
    for sequence in 0..sequences {
        let mut world = World::new(provider());
        let mut consumer = make(config(&HIDDEN), flaw);
        consumer.bind(&mut world, ANA, &ALL, None);
        let mut broken = Vec::new();
        for _ in 0..4 {
            if upsets && rng.one_in(6) {
                if rng.one_in(3) {
                    world.provider.versions = [Version(2)].into();
                    world.provider.controls.lower_version = Some(Version(2));
                }
                consumer = make(config(&HIDDEN), flaw);
                consumer.bind(&mut world, ANA, &ALL, None);
                world.provider.versions = [Version(1)].into();
                world.provider.controls.lower_version = None;
                let other = |binding: &crate::wire::Binding| binding.version != Version(1);
                if consumer.binding().is_some_and(other) {
                    broken.push(Rule::Version);
                }
            }
            let need = lay::need(&mut rng);
            if upsets {
                lay::upset(&mut rng, &mut world);
            }
            let marks = check::Marks::of(&world, &consumer);
            let verdict = consumer.gather(&mut world, &need);
            broken.extend(check::check(&world, &consumer, &need, &verdict, marks));
            world.provider.controls = Controls::default();
            world.cancel_at = None;
            if !upsets && !matches!(verdict, Verdict::Go(_)) {
                broken.push(Rule::Idle);
            }
            tally.steps += 1;
            match verdict {
                Verdict::Go(_) => tally.goes += 1,
                Verdict::Stop(_) => tally.stops += 1,
                Verdict::Cancelled => tally.cancels += 1,
            }
        }
        tally.sequences += 1;
        if !broken.is_empty() {
            tally.broken += 1;
            tally.first.get_or_insert(sequence);
            tally.rules.extend(broken);
            tally.rules.sort_unstable();
            tally.rules.dedup();
        }
    }
    tally
}
