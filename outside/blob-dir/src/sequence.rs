//! Call sequences made from a seed. One seed and one index give one sequence on every run.

use tod_core::records::{CompartmentId, ContentHash, ScopeId, Timestamp};

/// A stream of draws: SplitMix64 from a start state.
#[derive(Debug, Clone)]
pub struct Draws(u64);

impl Draws {
    #[must_use]
    pub const fn new(state: u64) -> Self {
        Self(state)
    }

    pub fn draw(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    /// A draw in `0..bound`, for a `bound` above 0.
    pub fn below(&mut self, bound: usize) -> usize {
        usize::try_from(self.draw() % bound as u64).expect("a draw below a usize")
    }

    fn bytes(&mut self, len: usize) -> Vec<u8> {
        (0..len).map(|_| self.draw().to_le_bytes()[0]).collect()
    }
}

/// One call of a sequence. `compartment` and `payload` are indexes into the sequence's two lists.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Call {
    Put {
        compartment: usize,
        payload: usize,
    },
    /// A get of the payload's hash, whether or not a put of it came before.
    Get {
        compartment: usize,
        payload: usize,
    },
    /// A get of the hash of 16 drawn bytes, which no put of the sequence stores.
    GetUnknown {
        compartment: usize,
        hash: ContentHash,
    },
    /// `PutBatch` processes payload indexes in list order and accepts empty lists and duplicate indexes.
    PutBatch {
        compartment: usize,
        payloads: Vec<usize>,
    },
    GetWithin {
        compartment: usize,
        payload: usize,
        bound: u64,
    },
    GetWithinUnknown {
        compartment: usize,
        hash: ContentHash,
        bound: u64,
    },
    /// The directory adapter's handle is dropped and a new one opened on the same root.
    Reopen,
}

#[derive(Debug, Clone)]
pub struct Sequence {
    pub compartments: Vec<CompartmentId>,
    pub payloads: Vec<Vec<u8>>,
    pub calls: Vec<Call>,
}

const LAST_MILLI: u64 = (1 << 48) - 1;

/// The eight compartments a sequence draws from: ids at both ends of the range, pairs that differ in the
/// time bits alone, and pairs that share their low 16 bits.
#[must_use]
pub fn universe() -> [CompartmentId; 8] {
    let at = |millis: u64, draw: u128| {
        let scope = ScopeId::mint(Timestamp::from_millis(millis), draw);
        CompartmentId::of(scope.expect("a time inside the id range"))
    };
    [
        at(0, 0),
        at(0, 1),
        at(0, 2),
        at(1, 1),
        at(LAST_MILLI, 1),
        CompartmentId::of(ScopeId::STORE),
        at(0, 1 << 79),
        at(0, 0x1_0001),
    ]
}

/// One payload: empty bytes, a few bytes of a small alphabet (so two entries of a list often hold the same
/// bytes), drawn bytes, bytes with a line end, a zero and bytes outside UTF-8, one byte repeated to a length
/// around 4,096, drawn bytes of a length around 65,536 or up to 150,000, or an earlier payload with one
/// byte more.
fn payload(draws: &mut Draws, earlier: &[Vec<u8>]) -> Vec<u8> {
    match draws.below(100) {
        0..10 => Vec::new(),
        10..30 => {
            let len = 1 + draws.below(3);
            (0..len).map(|_| b"ab\n\0"[draws.below(4)]).collect()
        }
        30..62 => {
            let len = 1 + draws.below(48);
            draws.bytes(len)
        }
        62..72 => {
            let len = draws.below(8);
            [b"line\r\nnext\0\xff\xfe".as_slice(), &draws.bytes(len)].concat()
        }
        72..82 => vec![draws.draw().to_le_bytes()[0]; 4_095 + draws.below(3)],
        82..88 => {
            let len = 65_535 + draws.below(3);
            draws.bytes(len)
        }
        88..96 if !earlier.is_empty() => {
            let mut longer = earlier[draws.below(earlier.len())].clone();
            longer.push(draws.draw().to_le_bytes()[0]);
            longer
        }
        _ => {
            let len = 65_537 + draws.below(84_464);
            draws.bytes(len)
        }
    }
}

fn bound(draws: &mut Draws, len: usize) -> u64 {
    let len = len as u64;
    match draws.below(12) {
        0 => 0,
        1 => len,
        2 => len.saturating_sub(1),
        3 => len + 1,
        4 => u64::MAX,
        5 => 1 << 32,
        6 => (1 << 32) + len.saturating_sub(1),
        7 => (1 << 63) + len,
        8 => 4_096,
        9 => 65_535,
        _ => draws.draw() % (len + 2),
    }
}

fn batch(draws: &mut Draws, payloads: usize) -> Vec<usize> {
    let count = match draws.below(10) {
        0 => 0,
        1..6 => 1 + draws.below(4),
        6..9 => 5 + draws.below(12),
        _ => 17 + draws.below(24),
    };
    (0..count).map(|_| draws.below(payloads)).collect()
}

/// The sequence of `seed` at `index`: 1 to 4 compartments of [`universe`], 1 to 24 payloads and 1 to 64
/// calls. Each call draw uses these weights: 35% single put, 12% batch put, 27% unbounded read, 21% bounded
/// read, and 5% reopen.
#[must_use]
pub fn sequence(seed: u64, index: u64) -> Sequence {
    let mut draws = Draws::new(Draws::new(seed).draw() ^ Draws::new(index).draw());
    let mut pool = universe().to_vec();
    let mut compartments = Vec::new();
    for _ in 0..=draws.below(4) {
        compartments.push(pool.swap_remove(draws.below(pool.len())));
    }
    let mut payloads = Vec::new();
    for _ in 0..=draws.below(24) {
        let next = payload(&mut draws, &payloads);
        payloads.push(next);
    }
    let mut calls = Vec::new();
    for _ in 0..=draws.below(64) {
        let compartment = draws.below(compartments.len());
        let payload = draws.below(payloads.len());
        calls.push(match draws.below(100) {
            0..35 => Call::Put {
                compartment,
                payload,
            },
            35..47 => Call::PutBatch {
                compartment,
                payloads: batch(&mut draws, payloads.len()),
            },
            47..70 => Call::Get {
                compartment,
                payload,
            },
            70..74 => Call::GetUnknown {
                compartment,
                hash: ContentHash::of(&draws.bytes(16)),
            },
            74..92 => Call::GetWithin {
                compartment,
                payload,
                bound: bound(&mut draws, payloads[payload].len()),
            },
            92..95 => Call::GetWithinUnknown {
                compartment,
                hash: ContentHash::of(&draws.bytes(16)),
                bound: bound(&mut draws, 16),
            },
            _ => Call::Reopen,
        });
    }
    Sequence {
        compartments,
        payloads,
        calls,
    }
}
