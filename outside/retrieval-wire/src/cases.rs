use std::cell::Cell;

use crate::consumer::{BindEnd, Config, Consumer, Entry, FindEnd, Found, Store};
use crate::flaw::Flaw;
use crate::provider::Provider;
use crate::sides::{Picks, Sides};
use crate::step::{Need, Verdict};
use crate::wire::{Hit, Key, OWN, Source, Version};
use crate::world::World;

mod bind;
mod find;
mod plain;
mod read;
mod replay;

pub const NOTES: Source = Source("notes");
pub const MAIL: Source = Source("mail");
pub const ALL: [Source; 3] = [NOTES, MAIL, OWN];
pub const ANA: &str = "ana";
pub const BEN: &str = "ben";

pub type Outcome = Result<(), String>;

pub struct Case {
    pub name: &'static str,
    pub lays: &'static str,
    pub run: fn(Flaw) -> Outcome,
}

macro_rules! same {
    ($left:expr, $right:expr) => {{
        let (left, right) = (&$left, &$right);
        if left != right {
            let at = format!("{}:{}", file!(), line!());
            return Err(format!("{at}: {left:?} where {right:?} stands"));
        }
    }};
}
pub(crate) use same;

thread_local! {
    static UNDER: Cell<(Sides, Picks)> = const { Cell::new((Sides::FIRST, Picks::NONE)) };
    static STARTS: Cell<u64> = const { Cell::new(0) };
}

/// `under` runs `play` with `provider` and `make` set to the given sides and picks.
pub fn under<T>(sides: Sides, picks: Picks, play: impl FnOnce() -> T) -> T {
    let before = UNDER.replace((sides, picks));
    STARTS.set(0);
    let out = play();
    UNDER.set(before);
    out
}

pub fn provider() -> Provider {
    let mut provider = Provider::default();
    provider.sides = UNDER.get().0;
    provider.versions.insert(Version(1));
    provider.workspaces.insert("desk");
    provider.grants.insert(ANA, ALL.into());
    provider.grants.insert(BEN, [NOTES, OWN].into());
    provider.put(NOTES, Key("n1"), "the launch plan for orion");
    provider.put(NOTES, Key("n2"), "orion budget draft for orion");
    provider.put(NOTES, Key("n3"), "holiday list");
    provider.put(MAIL, Key("m1"), "orion launch moved to june");
    provider.put(MAIL, Key("m2"), "lunch menu");
    provider.put(MAIL, Key("n1"), "orion copy in the mail");
    provider.put(OWN, Key("o1"), "orion retro notes");
    provider.put(OWN, Key("o2"), "orion salary table");
    provider
}

pub fn config(ben_alone: &[Key]) -> Config {
    let principals = |key: Key| match ben_alone.contains(&key) {
        true => [BEN].into(),
        false => [ANA, BEN].into(),
    };
    Config {
        workspace: "desk",
        version: Version(1),
        bind_wait: 5,
        own: [Key("o1"), Key("o2")]
            .map(|key| (key, principals(key)))
            .into(),
        own_store: Default::default(),
    }
}

#[cfg(feature = "mutants")]
pub fn make_with(config: Config, flaw: Flaw, picks: Picks, store: Store) -> Consumer {
    Consumer::started(config, picks, store).with_flaw(flaw)
}

#[cfg(not(feature = "mutants"))]
pub fn make_with(config: Config, _: Flaw, picks: Picks, store: Store) -> Consumer {
    Consumer::started(config, picks, store)
}

pub fn make(config: Config, flaw: Flaw) -> Consumer {
    let starts = STARTS.replace(STARTS.get() + 1);
    let store = Store {
        starts,
        ..Store::default()
    };
    make_with(config, flaw, UNDER.get().1, store)
}

pub fn bound(flaw: Flaw, provider: Provider) -> Result<(World, Consumer), String> {
    let mut world = World::new(provider);
    let mut consumer = make(config(&[]), flaw);
    same!(consumer.bind(&mut world, ANA, &ALL, None), BindEnd::Bound);
    Ok((world, consumer))
}

pub fn found(end: FindEnd) -> Result<Found, String> {
    match end {
        FindEnd::Found(found) => Ok(found),
        other => Err(format!("{other:?} where an answer stands")),
    }
}

pub fn passed_over(record: &[Entry]) -> (usize, usize) {
    let ignored = |entry: &&Entry| matches!(entry, Entry::Ignored(Some(_)));
    (record.iter().filter(ignored).count(), record.len())
}

pub fn keys(hits: &[Hit]) -> Vec<(Source, &'static str)> {
    hits.iter().map(|hit| (hit.source, hit.key.0)).collect()
}

pub fn need(query: &'static str, needed: &[Source], tries: u32) -> Need {
    Need {
        query,
        sources: ALL.to_vec(),
        needed: needed.to_vec(),
        limit: 9,
        wait: 5,
        tries,
    }
}

pub fn shown(verdict: &Verdict) -> Vec<(Source, &'static str)> {
    match verdict {
        Verdict::Go(evidence) => evidence
            .items
            .iter()
            .map(|item| (item.source, item.key.0))
            .collect(),
        _ => Vec::new(),
    }
}

pub const ORION: [(Source, &str); 6] = [
    (NOTES, "n2"),
    (MAIL, "m1"),
    (MAIL, "n1"),
    (NOTES, "n1"),
    (OWN, "o1"),
    (OWN, "o2"),
];

pub fn plain() -> Vec<Case> {
    plain::cases()
}

pub fn controls() -> Vec<Case> {
    let mut cases = bind::cases();
    cases.extend(find::cases());
    cases.extend(read::cases());
    cases.extend(replay::cases());
    cases
}

pub fn run(case: &Case, flaw: Flaw) -> Outcome {
    let run = case.run;
    match std::panic::catch_unwind(move || run(flaw)) {
        Ok(outcome) => outcome,
        Err(_) => Err(format!("{} panics", case.name)),
    }
}
