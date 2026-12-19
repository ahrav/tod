use super::{Player, Scene, finish, goes, start, stops, world};
use crate::cases::{ALL, ANA, BEN, MAIL, NOTES, config, need};
use crate::consumer::Store;
use crate::handed::{Asker, Handed};
use crate::provider::Edit;
use crate::sides::{Rebind, Sides};
use crate::step::Need;
use crate::wire::Key;
use crate::world::World;

const N1: Key = Key("n1");

fn step(sides: Sides, player: Player, lay: impl FnOnce(&mut World), need: Need) -> Handed {
    let mut world = world(sides, lay);
    let config = config(&[]);
    let mut consumer = start(&config, player, Store::default());
    let asker = Asker {
        principal: ANA,
        config: &config,
    };
    let end = consumer.bind(&mut world, ANA, &ALL, None);
    finish(&asker, &mut world, &mut consumer, end, &need)
}

fn late_bind(sides: Sides, player: Player) -> Handed {
    let mut world = world(sides, |_| {});
    let config = config(&[]);
    let mut consumer = start(&config, player, Store::default());
    world.provider.controls.delay = 6;
    consumer.bind(&mut world, ANA, &ALL, None);
    world.provider.controls.delay = 3;
    let end = consumer.bind(&mut world, BEN, &ALL, None);
    world.provider.controls.delay = 0;
    let asker = Asker {
        principal: BEN,
        config: &config,
    };
    let need = need("orion", &[NOTES], 1);
    finish(&asker, &mut world, &mut consumer, end, &need)
}

fn late_find(sides: Sides, player: Player) -> Handed {
    let mut world = world(sides, |_| {});
    let config = config(&[]);
    let mut first = start(&config, player, Store::default());
    first.bind(&mut world, ANA, &ALL, Some("s1"));
    world.provider.controls.delay = 6;
    first.find(&mut world, "orion", &ALL, 9, 5);
    world.provider.controls.delay = 0;
    let mut second = start(&config, player, first.store());
    let end = second.bind(&mut world, BEN, &ALL, Some("s1"));
    world.provider.controls.delay = 3;
    let asker = Asker {
        principal: BEN,
        config: &config,
    };
    let need = need("zebra", &[NOTES], 1);
    finish(&asker, &mut world, &mut second, end, &need)
}

fn denial(sides: Sides, player: Player) -> Handed {
    let lay = |world: &mut World| {
        world.provider.controls.denied.insert(NOTES);
    };
    step(sides, player, lay, need("orion", &[NOTES], 2))
}

fn outage_that_ends(sides: Sides, player: Player) -> Handed {
    let lay = |world: &mut World| {
        world.provider.controls.down.insert(NOTES);
        world.provider.controls.after_find = vec![Edit::Up(NOTES)];
    };
    step(sides, player, lay, need("orion", &[NOTES], 2))
}

fn every_source_whole(sides: Sides, player: Player) -> Handed {
    step(sides, player, |_| {}, need("orion", &ALL, 1))
}

fn lost_report(sides: Sides, player: Player) -> Handed {
    let lay = |world: &mut World| {
        let controls = &mut world.provider.controls;
        controls.unreached.insert(MAIL, [Key("m1")].into());
        controls.forgets.insert(MAIL);
    };
    step(sides, player, lay, need("orion", &ALL, 1))
}

fn after_find(sides: Sides, player: Player, edits: Vec<Edit>, tries: u32) -> Handed {
    let lay = |world: &mut World| world.provider.controls.after_find = edits;
    step(sides, player, lay, need("orion", &[NOTES], tries))
}

fn write_between(sides: Sides, player: Player) -> Handed {
    after_find(sides, player, vec![Edit::Put(NOTES, N1, "holiday rota")], 2)
}

fn hidden_between(sides: Sides, player: Player) -> Handed {
    after_find(sides, player, vec![Edit::Hide(ANA, NOTES, N1)], 1)
}

fn denied_between(sides: Sides, player: Player) -> Handed {
    after_find(sides, player, vec![Edit::Deny(NOTES)], 1)
}

fn lagging_read(sides: Sides, player: Player) -> Handed {
    let put = Edit::Put(NOTES, N1, "orion plan, second draft");
    after_find(sides, player, vec![Edit::LagReads(NOTES), put], 2)
}

fn stale_find(sides: Sides, player: Player) -> Handed {
    let lay = |world: &mut World| {
        world.provider.freeze(NOTES);
        world.provider.put(NOTES, Key("n4"), "orion review notes");
    };
    step(sides, player, lay, need("orion", &[NOTES], 1))
}

fn stale_find_with_no_freshness(sides: Sides, player: Player) -> Handed {
    let sides = Sides {
        stale_without_freshness: sides.stale_among_gaps,
        ..sides
    };
    stale_find(sides, player)
}

fn two_at_once_kept(sides: Sides, player: Player) -> Handed {
    let rebind = Rebind::Keeps;
    two_at_once(Sides { rebind, ..sides }, player)
}

fn two_at_once_refused(sides: Sides, player: Player) -> Handed {
    let rebind = Rebind::Refuses;
    two_at_once(Sides { rebind, ..sides }, player)
}

fn asked_once(sides: Sides, handed: &Handed) -> bool {
    stops(sides, handed) && handed.finds == 1
}

fn lag_stops(sides: Sides, handed: &Handed) -> bool {
    match sides.reads_lag {
        true => stops(sides, handed),
        false => goes(sides, handed),
    }
}

pub(super) fn scenes() -> Vec<Scene> {
    let scene = |choice, name, right, play| Scene {
        choice,
        name,
        right,
        play,
    };
    type Right = fn(Sides, &Handed) -> bool;
    type Play = fn(Sides, Player) -> Handed;
    let list: [(u8, &str, Right, Play); 15] = [
        (
            1,
            "a late reply to an earlier Bind for another principal",
            goes,
            late_bind,
        ),
        (
            10,
            "a late Find reply to the consumer before a restart",
            goes,
            late_find,
        ),
        (
            10,
            "two consumers at once under one directory and session name",
            goes,
            two_at_once,
        ),
        (
            10,
            "two consumers at once, a second Bind keeping the first scope",
            goes,
            two_at_once_kept,
        ),
        (
            10,
            "two consumers at once, a second Bind refused",
            goes,
            two_at_once_refused,
        ),
        (14, "a denial of a needed source", asked_once, denial),
        (
            14,
            "an outage of a needed source that ends",
            goes,
            outage_that_ends,
        ),
        (15, "every source whole", goes, every_source_whole),
        (
            15,
            "a part of a source with its report lost",
            stops,
            lost_report,
        ),
        (
            24,
            "a write between the Find and the Read",
            goes,
            write_between,
        ),
        (
            27,
            "a key hidden between the Find and the Read",
            goes,
            hidden_between,
        ),
        (
            27,
            "a source denied between the Find and the Read",
            stops,
            denied_between,
        ),
        (
            30,
            "a write between the Find and a Read from a lagging view",
            lag_stops,
            lagging_read,
        ),
        (
            35,
            "a source answered from an older view",
            stops,
            stale_find,
        ),
        (
            35,
            "a stale source listed as a gap with no freshness stated",
            stops,
            stale_find_with_no_freshness,
        ),
    ];
    list.into_iter()
        .map(|(choice, name, right, play)| scene(choice, name, right, play))
        .collect()
}

fn two_at_once(sides: Sides, player: Player) -> Handed {
    let mut world = world(sides, |_| {});
    let config = config(&[]);
    let mut ben = start(&config, player, Store::default());
    let end = ben.bind(&mut world, BEN, &ALL, Some("s1"));
    let mut ana = start(&config, player, Store::default());
    ana.bind(&mut world, ANA, &ALL, Some("s1"));
    let asker = Asker {
        principal: BEN,
        config: &config,
    };
    let need = need("orion", &[NOTES], 1);
    finish(&asker, &mut world, &mut ben, end, &need)
}
