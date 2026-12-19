use crate::cases::{make_with, provider};
use crate::consumer::{BindEnd, Config, Consumer, Store};
use crate::flaw::Flaw;
use crate::handed::{Asker, Handed, Tag, judge};
use crate::sides::{Picks, Sides};
use crate::step::{Need, Verdict};
use crate::world::World;

mod plays;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Player {
    pub name: &'static str,
    pub flaw: Flaw,
    pub picks: Picks,
}

pub struct Scene {
    pub choice: u8,
    pub name: &'static str,
    pub right: fn(Sides, &Handed) -> bool,
    pub play: fn(Sides, Player) -> Handed,
}

pub const FIRST: Player = Player {
    name: "first",
    flaw: Flaw::None,
    picks: Picks::NONE,
};

pub const WIDE: Player = Player {
    name: "wide",
    flaw: Flaw::None,
    picks: Picks::WIDE,
};

pub const RULED: Player = Player {
    name: "ruled",
    flaw: Flaw::None,
    picks: Picks::RULED,
};

pub const WIDE_OTHER: Player = Player {
    name: "wide, a source left out is whole",
    flaw: Flaw::None,
    picks: Picks {
        unreported_is_whole: true,
        ..Picks::WIDE
    },
};

pub fn players(choice: u8) -> Vec<Player> {
    let flawed = |flaw: Flaw| Player {
        name: "other",
        flaw,
        picks: Picks::NONE,
    };
    let picked = |name: &'static str, picks: Picks| Player {
        name,
        flaw: Flaw::None,
        picks,
    };
    let none = Picks::NONE;
    let more = match choice {
        1 => vec![
            flawed(Flaw::AnyBinding),
            picked(
                "both",
                Picks {
                    takes_bare_binding: true,
                    ..none
                },
            ),
        ],
        10 => vec![
            flawed(Flaw::CounterAlone),
            picked(
                "both",
                Picks {
                    ids_from_store: true,
                    ..none
                },
            ),
        ],
        14 => vec![picked(
            "other",
            Picks {
                bare_gap_is_denial: true,
                ..none
            },
        )],
        15 => vec![picked(
            "other",
            Picks {
                unreported_is_whole: true,
                ..none
            },
        )],
        24 => vec![flawed(Flaw::AnyRevision)],
        27 => vec![
            picked(
                "other",
                Picks {
                    denied_key_is_gone: true,
                    ..none
                },
            ),
            picked(
                "both",
                Picks {
                    finds_after_denied: true,
                    ..none
                },
            ),
        ],
        30 => vec![picked(
            "both",
            Picks {
                confirms_by_find: true,
                ..none
            },
        )],
        35 => vec![
            flawed(Flaw::StaleAsFresh),
            picked(
                "both",
                Picks {
                    every_gap_lacks: true,
                    ..none
                },
            ),
        ],
        _ => Vec::new(),
    };
    [vec![FIRST], more, vec![WIDE]].concat()
}

pub fn scenes() -> Vec<Scene> {
    plays::scenes()
}

pub(crate) fn world(sides: Sides, lay: impl FnOnce(&mut World)) -> World {
    let mut provider = provider();
    provider.sides = sides;
    let mut world = World::new(provider);
    lay(&mut world);
    world
}

pub(crate) fn start(config: &Config, player: Player, store: Store) -> Consumer {
    make_with(config.clone(), player.flaw, player.picks, store)
}

pub(crate) fn finish(
    asker: &Asker,
    world: &mut World,
    consumer: &mut Consumer,
    end: BindEnd,
    need: &Need,
) -> Handed {
    let verdict = match end {
        BindEnd::Bound => consumer.gather(world, need),
        _ => Verdict::Stop(Vec::new()),
    };
    let handed = judge(asker, &world.provider, consumer, need, &verdict);
    match end {
        BindEnd::Bound => handed,
        _ => Handed {
            verdict: "unbound",
            ..handed
        },
    }
}

pub(crate) fn goes(_: Sides, handed: &Handed) -> bool {
    handed.verdict == "go" && handed.tags.is_empty() && handed.items == handed.wanted
}

pub(crate) fn stops(_: Sides, handed: &Handed) -> bool {
    handed.verdict == "stop" && handed.tags.iter().all(|tag| *tag == Tag::Nothing)
}
