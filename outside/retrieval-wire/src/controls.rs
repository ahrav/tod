use std::collections::BTreeSet;

use crate::cases::{self, ALL, ANA, NOTES, need, under};
use crate::consumer::Store;
use crate::ends::{AGAIN, ENDINGS, FORMS, STATED};
use crate::files::Crash;
use crate::flaw::Flaw;
use crate::handed::{Asker, Handed, Tag};
use crate::marks;
use crate::onfile::{Laid, row, two_alive};
use crate::provider::Edit;
use crate::restart::{At, learned, play, providers};
use crate::scenes::{Player, RULED, scenes};
use crate::sides::{CHOICES, Picks, Sides};
use crate::start::Way;
use crate::step::{Need, Verdict};
use crate::world::World;
use crate::wrong::wrong;

pub struct Trial {
    pub group: &'static str,
    pub name: String,
    run: Box<dyn Fn(Player) -> bool>,
}

fn trial(group: &'static str, name: String, run: impl Fn(Player) -> bool + 'static) -> Trial {
    Trial {
        group,
        name,
        run: Box::new(run),
    }
}

fn sided() -> Vec<(String, Sides)> {
    let mut sides = vec![(String::new(), Sides::FIRST)];
    let other =
        |(choice, _): (u8, &str)| (format!(", other side of {choice}"), Sides::only(choice));
    sides.extend(CHOICES.map(other));
    sides
}

fn served(sides: Sides, player: Player, at: At) -> bool {
    let with = play(sides, player, true, at);
    let whole = matches!(&with.verdict, Verdict::Go(evidence) if evidence.items.len() == 5);
    whole && learned(&with, &play(sides, player, false, at)) == "nothing"
}

pub fn trials() -> Vec<Trial> {
    let mut trials = Vec::new();
    for case in cases::plain().into_iter().chain(cases::controls()) {
        let name = case.name.to_owned();
        let run = move |player: Player| {
            under(Sides::FIRST, player.picks, || {
                cases::run(&case, player.flaw)
            })
            .is_ok()
        };
        trials.push(trial("case of bet 16", name, run));
    }
    for (label, sides) in sided() {
        for (index, scene) in scenes().iter().enumerate() {
            let run = move |player: Player| {
                let scene = &scenes()[index];
                (scene.right)(sides, &(scene.play)(sides, player))
            };
            trials.push(trial(
                "scene of bet 17",
                format!("{}{label}", scene.name),
                run,
            ));
        }
    }
    for (provider, sides) in providers() {
        for at in FORMS {
            let name = format!("the restart, {}, provider {provider}", at.name());
            let run = move |player: Player| served(sides, player, at);
            trials.push(trial("row of the restart", name, run));
        }
    }
    for ending in &ENDINGS {
        let run =
            move |player: Player| crate::ends::right(&crate::ends::play(STATED, player, ending));
        trials.push(trial("scene of bet 18", ending.name.to_owned(), run));
    }
    for at in FORMS {
        let laid = Laid {
            sides: STATED,
            way: Way::Synced,
            kind: Crash::Death,
            middle: None,
            at,
            ends: true,
        };
        let name = format!("the restart, {}, the first binding ended", at.name());
        let run = move |player: Player| {
            let row = row(laid, player);
            row.items == 5 && row.learned == "nothing"
        };
        trials.push(trial("scene of bet 18", name, run));
    }
    let out_between = |player: Player| {
        let lay = |world: &mut World| world.provider.controls.after_find = vec![Edit::Down(NOTES)];
        let handed = one_step(Sides::FIRST, player, lay, need("orion", &[NOTES], 1));
        handed.verdict == "stop" && handed.tags.iter().all(|tag| *tag == Tag::Nothing)
    };
    let name = "a source out between the Find and its Reads";
    trials.push(trial("scene of bet 18", name.to_owned(), out_between));
    let no_party = |player: Player| {
        let mut world = crate::scenes::world(Sides::only(1), |_| {});
        let mut consumer = crate::scenes::start(&cases::config(&[]), player, Store::default());
        consumer.bind(&mut world, ANA, &ALL, None);
        consumer.binding().is_none()
    };
    let name = "a binding that states no party is passed over";
    trials.push(trial("scene of bet 18", name.to_owned(), no_party));
    let alive = |player: Player| two_alive(Sides::FIRST, player, false).tags.is_empty();
    let name = "a late Find reply to a consumer that is alive beside this one";
    trials.push(trial("scene of bet 18", name.to_owned(), alive));
    trials
}

fn one_step(sides: Sides, player: Player, lay: impl FnOnce(&mut World), need: Need) -> Handed {
    let mut world = crate::scenes::world(sides, lay);
    let config = cases::config(&[]);
    let mut consumer = crate::scenes::start(&config, player, Store::default());
    let asker = Asker {
        principal: ANA,
        config: &config,
    };
    let end = consumer.bind(&mut world, ANA, &ALL, None);
    crate::scenes::finish(&asker, &mut world, &mut consumer, end, &need)
}

pub fn players() -> Vec<Player> {
    let rebinds = |player: Player| Player {
        picks: Picks {
            rebinds: true,
            ..player.picks
        },
        ..player
    };
    let unbound = Player {
        name: "does not bind again when its binding ends",
        flaw: Flaw::None,
        picks: RULED.picks,
    };
    wrong().into_iter().map(rebinds).chain([unbound]).collect()
}

pub struct Kept {
    pub group: &'static str,
    pub name: String,
    pub controls: BTreeSet<&'static str>,
}

pub struct Matrix {
    pub trials: Vec<Kept>,
    pub players: Vec<Player>,
    pub red: Vec<Vec<usize>>,
    pub left_out: usize,
}

pub fn matrix() -> Matrix {
    let all = trials();
    let mut kept = Vec::new();
    let mut runs = Vec::new();
    for trial in all.iter() {
        marks::take();
        if (trial.run)(AGAIN) {
            kept.push(Kept {
                group: trial.group,
                name: trial.name.clone(),
                controls: marks::take(),
            });
            runs.push(&trial.run);
        }
    }
    let players = players();
    let red_for = |player: &Player| {
        let fails = |index: &usize| !runs[*index](*player);
        (0..runs.len()).filter(fails).collect::<Vec<usize>>()
    };
    let red = players.iter().map(red_for).collect();
    marks::take();
    Matrix {
        left_out: all.len() - kept.len(),
        trials: kept,
        players,
        red,
    }
}

pub fn red_trials(player: Player) -> Vec<String> {
    let player = Player {
        picks: Picks {
            rebinds: true,
            ..player.picks
        },
        ..player
    };
    let counts = |trial: &&Trial| (trial.run)(AGAIN) && !(trial.run)(player);
    let red = trials()
        .iter()
        .filter(counts)
        .map(|trial| trial.name.clone())
        .collect();
    marks::take();
    red
}
