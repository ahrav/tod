use std::collections::BTreeSet;

use tod_core::identity::Identity;
use tod_core::ports::record_store::PageLimit;
use tod_core::ports::retrieval::{
    Candidate, Content, Entry, Fault, MemoryKey, Operation, Provenance, Query, SessionName,
    SourceName, Staging,
};
use tod_core::records::{ClaimId, Key, Statement, Timestamp};

use crate::made::{identity, source};

pub struct Draws(pub u64);

impl Draws {
    pub fn draw(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut mixed = self.0;
        mixed = (mixed ^ (mixed >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        mixed = (mixed ^ (mixed >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        mixed ^ (mixed >> 31)
    }

    pub fn below(&mut self, bound: usize) -> usize {
        (self.draw() % bound as u64) as usize
    }

    pub fn pick<'a, T>(&mut self, of: &'a [T]) -> &'a T {
        &of[self.below(of.len())]
    }

    pub fn some<T: Clone>(&mut self, of: &[T]) -> Vec<T> {
        let mask = self.draw();
        let kept = of
            .iter()
            .enumerate()
            .filter(|(index, _)| mask >> index & 1 == 1);
        kept.map(|(_, item)| item.clone()).collect()
    }
}

pub const SOURCES: [&str; 3] = ["notes", "decisions", "handoffs"];
pub const KEYS: [&str; 5] = ["k0", "k1", "k2", "k3", "K0"];
pub const TOKENS: [&str; 5] = ["quoran1", "bexilt2", "mivora3", "taldex4", "zupher5"];

#[derive(Debug)]
pub enum Expected {
    Label(usize),
    Text(&'static str),
}

#[derive(Debug)]
pub enum Step {
    Stage(Staging),
    Bind {
        slot: usize,
        identity: Identity,
        sources: Vec<SourceName>,
        operations: BTreeSet<Operation>,
        session: Option<SessionName>,
        versions: BTreeSet<u32>,
    },
    Find {
        slot: usize,
        query: Query,
        sources: Vec<SourceName>,
        candidates: Vec<Candidate>,
        limit: PageLimit,
    },
    Read {
        slot: usize,
        source: SourceName,
        key: MemoryKey,
        expected: Expected,
    },
}

pub fn principals() -> [Identity; 3] {
    let (first, second) = (
        0x00a1_0000_0000_0000_0000_0000_0000_00a1,
        0x00b1_0000_0000_0000_0000_0000_0000_00b1,
    );
    let child = 0x00a1_0000_0000_0000_0000_0000_0000_00c2;
    [
        identity(first, None),
        identity(first, Some(child)),
        identity(second, None),
    ]
}

fn text(draws: &mut Draws) -> String {
    let count = 1 + draws.below(3);
    let words: Vec<&str> = (0..count).map(|_| *draws.pick(&TOKENS[..4])).collect();
    words.join(" ")
}

fn candidate(draws: &mut Draws) -> Candidate {
    let place = 1 + draws.below(5) as u128;
    let claim = ClaimId::mint(Timestamp::from_millis(0), place).expect("time 0");
    let text =
        Statement::new(&format!("{} record", TOKENS[place as usize % 4])).expect("a statement");
    Candidate {
        key: Key::Claim(claim),
        version: place as u64,
        text,
    }
}

pub fn step(draws: &mut Draws, slots: usize) -> Step {
    let people = principals();
    let who = *draws.pick(&people);
    let named = source(draws.pick(&SOURCES));
    let key = MemoryKey::new(draws.pick(&KEYS)).expect("a key");
    let any = |draws: &mut Draws| source(draws.pick(&["notes", "decisions", "handoffs", "tod"]));
    match draws.below(100) {
        0..24 => {
            let readers = draws.some(&people);
            let entry = Entry {
                workspace: who.workspace(),
                source: named,
                key,
                content: Content::new(text(draws).into_bytes()),
                readers: readers.iter().map(|reader| reader.principal()).collect(),
                provenance: Provenance::new("session=seeded").expect("a provenance"),
            };
            Step::Stage(Staging::Record(entry))
        }
        24..30 => Step::Stage(Staging::Delete(who.workspace(), named, key)),
        30..35 => Step::Stage(Staging::Hide(who, named, key)),
        35..38 => Step::Stage(Staging::TakeSource(who, named)),
        38..42 => Step::Stage(Staging::Available(draws.below(2) == 0)),
        42..45 => Step::Stage(Staging::Restart),
        45..53 => {
            let fault = *draws.pick(&[Fault::Down, Fault::Part, Fault::Lag]);
            Step::Stage(Staging::Fault(who.workspace(), any(draws), fault))
        }
        53..59 => Step::Stage(Staging::ClearFaults),
        59..71 => {
            let operations = match draws.below(8) {
                0 => BTreeSet::new(),
                1 => BTreeSet::from([Operation::Find]),
                2 => BTreeSet::from([Operation::Read]),
                _ => BTreeSet::from([Operation::Find, Operation::Read]),
            };
            let versions = match draws.below(8) {
                0 => BTreeSet::from([0]),
                1 => BTreeSet::from([0, 1, 2]),
                _ => BTreeSet::from([1]),
            };
            let mut sources: Vec<&str> = draws.some(&SOURCES);
            if draws.below(3) > 0 {
                sources = SOURCES.to_vec();
            }
            let session = SessionName::new(draws.pick(&["one", "two"])).ok();
            let session = session.filter(|_| draws.below(4) > 0);
            let sources = sources.into_iter().map(source).collect();
            Step::Bind {
                slot: draws.below(slots),
                identity: who,
                sources,
                operations,
                session,
                versions,
            }
        }
        71..86 => {
            let mut sources: Vec<SourceName> =
                draws.some(&SOURCES).into_iter().map(source).collect();
            if draws.below(40) == 0 {
                sources.extend(sources.first().cloned());
            }
            let mut candidates: Vec<Candidate> =
                (0..draws.below(4)).map(|_| candidate(draws)).collect();
            if draws.below(20) > 0 {
                candidates.sort_by(|a, b| a.key.cmp(&b.key));
                candidates.dedup_by(|a, b| a.key == b.key);
            }
            let query = Query::new(draws.pick(&TOKENS)).expect("a query");
            let limit = PageLimit::new(*draws.pick(&[1, 2, 3, 8, 64])).expect("a limit");
            Step::Find {
                slot: draws.below(slots),
                query,
                sources,
                candidates,
                limit,
            }
        }
        _ => {
            let expected = match draws.below(10) {
                0 => Expected::Text("unrecorded"),
                place => Expected::Label(1 + place % 4),
            };
            Step::Read {
                slot: draws.below(slots),
                source: named,
                key,
                expected,
            }
        }
    }
}
