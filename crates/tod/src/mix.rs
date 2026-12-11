//! The fixed event mix, version 1. Every value is a function of the seed, computed with wrapping 64-bit adds commentlint: allow(JUDGE)
//! and multiplies, shifts, xor and remainder. `docs/DECISIONS.md`, "The event mix, version 1", gives the commentlint: allow(JUDGE)
//! parameters and their evidence. commentlint: allow(JUDGE)

/// The events of a seed, one payload each. commentlint: allow(JUDGE)
pub const EVENTS: u64 = 100_000;
/// The events that repeat an earlier payload of their own compartment. commentlint: allow(JUDGE)
pub const REPEATS: u64 = 25_000;
/// The distinct payloads, with indexes `0..DISTINCT` in the order of their first events. commentlint: allow(JUDGE)
pub const DISTINCT: u64 = EVENTS - REPEATS;
/// `SIZE_TABLE`'s sum times 300.
pub const DISTINCT_BYTES: u64 = 307_200_000;
/// The compartments; task `t` stands in compartment `t % COMPARTMENTS`. commentlint: allow(JUDGE)
pub const COMPARTMENTS: u64 = 4;
/// The sources, two for each compartment: compartment `c` holds sources `2 c` and `2 c + 1`. commentlint: allow(JUDGE)
pub const SOURCES: u64 = 8;
/// The tasks, `0..TASKS`. commentlint: allow(JUDGE)
pub const TASKS: u64 = 500;
/// The subjects, `0..SUBJECTS`, one for each event. commentlint: allow(JUDGE)
pub const SUBJECTS: u64 = 2_000;
/// The kind labels, `0..KINDS`. commentlint: allow(JUDGE)
pub const KINDS: u64 = 8;

const GOLDEN_GAMMA: u64 = 0x9E37_79B9_7F4A_7C15;
const EVENT_TAG: u64 = 0x65_7665_6E74;
const PAYLOAD_TAG: u64 = 0x70_6179_6C6F_6164;
const LINE_TAG: u64 = 0x6C69_6E65;
const WORD_TAG: u64 = 0x776F_7264;
const ALPHABET: &[u8; 32] = b"etaoinshrdlucmfwypvbgkqjxzetaoin";

/// The lengths of the distinct payloads, in bytes: `events` shuffles 300 copies of the table. commentlint: allow(JUDGE)
pub const SIZE_TABLE: [u64; 250] = [
    28, 47, 61, 73, 83, 94, 104, 113, 122, 131, 140, 149, 157, 166, 174, 182, 191, 199, 207, 216,
    224, 232, 241, 249, 257, 266, 274, 282, 291, 299, 308, 316, 325, 333, 342, 351, 360, 368, 377,
    386, 395, 404, 413, 422, 432, 441, 450, 460, 469, 479, 489, 498, 508, 518, 528, 538, 548, 559,
    569, 579, 590, 601, 611, 622, 633, 644, 655, 667, 678, 689, 701, 713, 724, 736, 748, 760, 773,
    785, 798, 810, 823, 836, 849, 862, 876, 889, 903, 916, 930, 945, 959, 973, 988, 1002, 1017,
    1032, 1048, 1063, 1079, 1095, 1110, 1127, 1143, 1160, 1176, 1193, 1211, 1228, 1246, 1263, 1281,
    1300, 1318, 1337, 1356, 1375, 1395, 1415, 1435, 1455, 1476, 1496, 1518, 1539, 1561, 1583, 1605,
    1628, 1651, 1674, 1698, 1722, 1747, 1771, 1796, 1822, 1848, 1874, 1901, 1928, 1956, 1984, 2012,
    2041, 2070, 2100, 2131, 2161, 2193, 2225, 2257, 2290, 2324, 2358, 2393, 2428, 2465, 2501, 2539,
    2577, 2616, 2655, 2696, 2737, 2779, 2822, 2865, 2910, 2955, 3002, 3049, 3098, 3147, 3197, 3249,
    3302, 3356, 3411, 3467, 3525, 3584, 3645, 3707, 3770, 3836, 3902, 3971, 4041, 4113, 4187, 4263,
    4342, 4422, 4505, 4590, 4678, 4768, 4861, 4957, 5056, 5158, 5263, 5372, 5485, 5602, 5723, 5848,
    5978, 6113, 6253, 6398, 6550, 6708, 6872, 7044, 7223, 7411, 7608, 7814, 8031, 8259, 8499, 8753,
    9021, 9305, 9607, 9928, 10271, 10637, 11031, 11454, 11912, 12408, 12949, 13541, 14193, 14915,
    15722, 16629, 17661, 18847, 20232, 21875, 23870, 26363, 29605, 34071, 40818, 52944, 88383,
];

/// One event of the mix; `payload` is the index of its payload and `len` that payload's length. commentlint: allow(JUDGE)
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MixEvent {
    /// `task % COMPARTMENTS`. commentlint: allow(JUDGE)
    pub compartment: u64,
    /// One of the two sources of the compartment, below `SOURCES`. commentlint: allow(JUDGE)
    pub source: u64,
    /// Below `TASKS`. commentlint: allow(JUDGE)
    pub task: u64,
    /// Below `SUBJECTS`, from the event's keyed stream. commentlint: allow(JUDGE)
    pub subject: u64,
    /// Below `KINDS`, from the event's keyed stream. commentlint: allow(JUDGE)
    pub kind: u64,
    /// Whether the event carries a correlation id, one event in eight by draw. commentlint: allow(JUDGE)
    pub correlated: bool,
    /// 32 lowercase hex digits grouped 8-4-4-4-12 with hyphens. commentlint: allow(JUDGE)
    pub delivery_key: String,
    /// The payload's index, below `DISTINCT`. commentlint: allow(JUDGE)
    pub payload: u64,
    /// The payload's length in bytes, an entry of `SIZE_TABLE`. commentlint: allow(JUDGE)
    pub len: usize,
}

/// The SplitMix64 finalizer: two xor-shift and multiply rounds and a final xor-shift. commentlint: allow(JUDGE)
#[must_use]
pub const fn mix64(mut z: u64) -> u64 {
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// A SplitMix64 stream: each draw adds the golden gamma to the state and returns `mix64` of the new state. commentlint: allow(JUDGE)
#[derive(Debug, Clone)]
pub struct Stream(u64);

impl Stream {
    /// The plain stream of `seed` starts at the state `seed`; `events` draws its schedule from it. commentlint: allow(JUDGE)
    #[must_use]
    pub const fn plain(seed: u64) -> Self {
        Self(seed)
    }

    /// The keyed stream `Stream(seed, tag, n)` starts at `mix64(mix64(seed ^ tag) + n)`, so each tag and index commentlint: allow(JUDGE)
    /// has a stream of its own that moves no draw of another. commentlint: allow(JUDGE)
    #[must_use]
    pub const fn keyed(seed: u64, tag: u64, n: u64) -> Self {
        Self(mix64(mix64(seed ^ tag).wrapping_add(n)))
    }

    /// Advances the state by the golden gamma and returns `mix64` of it. commentlint: allow(JUDGE)
    pub const fn draw(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(GOLDEN_GAMMA);
        mix64(self.0)
    }
}

/// For `1 <= bits <= 48`, `zipf` returns a value below `2^bits - 1`. Uniform inputs favor smaller outputs.
#[must_use]
pub const fn zipf(x: u64, bits: u64) -> u64 {
    let b = (x >> 48) % bits;
    ((1 << b) | (x & ((1 << b) - 1))) - 1
}

/// The word of `rank` at `seed`: 2 to 8 letters of `ALPHABET`, all from the one draw of commentlint: allow(JUDGE)
/// `Stream(seed, "word", rank)`. commentlint: allow(JUDGE)
#[must_use]
pub fn word(seed: u64, rank: u64) -> Vec<u8> {
    let mut out = Vec::new();
    push_word(seed, rank, &mut out);
    out
}

fn push_word(seed: u64, rank: u64, out: &mut Vec<u8>) {
    let x = Stream::keyed(seed, WORD_TAG, rank).draw();
    for letter in 0..2 + x % 7 {
        out.push(ALPHABET[((x >> (8 + 5 * letter)) & 31) as usize]);
    }
}

/// For `index < 2^32` and `len >= 9`, `payload` returns `len` bytes beginning with eight lowercase
/// hexadecimal digits encoding `index`, followed by a newline.
#[must_use]
pub fn payload(seed: u64, index: u64, len: usize) -> Vec<u8> {
    let mut out = format!("{index:08x}\n").into_bytes();
    let mut draws = Stream::keyed(seed, PAYLOAD_TAG, index);
    let topic = zipf(draws.draw(), 8);
    while out.len() < len {
        let shape = topic * 512 + zipf(draws.draw(), 9);
        push_line(seed, shape, &mut draws, &mut out);
    }
    out.truncate(len);
    out
}

fn push_line(seed: u64, shape: u64, draws: &mut Stream, out: &mut Vec<u8>) {
    let mut tokens = Stream::keyed(seed, LINE_TAG, shape);
    for token in 0..3 + tokens.draw() % 10 {
        if token > 0 {
            out.push(b' ');
        }
        let x = tokens.draw();
        match (x >> 40) & 15 {
            14 => push_word(seed, zipf(draws.draw(), 12), out),
            15 => out.extend_from_slice((draws.draw() % 100_000).to_string().as_bytes()),
            _ => push_word(seed, zipf(x, 12), out),
        }
    }
    out.push(b'\n');
}

/// The 100,000 events of `seed`, in order. The plain stream of the seed gives, in this order: the shuffle of the commentlint: allow(JUDGE)
/// 75,000 lengths; then for each event its task, its source, the repeat decision and, for a repeat, the pick. commentlint: allow(JUDGE)
/// The repeat decision draw is taken only where the event's compartment holds an earlier event and distinct commentlint: allow(JUDGE)
/// payloads remain; the event repeats where its compartment holds an earlier event and either all distinct commentlint: allow(JUDGE)
/// payloads are made or that draw modulo the events left is below the repeats still owed. A repeat takes one commentlint: allow(JUDGE)
/// plain draw modulo the count of its compartment's earlier events, counted in event order, and takes that commentlint: allow(JUDGE)
/// event's payload, so a payload that already repeats is picked more often; any other event takes the next unused payload index. The subject, kind, commentlint: allow(JUDGE)
/// correlation and delivery key come from the keyed stream of the event's index and move no plain draw. commentlint: allow(JUDGE)
#[must_use]
pub fn events(seed: u64) -> Vec<MixEvent> {
    let mut r = Stream::plain(seed);
    let mut sizes: Vec<u64> = SIZE_TABLE
        .into_iter()
        .cycle()
        .take(DISTINCT as usize)
        .collect();
    for i in (1..sizes.len()).rev() {
        let other = r.draw() % (i as u64 + 1);
        sizes.swap(i, other as usize);
    }
    let mut held: [Vec<u64>; COMPARTMENTS as usize] = Default::default();
    let (mut made, mut repeats) = (0, 0);
    let mut events = Vec::with_capacity(EVENTS as usize);
    for i in 0..EVENTS {
        let task = r.draw() % TASKS;
        let compartment = task % COMPARTMENTS;
        let per = SOURCES / COMPARTMENTS;
        let source = per * compartment + r.draw() % per;
        let earlier = &mut held[compartment as usize];
        let repeat = !earlier.is_empty()
            && (made == DISTINCT || r.draw() % (EVENTS - i) < REPEATS - repeats);
        let payload = if repeat {
            repeats += 1;
            earlier[(r.draw() % earlier.len() as u64) as usize]
        } else {
            made += 1;
            made - 1
        };
        earlier.push(payload);
        let mut attributes = Stream::keyed(seed, EVENT_TAG, i);
        let subject = attributes.draw() % SUBJECTS;
        let kind = attributes.draw() % KINDS;
        let correlated = attributes.draw().is_multiple_of(8);
        events.push(MixEvent {
            compartment,
            source,
            task,
            subject,
            kind,
            correlated,
            delivery_key: delivery_key(&mut attributes),
            payload,
            len: sizes[payload as usize] as usize,
        });
    }
    events
}

fn delivery_key(attributes: &mut Stream) -> String {
    let key = format!("{:016x}{:016x}", attributes.draw(), attributes.draw());
    [
        &key[..8],
        &key[8..12],
        &key[12..16],
        &key[16..20],
        &key[20..],
    ]
    .join("-")
}
