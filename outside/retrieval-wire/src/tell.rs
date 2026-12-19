use crate::cases::{ALL, ANA, BEN, NOTES, config, make, provider};
use crate::consumer::Consumer;
use crate::flaw::Flaw;
use crate::provider::{Outage, Stray};
use crate::rows::{rows, two_valued};
use crate::wire::{BindReply, BindingId, Key, Reply, Version};
use crate::world::World;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum At {
    Bind,
    Find,
    Read,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Told {
    Differ,
    Same,
    Silent,
}

#[derive(Debug, Clone)]
pub struct Seen {
    pub at: At,
    pub failure: &'static str,
    pub reply: Option<Reply>,
}

#[derive(Debug, Clone)]
pub struct Pair {
    pub at: At,
    pub left: &'static str,
    pub right: &'static str,
    pub rows: Told,
    pub wide: Told,
    pub two: Told,
}

type Lay = fn(&mut World);

const N1: Key = Key("n1");
const SILENT: &str = "an outage of the provider, no reply";
const STATED: &str = "an outage of the provider, stated";
const OTHER_ID: &str = "a reply with another request id";
const LATE: &str = "a reply behind its deadline";
const CANCEL: &str = "a reply behind a cancel";

fn shared() -> Vec<(&'static str, Lay)> {
    vec![
        ("a denial", |world| {
            world.provider.controls.denied.insert(NOTES);
        }),
        ("an outage of one source", |world| {
            world.provider.controls.down.insert(NOTES);
        }),
        (STATED, |world| {
            world.provider.controls.outage = Outage::Stated
        }),
        (SILENT, |world| {
            world.provider.controls.outage = Outage::Silent
        }),
        (OTHER_ID, |world| {
            world.provider.controls.stray = Stray::Instead
        }),
        (LATE, |world| world.provider.controls.delay = 6),
        (CANCEL, |world| {
            world.provider.controls.delay = 3;
            world.cancel_at = Some(world.now + 2);
        }),
    ]
}

fn finds() -> Vec<(&'static str, Lay)> {
    let mut lays: Vec<(&'static str, Lay)> = vec![
        ("no matches", |_| {}),
        ("partial coverage of one source", |world| {
            let unreached = [(NOTES, [N1].into())].into();
            world.provider.controls.unreached = unreached;
        }),
        ("stale data", |world| {
            world.provider.freeze(NOTES);
            world.provider.put(NOTES, Key("n4"), "plan b");
        }),
        ("a hidden key", |world| {
            world.provider.put(NOTES, Key("z1"), "zebra");
            world.provider.hide(ANA, NOTES, Key("z1"));
        }),
        ("a denial of every source", |world| {
            world.provider.controls.denied = ALL.into();
        }),
    ];
    lays.extend(shared());
    lays
}

fn reads() -> Vec<(&'static str, Lay)> {
    let mut lays: Vec<(&'static str, Lay)> = vec![
        ("content", |_| {}),
        ("a changed revision", |world| {
            world.provider.put(NOTES, N1, "orion plan, second draft");
        }),
        ("a missing key", |world| world.provider.remove(NOTES, N1)),
        ("stale data", |world| {
            world.provider.freeze(NOTES);
            world.provider.put(NOTES, N1, "orion plan, second draft");
            world.provider.controls.stale_reads = true;
        }),
        ("a hidden key", |world| world.provider.hide(ANA, NOTES, N1)),
        ("a hidden key, read as denied", |world| {
            world.provider.hide(ANA, NOTES, N1);
            world.provider.controls.hidden_reads_denied = true;
        }),
    ];
    lays.extend(shared());
    lays
}

fn binds() -> Vec<(&'static str, Lay)> {
    vec![
        ("a binding", |_| {}),
        ("an incompatible version, refused", |world| {
            world.provider.versions = [Version(2)].into();
        }),
        ("an incompatible version, bound under another", |world| {
            world.provider.versions = [Version(2)].into();
            world.provider.controls.lower_version = Some(Version(2));
        }),
        ("an untrusted workspace", |world| {
            world.provider.workspaces.clear()
        }),
        ("an unknown principal", |world| {
            world.provider.grants.remove(ANA);
        }),
        ("no source granted", |world| {
            world.provider.grants.insert(ANA, [].into());
        }),
        ("a session is needed", |world| {
            world.provider.needs_session = true
        }),
        (SILENT, |world| {
            world.provider.controls.outage = Outage::Silent
        }),
        (LATE, |world| world.provider.controls.delay = 6),
        ("a reply to an earlier Bind of another principal", |world| {
            world.provider.grants.insert(BEN, ALL.into());
            world.provider.controls.delay = 6;
            let mut earlier = Consumer::new(config(&[]));
            earlier.bind(world, BEN, &ALL, None);
            world.provider.controls.delay = 3;
        }),
    ]
}

fn seen_at(at: At, failure: &'static str, lay: Lay) -> Seen {
    let mut world = World::new(provider());
    let mut consumer = make(config(&[]), Flaw::None);
    if at == At::Bind {
        lay(&mut world);
        consumer.bind(&mut world, ANA, &ALL, None);
        let reply = world.sent.first().map(|(_, reply)| reply.clone());
        return Seen { at, failure, reply };
    }
    consumer.bind(&mut world, ANA, &ALL, None);
    if at == At::Read {
        consumer.find(&mut world, "orion", &ALL, 9, 5);
    }
    lay(&mut world);
    let before = world.sent.len();
    match at {
        At::Find => drop(consumer.find(&mut world, "zebra", &ALL, 9, 5)),
        _ => drop(consumer.read(&mut world, NOTES, N1, 5)),
    }
    let reply = world.sent.get(before).map(|(_, reply)| reply.clone());
    Seen { at, failure, reply }
}

pub fn seen() -> Vec<Seen> {
    let groups = [
        (At::Bind, binds()),
        (At::Find, finds()),
        (At::Read, reads()),
    ];
    let of_group = |(at, lays): (At, Vec<(&'static str, Lay)>)| {
        let seen = move |(failure, lay): (&'static str, Lay)| seen_at(at, failure, lay);
        lays.into_iter().map(seen)
    };
    groups.into_iter().flat_map(of_group).collect()
}

pub fn masked(reply: &Reply) -> Reply {
    match reply {
        Reply::Bind(BindReply::Bound(binding)) => {
            let mut binding = binding.clone();
            binding.id = BindingId(0);
            Reply::Bind(BindReply::Bound(binding))
        }
        other => other.clone(),
    }
}

fn told<T: PartialEq>(left: Option<T>, right: Option<T>) -> Told {
    match (left, right) {
        (Some(left), Some(right)) if left == right => Told::Same,
        (Some(_), Some(_)) => Told::Differ,
        _ => Told::Silent,
    }
}

pub fn pairs() -> Vec<Pair> {
    let seen = seen();
    let mut pairs = Vec::new();
    for (index, left) in seen.iter().enumerate() {
        for right in seen[index + 1..].iter().filter(|right| right.at == left.at) {
            let wide = |seen: &Seen| seen.reply.as_ref().map(masked);
            let narrow = |seen: &Seen| wide(seen).as_ref().map(rows);
            let two = |seen: &Seen| wide(seen).as_ref().map(two_valued);
            pairs.push(Pair {
                at: left.at,
                left: left.failure,
                right: right.failure,
                rows: told(narrow(left), narrow(right)),
                wide: told(wide(left), wide(right)),
                two: told(two(left), two(right)),
            });
        }
    }
    pairs
}
