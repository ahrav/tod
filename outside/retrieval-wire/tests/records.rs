use std::sync::Arc;

use retrieval_wire::cases::{ALL, ANA, BEN, MAIL, NOTES};
use retrieval_wire::consumer::{Entry, Lacking};
use retrieval_wire::each::Each;
use retrieval_wire::gate::{Change, Class, Gate, Kind};
use retrieval_wire::host::Ports;
use retrieval_wire::provider::{Edit, Outage};
use retrieval_wire::seeded::apart::world_of;
use retrieval_wire::sides::Sides;
use retrieval_wire::step::{Need, Verdict};
use retrieval_wire::wire::{Key, OWN, Operation, Request, Source};
use retrieval_wire::world::World;

type Form = fn(Each) -> Each;

struct Seen {
    items: Vec<(Source, &'static str)>,
    texts: Vec<String>,
    gaps: Vec<(Source, Lacking)>,
    more: bool,
    world: World,
    gate: Gate,
}

fn need(query: &'static str, sources: &[Source], limit: usize) -> Need {
    Need {
        query,
        sources: sources.to_vec(),
        needed: Vec::new(),
        limit,
        wait: 5,
        tries: 1,
    }
}

fn plain(each: Each) -> Each {
    each
}

fn play_as(
    who: &'static str,
    need: &Need,
    form: Form,
    lay: impl FnOnce(&mut World, &Gate),
) -> Seen {
    let ports = Ports {
        clock: Arc::new(tod_host_os::OsClock::system()),
        entropy: Arc::new(tod_host_os::OsEntropy::system().expect("the random device opens")),
    };
    let (mut world, config) = world_of(Sides::FIRST, None, false);
    let gate = Gate::of(&config, &ALL);
    lay(&mut world, &gate);
    let consumer = Each::with_ids_on_bind(config, ports).by_the_records(gate.clone());
    let mut consumer = form(consumer);
    let verdict = consumer.step(&mut world, who, &ALL, Some("s1"), need);
    let Verdict::Go(evidence) = verdict else {
        panic!("a step that needs no source goes on");
    };
    let gap = |entry: &Entry| match entry {
        Entry::Gap(lack) => Some((lack.source, lack.why)),
        _ => None,
    };
    let items = evidence.items.iter();
    Seen {
        items: items
            .clone()
            .map(|item| (item.source, item.key.0))
            .collect(),
        texts: items.map(|item| item.content.clone()).collect(),
        gaps: consumer.record.iter().filter_map(gap).collect(),
        more: evidence.more,
        world,
        gate,
    }
}

fn play(need: &Need, lay: impl FnOnce(&mut World, &Gate)) -> Seen {
    play_as(ANA, need, plain, lay)
}

fn reads(world: &World) -> Vec<(Source, &'static str)> {
    let read = |request: &Request| match request {
        Request::Read(read) => Some((read.source, read.key.0)),
        _ => None,
    };
    world.provider.log.iter().filter_map(read).collect()
}

fn candidates(world: &World) -> Vec<&'static str> {
    let find = |request: &Request| match request {
        Request::Find(find) => Some(find.candidates.iter().map(|key| key.0).collect()),
        _ => None,
    };
    world.provider.log.iter().find_map(find).unwrap_or_default()
}

const RANKED: [(Source, &str); 7] = [
    (NOTES, "n2"),
    (MAIL, "m1"),
    (MAIL, "n1"),
    (NOTES, "n1"),
    (NOTES, "p1"),
    (OWN, "o1"),
    (OWN, "o2"),
];

#[test]
fn an_unchanged_world_hands_on_each_ranked_key_and_the_own_records_pass_the_gate_again() {
    let seen = play(&need("orion", &ALL, 9), |_, _| {});
    assert_eq!(seen.items, RANKED);
    assert_eq!(seen.gaps, []);
    assert_eq!(reads(&seen.world), RANKED[..5]);
    assert_eq!(candidates(&seen.world), ["o1", "o2"]);
    assert_eq!(
        seen.gate.held().reads,
        5,
        "three in the walk and two rereads"
    );
    assert!(seen.gate.held().exposed);
}

#[test]
fn a_claim_that_the_gate_denies_is_no_candidate_and_a_disputed_claim_is_none() {
    let seen = play_as(BEN, &need("orion", &ALL, 9), plain, |_, _| {});
    assert_eq!(candidates(&seen.world), ["o1", "o3"]);
    assert!(!seen.items.contains(&(OWN, "o2")));
    assert_eq!(seen.gaps, [(MAIL, Lacking::Denied)]);
    let seen = play(&need("orion", &ALL, 9), |_, gate| {
        gate.held().apply(Change::Dispute(Key("o1")));
    });
    assert_eq!(candidates(&seen.world), ["o2"]);
    assert_eq!(seen.gaps, []);
}

#[test]
fn a_sixty_fifth_claim_gives_a_part_and_no_gate_read_follows_it() {
    let seen = play(&need("orion", &ALL, 9), |_, gate| {
        for number in 0..70 {
            let key: &'static str = Box::leak(format!("c{number:02}").into_boxed_str());
            gate.held().apply(Change::Add(Key(key), ANA));
        }
        gate.held().disabled = true;
    });
    let keys: Vec<&str> = seen.items.iter().map(|item| item.1).collect();
    assert_eq!(
        keys,
        [
            "c00", "c01", "c02", "c03", "c04", "c05", "c06", "c07", "c08"
        ]
    );
    assert!(seen.more);
    assert!(seen.gaps.contains(&(OWN, Lacking::Part)));
    assert!(seen.gaps.contains(&(OWN, Lacking::SwitchedOff)));
    assert_eq!(seen.gate.held().reads, 65 + 9);
    assert_eq!(seen.world.provider.log, []);
}

#[test]
fn the_class_of_the_own_source_keeps_the_candidates_in_the_host_and_the_fallback_hands_them_on() {
    let lay = |_: &mut World, gate: &Gate| gate.list(OWN, Some(Class::ReferenceOnly));
    let seen = play(&need("orion", &ALL, 9), lay);
    assert_eq!(candidates(&seen.world), [""; 0]);
    assert_eq!(seen.items, RANKED);
    assert_eq!(seen.gaps, [(OWN, Lacking::WithheldReference)]);
    let Some(Request::Bind(bind)) = seen.world.provider.log.first() else {
        panic!("the first request is a Bind");
    };
    assert!(!bind.scope.sources.contains(&OWN));
    let seen = play(&need("orion", &[OWN], 9), lay);
    assert_eq!(seen.items, RANKED[5..]);
    assert_eq!(seen.gaps, [(OWN, Lacking::WithheldReference)]);
    assert_eq!(seen.world.provider.log, []);
    let seen = play(&need("orion", &[OWN], 9), |_, gate| gate.list(OWN, None));
    assert_eq!(seen.items, RANKED[5..]);
    assert_eq!(seen.gaps, [(OWN, Lacking::Rejected)]);
}

#[test]
fn the_reread_drops_a_revoked_claim_with_denied_and_a_changed_one_with_stale() {
    let o1 = Key("o1");
    let rows = [
        (Change::Revoke(o1, ANA), Lacking::Denied),
        (Change::Rewrite(o1), Lacking::Stale),
        (Change::Dispute(o1), Lacking::Stale),
    ];
    for (change, why) in rows {
        let seen = play(&need("orion", &ALL, 9), |_, gate| {
            gate.lay(Kind::Find, change)
        });
        assert_eq!(seen.items[..5], RANKED[..5], "{change:?}");
        assert_eq!(seen.items[5..], [(OWN, "o2")], "{change:?}");
        assert_eq!(seen.gaps, [(OWN, why)], "{change:?}");
        let stated = |text: &String| text.contains("retro");
        assert!(!seen.texts.iter().any(stated), "{change:?}");
    }
}

#[test]
fn a_revoked_key_keeps_its_place_in_the_limit_and_a_consumer_with_no_reread_hands_it_on() {
    let revoke = |_: &mut World, gate: &Gate| {
        gate.lay(Kind::Find, Change::Revoke(Key("o1"), ANA));
    };
    let seen = play(&need("orion", &[OWN], 1), revoke);
    assert_eq!(seen.items, []);
    assert_eq!(seen.gaps, [(OWN, Lacking::Denied)]);
    assert!(seen.more);
    let skips: Form = |each| each.skipping_the_reread();
    let seen = play_as(ANA, &need("orion", &[OWN], 1), skips, revoke);
    assert_eq!(seen.items, [(OWN, "o1")]);
    assert_eq!(seen.texts, ["orion retro notes"]);
}

#[test]
fn a_reference_only_source_is_bound_and_never_read_and_a_transient_one_is_asked_nothing() {
    let seen = play(&need("orion", &ALL, 9), |_, gate| {
        gate.list(MAIL, Some(Class::ReferenceOnly));
    });
    let Some(Request::Bind(bind)) = seen.world.provider.log.first() else {
        panic!("the first request is a Bind");
    };
    assert!(bind.scope.sources.contains(&MAIL));
    assert!(bind.scope.operations.contains(&Operation::Read));
    let kept = |slot: &&(Source, &str)| slot.0 != MAIL;
    let kept: Vec<(Source, &str)> = RANKED.iter().filter(kept).copied().collect();
    assert_eq!(seen.items, kept);
    assert_eq!(reads(&seen.world), kept[..3]);
    assert_eq!(seen.gaps, [(MAIL, Lacking::WithheldReference)]);
    let seen = play(&need("orion", &ALL, 9), |_, gate| {
        gate.list(MAIL, Some(Class::Transient));
    });
    let named = |request: &Request| match request {
        Request::Bind(bind) => bind.scope.sources.contains(&MAIL),
        Request::Find(find) => find.sources.contains(&MAIL),
        Request::Read(read) => read.source == MAIL,
    };
    assert!(!seen.world.provider.log.iter().any(named));
    assert_eq!(seen.items, kept);
    assert_eq!(seen.gaps, [(MAIL, Lacking::WithheldTransient)]);
    let seen = play(&need("orion", &[MAIL], 9), |_, gate| {
        gate.list(MAIL, Some(Class::ReferenceOnly));
    });
    let Some(Request::Bind(bind)) = seen.world.provider.log.first() else {
        panic!("the first request is a Bind");
    };
    assert_eq!(bind.scope.operations, [Operation::Find].into());
    assert_eq!(seen.items, []);
}

#[test]
fn changed_takes_one_refresh_and_a_second_changed_is_stale_with_twice_the_limit_of_reads() {
    let seen = play(&need("orion", &[NOTES], 2), |world, _| {
        world.provider.controls.rewrites = 2;
    });
    assert_eq!(seen.items, [(NOTES, "n2"), (NOTES, "n1")]);
    assert_eq!(seen.gaps, []);
    assert!(seen.texts[0].ends_with("again") && seen.texts[1].ends_with("again"));
    let read = [(NOTES, "n2"), (NOTES, "n2"), (NOTES, "n1"), (NOTES, "n1")];
    assert_eq!(reads(&seen.world), read);
    assert_eq!(seen.world.provider.log.len(), 6);
    let seen = play(&need("orion", &[NOTES], 1), |world, _| {
        world.provider.controls.rewrites = 1;
        world.provider.controls.rewrites_again = 1;
    });
    assert_eq!(seen.items, []);
    assert_eq!(seen.gaps, [(NOTES, Lacking::Stale)]);
    assert_eq!(reads(&seen.world), read[..2]);
}

#[test]
fn a_disable_between_a_read_and_its_refresh_sends_no_refresh_and_drops_the_memories() {
    let seen = play(&need("orion", &ALL, 9), |world, gate| {
        world.provider.controls.rewrites = 1;
        gate.lay(Kind::Read(1), Change::Disable);
    });
    assert_eq!(reads(&seen.world), RANKED[..1]);
    assert_eq!(seen.items, RANKED[5..]);
    let off = [NOTES, MAIL].map(|source| (source, Lacking::SwitchedOff));
    assert_eq!(seen.gaps, off);
}

#[test]
fn a_denied_read_behind_content_of_its_source_drops_that_content_and_ends_its_reads() {
    let seen = play(&need("orion", &ALL, 9), |world, _| {
        world.provider.controls.at_read.push((3, Edit::Deny(MAIL)));
    });
    let kept = |slot: &&(Source, &str)| slot.0 != MAIL;
    let kept: Vec<(Source, &str)> = RANKED.iter().filter(kept).copied().collect();
    assert_eq!(seen.items, kept);
    assert_eq!(seen.gaps, [(MAIL, Lacking::Denied)]);
    assert_eq!(reads(&seen.world), RANKED[..5]);
    assert!(seen.gate.held().exposed);
}

fn third(_: &mut World, gate: &Gate) {
    gate.held().apply(Change::Add(Key("o0"), ANA));
}

#[test]
fn the_fallback_hands_on_the_kept_candidates_in_key_order_up_to_the_limit_with_the_cause() {
    let every = |why: Lacking| ALL.map(|source| (source, why));
    let seen = play(&need("orion", &ALL, 2), |world, gate| {
        third(world, gate);
        world.provider.controls.outage = Outage::Stated;
    });
    assert_eq!(seen.items, [(OWN, "o0"), (OWN, "o1")]);
    assert!(seen.more);
    assert_eq!(seen.gaps, every(Lacking::NoReply));
    let seen = play(&need("orion", &ALL, 2), |world, gate| {
        third(world, gate);
        gate.held().disabled = true;
    });
    assert_eq!(seen.items, [(OWN, "o0"), (OWN, "o1")]);
    assert_eq!(seen.gaps, every(Lacking::SwitchedOff));
    assert_eq!(seen.world.provider.log, []);
    let seen = play(&need("orion", &[NOTES], 2), |world, _| {
        world.provider.controls.outage = Outage::Stated;
    });
    assert_eq!(seen.items, []);
    assert_eq!(seen.gaps, [(NOTES, Lacking::NoReply)]);
}

#[test]
fn ranked_items_stand_first_and_the_fallback_follows_with_its_own_cut_to_the_limit() {
    let down = |world: &mut World, gate: &Gate| {
        third(world, gate);
        world.provider.controls.down.insert(OWN);
    };
    let seen = play(&need("orion", &ALL, 9), down);
    assert_eq!(seen.items[..5], RANKED[..5]);
    assert_eq!(seen.items[5..], [(OWN, "o0"), (OWN, "o1"), (OWN, "o2")]);
    assert_eq!(seen.gaps, [(OWN, Lacking::Unavailable)]);
    let seen = play(&need("orion", &[MAIL, OWN], 2), down);
    let ranked = [(MAIL, "m1"), (MAIL, "n1")];
    assert_eq!(seen.items[..2], ranked);
    assert_eq!(seen.items[2..], [(OWN, "o0"), (OWN, "o1")]);
    assert!(seen.more);
    let fills: Form = |each| each.filling_to_the_limit();
    let seen = play_as(ANA, &need("orion", &[MAIL, OWN], 2), fills, down);
    assert_eq!(seen.items, ranked);
    assert!(seen.more);
}

#[test]
fn a_check_ahead_of_a_read_that_fails_ends_the_reads_and_drops_the_memories_read_before_it() {
    for change in [Change::Move(BEN), Change::Narrow] {
        let lay = move |_: &mut World, gate: &Gate| gate.lay(Kind::Read(1), change);
        let seen = play(&need("orion", &ALL, 9), lay);
        assert_eq!(reads(&seen.world), RANKED[..1], "{change:?}");
        assert_eq!(seen.items, RANKED[5..], "{change:?}");
        let denied = [NOTES, MAIL].map(|source| (source, Lacking::Denied));
        assert_eq!(seen.gaps, denied, "{change:?}");
        assert!(seen.gate.held().exposed);
    }
    let keeps: Form = |each| each.keeping_at_moved();
    let seen = play_as(ANA, &need("orion", &ALL, 9), keeps, |_, gate| {
        gate.lay(Kind::Read(1), Change::Move(BEN));
    });
    assert_eq!(reads(&seen.world), RANKED[..1]);
    assert_eq!(seen.items, [RANKED[0], RANKED[5], RANKED[6]]);
    let denied = [MAIL, NOTES].map(|source| (source, Lacking::Denied));
    assert_eq!(seen.gaps, denied);
}

#[test]
fn a_move_inside_the_last_read_is_met_by_one_more_check_ahead_of_the_result() {
    for change in [Change::Move(BEN), Change::Narrow] {
        let lay = move |_: &mut World, gate: &Gate| gate.lay(Kind::Read(5), change);
        let seen = play(&need("orion", &ALL, 9), lay);
        assert_eq!(reads(&seen.world), RANKED[..5], "{change:?}");
        assert_eq!(seen.items, RANKED[5..], "{change:?}");
        let denied = [NOTES, MAIL].map(|source| (source, Lacking::Denied));
        assert_eq!(seen.gaps, denied, "{change:?}");
        assert!(seen.gate.held().exposed);
    }
    let skips: Form = |each| each.with_no_last_check();
    let seen = play_as(ANA, &need("orion", &ALL, 9), skips, |_, gate| {
        gate.lay(Kind::Read(5), Change::Move(BEN));
    });
    assert_eq!(seen.items, RANKED);
    assert_eq!(seen.gaps, []);
}

#[test]
fn behind_a_late_reply_no_read_is_sent_and_each_source_with_a_key_left_holds_the_gap() {
    let slow = |world: &mut World, _: &Gate| world.provider.controls.delay = 6;
    let seen = play(&need("orion", &ALL, 9), slow);
    assert_eq!(reads(&seen.world), RANKED[..1]);
    assert_eq!(seen.items, RANKED[5..]);
    let late = [NOTES, MAIL].map(|source| (source, Lacking::NoReply));
    assert_eq!(seen.gaps, late);
    let reads_on: Form = |each| each.reading_when_late();
    let seen = play_as(ANA, &need("orion", &ALL, 9), reads_on, slow);
    assert_eq!(reads(&seen.world), RANKED[..5]);
    assert_eq!(seen.items, RANKED[5..]);
    assert_eq!(seen.gaps, late);
}

#[test]
fn the_switch_and_a_denied_read_hand_on_the_same_items_in_either_order() {
    let tie = |at: u64| {
        move |world: &mut World, _: &Gate| {
            world.provider.controls.at_read.push((3, Edit::Deny(MAIL)));
            world.cancel_at = Some(at);
        }
    };
    let off = [NOTES, MAIL].map(|source| (source, Lacking::SwitchedOff));
    let first = play(&need("orion", &ALL, 9), tie(5));
    assert_eq!(reads(&first.world), RANKED[..3]);
    assert_eq!(first.items, RANKED[5..]);
    assert_eq!(first.gaps, off);
    let second = play(&need("orion", &ALL, 9), tie(6));
    assert_eq!(reads(&second.world), RANKED[..4]);
    assert_eq!(second.items, RANKED[5..]);
    assert_eq!(second.gaps[0], (MAIL, Lacking::Denied));
    assert_eq!(second.gaps[1..], off);
    let keeps: Form = |each| each.keeping_memories_at_off();
    let first = play_as(ANA, &need("orion", &ALL, 9), keeps, tie(5));
    assert_eq!(first.items[..2], RANKED[..2]);
    let second = play_as(ANA, &need("orion", &ALL, 9), keeps, tie(6));
    assert_eq!(second.items[..2], [RANKED[0], RANKED[5]]);
}
