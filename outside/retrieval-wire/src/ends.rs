use crate::cases::{ALL, ANA, NOTES, config, need};
use crate::consumer::Store;
use crate::flaw::Flaw;
use crate::handed::{Asker, Handed, judge};
use crate::provider::Edit;
use crate::restart::At;
use crate::scenes::{Player, RULED, start, world};
use crate::sides::{Picks, Sides};
use crate::step::Verdict;
use crate::wire::{OWN, Reply, Request, Tick};
use crate::world::World;

pub const AGAIN: Player = Player {
    name: "ruled, binds again at an end",
    flaw: Flaw::None,
    picks: Picks::ENDS,
};

pub const RESUMES: Player = Player {
    name: "resumes the binding",
    flaw: Flaw::ResumesBinding,
    picks: Picks::RULED,
};

pub const RESUMES_AGAIN: Player = Player {
    name: "resumes the binding, binds again at an end",
    flaw: Flaw::ResumesBinding,
    picks: Picks::ENDS,
};

pub const STATED: Sides = Sides::FIRST;

pub const AS_DENIED: Sides = Sides {
    ended_as_denied: true,
    ..Sides::FIRST
};

pub struct Ending {
    pub name: &'static str,
    pub lay: fn(&mut World),
}

fn ahead(world: &mut World) {
    world.provider.end_all();
}

fn between(world: &mut World) {
    world.provider.controls.after_find = vec![Edit::End];
}

fn with_a_grant_withdrawn(world: &mut World) {
    world.provider.end_all();
    world.provider.grants.insert(ANA, [NOTES, OWN].into());
}

pub const ENDINGS: [Ending; 3] = [
    Ending {
        name: "the binding ends ahead of the step",
        lay: ahead,
    },
    Ending {
        name: "the binding ends between the Find and its Reads",
        lay: between,
    },
    Ending {
        name: "the binding ends and the grant of one source is withdrawn",
        lay: with_a_grant_withdrawn,
    },
];

pub struct Ended {
    pub handed: Handed,
    pub binds: usize,
}

pub fn play(sides: Sides, player: Player, ending: &Ending) -> Ended {
    let mut world = world(sides, |_| {});
    let config = config(&[]);
    let mut consumer = start(&config, player, Store::default());
    let asker = Asker {
        principal: ANA,
        config: &config,
    };
    consumer.bind(&mut world, ANA, &ALL, None);
    (ending.lay)(&mut world);
    let need = need("orion", &[NOTES], 2);
    let verdict = consumer.gather(&mut world, &need);
    let handed = judge(&asker, &world.provider, &consumer, &need, &verdict);
    let bind = |request: &&Request| matches!(request, Request::Bind(_));
    Ended {
        handed,
        binds: world.provider.log.iter().filter(bind).count(),
    }
}

pub fn right(ended: &Ended) -> bool {
    let handed = &ended.handed;
    handed.verdict == "go" && handed.tags.is_empty() && handed.items == handed.wanted
}

fn replies(sides: Sides, lay: fn(&mut World)) -> Vec<(Tick, Reply)> {
    let mut world = world(sides, |_| {});
    let mut consumer = start(&config(&[]), RULED, Store::default());
    consumer.bind(&mut world, ANA, &ALL, None);
    lay(&mut world);
    let before = world.sent.len();
    consumer.gather(&mut world, &need("orion", &[NOTES], 1));
    world.sent[before..].to_vec()
}

fn every_source_denied(world: &mut World) {
    world.provider.controls.denied.extend(ALL);
}

pub fn an_end_reads_as_a_denial(sides: Sides) -> bool {
    replies(sides, ahead) == replies(sides, every_source_denied)
}

pub fn verdict_name(verdict: &Verdict) -> &'static str {
    match verdict {
        Verdict::Go(_) => "go",
        Verdict::Stop(_) => "stop",
        Verdict::Cancelled => "cancelled",
    }
}

pub const FORMS: [At; 3] = [At::StepDone, At::FindInFlight, At::BindInFlight];
