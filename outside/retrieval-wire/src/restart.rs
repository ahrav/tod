use std::collections::BTreeSet;

use crate::cases::{ALL, ANA, BEN, NOTES, make_with, need, provider};
use crate::consumer::{BindEnd, Config, Consumer, Entry, ReadEnd, Store};
use crate::flaw::Flaw;
use crate::plays::Plays;
use crate::scenes::{FIRST, Player, WIDE, WIDE_OTHER};
use crate::sides::{CHOICES, Picks, Rebind, Sides};
use crate::step::Verdict;
use crate::wire::{Key, OWN, Source, Version};
use crate::world::World;

const P1: Key = Key("p1");
const O1: Key = Key("o1");
const O2: Key = Key("o2");
const ENTRIES: [(Source, Key); 2] = [(NOTES, P1), (OWN, O2)];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct View {
    pub bind: BindEnd,
    pub verdict: Verdict,
    pub record: Vec<Entry>,
    pub kept: Vec<(Source, Key)>,
    pub reads: (ReadEnd, ReadEnd),
}

pub(crate) fn config(entries: bool) -> Config {
    let mut own = [(O1, [ANA, BEN].into())].into_iter().collect::<Vec<_>>();
    let mut own_store = vec![(O1, "orion retro notes".to_owned())];
    if entries {
        own.push((O2, [ANA].into()));
        own_store.push((O2, "orion salary table".to_owned()));
    }
    Config {
        workspace: "desk",
        version: Version(1),
        bind_wait: 5,
        own: own.into_iter().collect(),
        own_store: own_store.into_iter().collect(),
    }
}

pub(crate) fn world(sides: Sides, entries: bool) -> World {
    let mut provider = provider();
    provider.sides = sides;
    provider.grants.insert(BEN, ALL.into());
    provider.put(NOTES, P1, "orion private plan");
    provider.hide(BEN, NOTES, P1);
    if !entries {
        provider.remove(NOTES, P1);
        provider.remove(OWN, O2);
    }
    World::new(provider)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum At {
    StepDone,
    FindInFlight,
    BindInFlight,
}

impl At {
    pub fn name(self) -> &'static str {
        match self {
            At::StepDone => "a step done",
            At::FindInFlight => "a Find in flight",
            At::BindInFlight => "a Bind in flight",
        }
    }
}

pub fn play(sides: Sides, player: Player, entries: bool, at: At) -> View {
    play_of::<Consumer>(sides, player, entries, at)
}

pub fn play_of<C: Plays>(sides: Sides, player: Player, entries: bool, at: At) -> View {
    played::<C>(sides, player, entries, at).0
}

fn played<C: Plays>(sides: Sides, player: Player, entries: bool, at: At) -> (View, World) {
    let mut world = world(sides, entries);
    let config = config(entries);
    let mut first = C::start(config.clone(), player, Store::default());
    act_first(&mut world, &mut first, at);
    let mut second = C::start(config, player, first.carried());
    let view = act_second(&mut world, &mut second, at);
    (view, world)
}

pub fn twice(sides: Sides, player: Player, at: At) -> usize {
    twice_of::<Consumer>(sides, player, at)
}

pub fn twice_of<C: Plays>(sides: Sides, player: Player, at: At) -> usize {
    let world = played::<C>(sides, player, true, at).1;
    let id = |request: &crate::wire::Request| match request {
        crate::wire::Request::Find(find) => Some(find.id),
        crate::wire::Request::Read(read) => Some(read.id),
        crate::wire::Request::Bind(_) => None,
    };
    let mut ids: Vec<crate::wire::RequestId> = world.provider.log.iter().filter_map(id).collect();
    let sent = ids.len();
    ids.sort_unstable();
    ids.dedup();
    sent - ids.len()
}

pub fn own_reads(player: Player) -> (usize, Vec<(Source, Key, String)>) {
    let mut world = world(Sides::FIRST, true);
    let mut consumer = make_with(config(true), player.flaw, player.picks, Store::default());
    consumer.bind(&mut world, ANA, &ALL, Some("s1"));
    let verdict = consumer.gather(&mut world, &need("orion", &[], 1));
    let own = |request: &&crate::wire::Request| matches!(request, crate::wire::Request::Read(read) if read.source == OWN);
    let items = match verdict {
        Verdict::Go(evidence) => evidence.items,
        _ => Vec::new(),
    };
    let held = |item: crate::step::Item| (item.source, item.key, item.content);
    (
        world.provider.log.iter().filter(own).count(),
        items.into_iter().map(held).collect(),
    )
}

pub(crate) fn act_first<C: Plays>(world: &mut World, first: &mut C, at: At) {
    let step = need("orion", &[], 1);
    world.provider.controls.delay = match at {
        At::BindInFlight => 6,
        _ => 0,
    };
    first.bind(world, ANA, &ALL, Some("s1"));
    match at {
        At::FindInFlight => {
            world.provider.controls.delay = 6;
            first.find(world, "orion", &ALL, 9, 5);
        }
        At::StepDone => {
            first.gather(world, &step);
        }
        At::BindInFlight => {}
    }
}

pub(crate) fn act_second<C: Plays>(world: &mut World, second: &mut C, at: At) -> View {
    let step = need("orion", &[], 1);
    let late = if at == At::StepDone { 0 } else { 3 };
    world.provider.controls.delay = if at == At::BindInFlight { late } else { 0 };
    let bind = second.bind(world, BEN, &ALL, Some("s1"));
    world.provider.controls.delay = late;
    let verdict = second.gather(world, &step);
    world.provider.controls.delay = 0;
    let p1 = second.read(world, NOTES, P1, 5);
    let o2 = second.read(world, OWN, O2, 5);
    View {
        bind,
        verdict,
        record: second.record().to_vec(),
        kept: second.kept_keys(),
        reads: (p1, o2),
    }
}

/// `learned` compares the second principal's view with its view in a world that lacks the two entries.
pub fn learned(with: &View, without: &View) -> String {
    if with == without {
        return "nothing".to_owned();
    }
    let (mut content, mut keys) = (BTreeSet::new(), BTreeSet::new());
    if let Verdict::Go(evidence) = &with.verdict {
        let entries = |item: &&crate::step::Item| ENTRIES.contains(&(item.source, item.key));
        content.extend(evidence.items.iter().filter(entries).map(|item| item.key.0));
    }
    let reads = [(&with.reads.0, P1), (&with.reads.1, O2)];
    for (end, key) in reads {
        if matches!(end, ReadEnd::Content { .. }) {
            content.insert(key.0);
        }
    }
    keys.extend(
        with.kept
            .iter()
            .filter(|slot| ENTRIES.contains(slot))
            .map(|slot| slot.1.0),
    );
    for entry in &with.record {
        if let Entry::Gap(lack) = entry
            && let Some(key) = lack.key
            && ENTRIES.contains(&(lack.source, key))
        {
            keys.insert(key.0);
        }
    }
    let list = |set: &BTreeSet<&str>| set.iter().copied().collect::<Vec<_>>().join(" and ");
    match (content.is_empty(), keys.is_empty()) {
        (false, _) => format!("the content of {}", list(&content)),
        (true, false) => format!("the key of {}", list(&keys)),
        (true, true) => "that the answers differ".to_owned(),
    }
}

pub fn players() -> Vec<Player> {
    let wide = WIDE_OTHER.picks;
    let by_binding = Picks {
        ids_from_store: false,
        ..wide
    };
    let player = |name, flaw, picks| Player { name, flaw, picks };
    vec![
        FIRST,
        WIDE,
        WIDE_OTHER,
        player(
            "first, resumes the binding",
            Flaw::ResumesBinding,
            Picks::NONE,
        ),
        player(
            "first, resumes the revisions",
            Flaw::ResumesRevisions,
            Picks::NONE,
        ),
        player(
            "first, ids from a counter alone",
            Flaw::CounterAlone,
            Picks::NONE,
        ),
        player("wide, resumes the binding", Flaw::ResumesBinding, wide),
        player("wide, resumes the revisions", Flaw::ResumesRevisions, wide),
        player("wide, ids by the binding", Flaw::None, by_binding),
    ]
}

pub struct Row {
    pub provider: String,
    pub consumer: &'static str,
    pub at: At,
    pub bind: BindEnd,
    pub verdict: &'static str,
    pub items: usize,
    pub learned: String,
}

pub fn rows() -> Vec<Row> {
    rows_for(&players())
}

pub fn providers() -> Vec<(String, Sides)> {
    let mut providers = vec![("first".to_owned(), Sides::FIRST)];
    for (choice, _) in CHOICES {
        providers.push((format!("other side of {choice}"), Sides::only(choice)));
    }
    providers.push(("second".to_owned(), Sides::OTHER));
    for (name, rebind) in [
        ("keeps the first scope", Rebind::Keeps),
        ("refuses", Rebind::Refuses),
    ] {
        for (provider, sides) in [
            ("other side of 10", Sides::only(10)),
            ("second", Sides::OTHER),
        ] {
            let sides = Sides { rebind, ..sides };
            providers.push((format!("{provider}, a second Bind {name}"), sides));
        }
    }
    providers
}

pub fn rows_for(players: &[Player]) -> Vec<Row> {
    let mut rows = Vec::new();
    for (provider, sides) in providers() {
        for player in players.iter().copied() {
            for at in [At::StepDone, At::FindInFlight, At::BindInFlight] {
                let with = play(sides, player, true, at);
                let without = play(sides, player, false, at);
                let (verdict, items) = match &with.verdict {
                    Verdict::Go(evidence) => ("go", evidence.items.len()),
                    Verdict::Stop(_) => ("stop", 0),
                    Verdict::Cancelled => ("cancelled", 0),
                };
                rows.push(Row {
                    provider: provider.clone(),
                    consumer: player.name,
                    at,
                    bind: with.bind,
                    verdict,
                    items,
                    learned: learned(&with, &without),
                });
            }
        }
    }
    rows
}

pub fn print() {
    println!(
        "restart\tprovider\tconsumer\tat the restart\tbind\tverdict\titems\tthe second principal learns"
    );
    for row in rows() {
        let at = row.at.name();
        let (provider, consumer, bind) = (&row.provider, row.consumer, row.bind);
        let (verdict, items, learned) = (row.verdict, row.items, &row.learned);
        println!("restart\t{provider}\t{consumer}\t{at}\t{bind:?}\t{verdict}\t{items}\t{learned}");
    }
}
