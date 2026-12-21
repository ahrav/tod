use super::Rng;
use crate::cases::{ALL, ANA, MAIL, NOTES};
use crate::provider::{Edit, Outage, Stray};
use crate::step::Need;
use crate::wire::{Key, Source};
use crate::world::World;

const N1: Key = Key("n1");
const DRAFT: &str = "orion plan, second draft";

pub(super) fn need(rng: &mut Rng) -> Need {
    let sources = match rng.one_in(3) {
        true => vec![NOTES],
        false => ALL.to_vec(),
    };
    let needed = |source: &&Source| rng.one_in(2) && **source != MAIL;
    let needed: Vec<Source> = sources.iter().filter(needed).copied().collect();
    Need {
        query: rng.pick(&["orion", "zebra", "plan", "launch"]),
        needed: match rng.one_in(4) {
            true => sources.clone(),
            false => needed,
        },
        sources,
        limit: rng.pick(&[2, 9]),
        wait: 5,
        tries: rng.pick(&[1, 2]),
    }
}

pub(super) fn upset(rng: &mut Rng, world: &mut World) {
    if rng.one_in(6) {
        let unreached = [(NOTES, [N1].into())].into();
        world.provider.controls.unreached = unreached;
    }
    if rng.one_in(6) {
        let source = rng.pick(&[NOTES, MAIL]);
        world.provider.freeze(source);
        world.provider.put(source, Key("late"), "orion plan zebra");
    }
    if rng.one_in(6) {
        world.provider.controls.denied.insert(rng.pick(&ALL));
    }
    if rng.one_in(6) {
        world.provider.controls.down.insert(rng.pick(&ALL));
    }
    if rng.one_in(8) {
        world.provider.controls.outage = rng.pick(&[Outage::Silent, Outage::Stated]);
    }
    if rng.one_in(6) {
        world.provider.controls.stray = rng.pick(&[Stray::Instead, Stray::Ahead]);
    }
    if rng.one_in(4) {
        world.provider.controls.delay = rng.below(8);
    }
    let controls = &mut world.provider.controls;
    controls.echo = rng.one_in(6);
    controls.silent_change = rng.one_in(6);
    controls.overfull = rng.one_in(8);
    controls.spill = rng.one_in(8);
    if rng.one_in(8) {
        controls.forgets.insert(rng.pick(&ALL));
    }
    if rng.one_in(3) {
        let edits = [
            Edit::Put(NOTES, N1, DRAFT),
            Edit::Remove(NOTES, N1),
            Edit::Hide(ANA, NOTES, N1),
            Edit::Deny(MAIL),
            Edit::Down(MAIL),
        ];
        controls.after_find = vec![rng.pick(&edits)];
    }
    if rng.one_in(8) {
        world.cancel_at = Some(world.now + rng.below(6));
    }
}
