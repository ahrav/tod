use tod_core::ports::clock::{Clock, InMemoryClock};
use tod_core::ports::entropy::{Entropy, InMemoryEntropy};
use tod_core::records::Timestamp;

use crate::sequence::{ClockStep, Rng, Settable, Stream, clock_sequence, draw_sequence};

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Tally {
    pub sequences: u64,
    pub settings: u64,
    pub calls: u64,
    pub differing: u64,
    pub first: Option<String>,
}

impl Tally {
    fn differs(&mut self, text: impl FnOnce() -> String) {
        self.differing += 1;
        if self.first.is_none() {
            self.first = Some(text());
        }
    }
}

pub fn clocks(seed: u64, sequences: u64, build: &dyn Fn(Settable) -> Box<dyn Clock>) -> Tally {
    let mut rng = Rng::new(seed);
    let mut tally = Tally::default();
    for sequence in 0..sequences {
        let time = Settable::default();
        let clock = build(time.clone());
        let memory = InMemoryClock::new(Timestamp::from_millis(0));
        let mut last = 0;
        for (index, step) in clock_sequence(&mut rng).into_iter().enumerate() {
            match step {
                ClockStep::Set(at) => {
                    time.set(at);
                    memory.set(Timestamp::from_millis(at));
                    tally.settings += 1;
                }
                ClockStep::Read => {
                    let (mine, theirs) = (clock.now().as_millis(), memory.now().as_millis());
                    tally.calls += 1;
                    if mine != theirs || mine < last {
                        tally.differs(|| {
                            format!(
                                "sequence {sequence}, step {index}: {mine} against {theirs}, behind {last}"
                            )
                        });
                    }
                    last = mine;
                }
            }
        }
        tally.sequences += 1;
    }
    tally
}

fn drawn(tally: &mut Tally, sequence: u64, seed: u64, draws: usize, adapter: &dyn Entropy) {
    let memory = InMemoryEntropy::new(seed);
    for index in 0..draws {
        let (mine, theirs) = (adapter.next_u128(), memory.next_u128());
        tally.calls += 1;
        if mine != theirs {
            tally.differs(|| {
                format!("sequence {sequence}, draw {index}: {mine:032x} against {theirs:032x}")
            });
        }
    }
    tally.sequences += 1;
}

/// `Stream` and the reference `InMemoryEntropy` share `made.seed` so each draw has a reproducible expected
/// value.
pub fn device_draws(
    seed: u64,
    sequences: u64,
    build: &dyn Fn(Stream) -> Box<dyn Entropy>,
) -> Tally {
    let mut rng = Rng::new(seed);
    let mut tally = Tally::default();
    for sequence in 0..sequences {
        let made = draw_sequence(&mut rng);
        let adapter = build(Stream::new(made.seed, made.most));
        drawn(
            &mut tally,
            sequence,
            made.seed,
            made.draws,
            adapter.as_ref(),
        );
    }
    tally
}

pub fn seeded_draws(seed: u64, sequences: u64, build: &dyn Fn(u64) -> Box<dyn Entropy>) -> Tally {
    let mut rng = Rng::new(seed);
    let mut tally = Tally::default();
    for sequence in 0..sequences {
        let made = draw_sequence(&mut rng);
        let adapter = build(made.seed);
        drawn(
            &mut tally,
            sequence,
            made.seed,
            made.draws,
            adapter.as_ref(),
        );
    }
    tally
}
