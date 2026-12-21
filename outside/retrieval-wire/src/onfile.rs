use crate::cases::make_with;
use crate::consumer::Store;
use crate::files::{Crash, Made};
use crate::restart::{At, View, act_first, act_second, config, learned, world};
use crate::scenes::Player;
use crate::sides::Sides;
use crate::start::{Op, Start, WAYS, Way, life};
use crate::step::Verdict;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Laid {
    pub sides: Sides,
    pub way: Way,
    pub kind: Crash,
    pub middle: Option<usize>,
    pub at: At,
    pub ends: bool,
}

pub struct Played {
    pub first: u64,
    pub second: Option<u64>,
    pub view: Option<View>,
}

pub fn play(laid: Laid, player: Player, entries: bool) -> Played {
    let Laid { way, kind, at, .. } = laid;
    let mut files = Made::default();
    let mut world = world(laid.sides, entries);
    let config = config(entries);
    let mut start = Start::new(way);
    let number = start.number(&mut files, None).unwrap_or(1);
    let store = Store {
        starts: number - 1,
        ..Store::default()
    };
    let mut first = make_with(config.clone(), player.flaw, player.picks, store);
    act_first(&mut world, &mut first, at);
    if at == At::StepDone {
        start.finish(&mut files, None);
    }
    files.crash(kind);
    if let Some(stop) = laid.middle {
        life(&mut files, way, Some(stop), false);
        files.crash(kind);
    }
    if laid.ends {
        world.provider.end_all();
    }
    let second = life(&mut files, way, None, true).number;
    let view = second.map(|second| {
        let store = Store {
            starts: second - 1,
            ..first.store()
        };
        let mut second = make_with(config, player.flaw, player.picks, store);
        act_second(&mut world, &mut second, at)
    });
    Played {
        first: number,
        second,
        view,
    }
}

pub struct Row {
    pub laid: Laid,
    pub before: Option<Op>,
    pub first: u64,
    pub second: Option<u64>,
    pub verdict: &'static str,
    pub items: usize,
    pub learned: String,
}

impl Row {
    pub fn repeats(&self) -> bool {
        self.second == Some(self.first)
    }

    pub fn holds(&self) -> bool {
        self.second.is_some() && !self.repeats() && self.learned == "nothing" && self.items == 5
    }
}

pub fn row(laid: Laid, player: Player) -> Row {
    let with = play(laid, player, true);
    let without = play(laid, player, false);
    let (verdict, items) = match with.view.as_ref().map(|view| &view.verdict) {
        Some(Verdict::Go(evidence)) => ("go", evidence.items.len()),
        Some(Verdict::Stop(_)) => ("stop", 0),
        Some(Verdict::Cancelled) => ("cancelled", 0),
        None => ("no start", 0),
    };
    let learned = match (&with.view, &without.view) {
        (Some(with), Some(without)) => learned(with, without),
        (None, None) => "nothing".to_owned(),
        _ => "that the answers differ".to_owned(),
    };
    Row {
        laid,
        before: laid.middle.map(|at| laid.way.ops()[at]),
        first: with.first,
        second: with.second,
        verdict,
        items,
        learned,
    }
}

pub fn rows(player: Player) -> Vec<Row> {
    let mut rows = Vec::new();
    for way in WAYS {
        for kind in [Crash::Death, Crash::Power] {
            for middle in [None].into_iter().chain((0..way.ops().len()).map(Some)) {
                for at in [At::StepDone, At::FindInFlight, At::BindInFlight] {
                    let laid = Laid {
                        sides: Sides::FIRST,
                        way,
                        kind,
                        middle,
                        at,
                        ends: false,
                    };
                    rows.push(row(laid, player));
                }
            }
        }
    }
    rows
}

pub fn two_alive(sides: Sides, player: Player, one_number: bool) -> crate::handed::Handed {
    use crate::cases::{ALL, ANA, BEN, NOTES, need};
    let mut world = crate::scenes::world(sides, |_| {});
    let config = crate::cases::config(&[]);
    let mut ana = crate::scenes::start(&config, player, Store::default());
    ana.bind(&mut world, ANA, &ALL, Some("s1"));
    let store = Store {
        starts: u64::from(!one_number),
        ..Store::default()
    };
    let mut ben = crate::scenes::start(&config, player, store);
    let end = ben.bind(&mut world, BEN, &ALL, Some("s1"));
    world.provider.controls.delay = 6;
    ana.find(&mut world, "orion", &ALL, 9, 5);
    world.provider.controls.delay = 3;
    let asker = crate::handed::Asker {
        principal: BEN,
        config: &config,
    };
    let need = need("zebra", &[NOTES], 1);
    crate::scenes::finish(&asker, &mut world, &mut ben, end, &need)
}
