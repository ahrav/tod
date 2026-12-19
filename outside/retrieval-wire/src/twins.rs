use crate::cases::{ALL, ANA, BEN, MAIL, NOTES, config};
use crate::consumer::Store;
use crate::provider::Edit;
use crate::scenes::{FIRST, start, world};
use crate::sides::Sides;
use crate::wire::{
    Bind, BindReply, BindingId, Key, Operation, Reply, Request, Scope, Tick, Version,
};
use crate::world::{Link, World};

const N1: Key = Key("n1");
const M1: Key = Key("m1");

type Lay = fn(&mut World, bool);
type Sent = Vec<(Tick, Reply)>;

pub struct Twin {
    pub choice: u8,
    pub name: &'static str,
    pub wanted_equal: bool,
    pub worlds: (Lay, Lay),
    pub rights: (&'static str, &'static str),
}

fn step(sides: Sides, lay: Lay) -> Sent {
    let mut world = world(sides, |world| lay(world, false));
    let mut consumer = start(&config(&[]), FIRST, Store::default());
    consumer.bind(&mut world, ANA, &ALL, None);
    consumer.find(&mut world, "orion", &ALL, 9, 5);
    lay(&mut world, true);
    consumer.read(&mut world, NOTES, N1, 5);
    world.sent
}

fn edit(world: &mut World, after: bool, edit: Edit) {
    if after {
        world.provider.apply(edit);
    }
}

fn denied(world: &mut World, after: bool) {
    edit(world, !after, Edit::Deny(NOTES));
}

fn out(world: &mut World, after: bool) {
    edit(world, !after, Edit::Down(NOTES));
}

fn never_written(world: &mut World, after: bool) {
    edit(world, !after, Edit::Remove(MAIL, M1));
}

fn part_and_report_lost(world: &mut World, after: bool) {
    if !after {
        let controls = &mut world.provider.controls;
        controls.unreached.insert(MAIL, [M1].into());
        controls.forgets.insert(MAIL);
    }
}

fn hidden_since(world: &mut World, after: bool) {
    edit(world, after, Edit::Hide(ANA, NOTES, N1));
}

fn denied_since(world: &mut World, after: bool) {
    edit(world, after, Edit::Deny(NOTES));
}

fn removed_since(world: &mut World, after: bool) {
    edit(world, after, Edit::Remove(NOTES, N1));
}

fn untouched(_: &mut World, _: bool) {}

fn written_behind_the_read_view(world: &mut World, after: bool) {
    edit(world, after, Edit::LagReads(NOTES));
    edit(
        world,
        after,
        Edit::Put(NOTES, N1, "orion plan, second draft"),
    );
}

pub fn twins() -> Vec<Twin> {
    let twin = |choice, name, wanted_equal, worlds, rights| Twin {
        choice,
        name,
        wanted_equal,
        worlds,
        rights,
    };
    vec![
        twin(
            14,
            "a denial of a source; an outage of it",
            false,
            (denied as Lay, out as Lay),
            ("the step asks once", "the step asks again"),
        ),
        twin(
            15,
            "a source whole; a source with a part lost and its report lost",
            false,
            (never_written, part_and_report_lost),
            ("the answer is whole", "one record is missing"),
        ),
        twin(
            27,
            "a key hidden since the Find; a source denied since the Find",
            false,
            (hidden_since, denied_since),
            ("the step goes on", "the step stops"),
        ),
        twin(
            27,
            "a key hidden since the Find; a key removed since the Find",
            true,
            (hidden_since, removed_since),
            ("the key leaves no trace", "the key leaves no trace"),
        ),
        twin(
            30,
            "a Read of current content; a Read one write behind",
            false,
            (untouched, written_behind_the_read_view),
            ("the content is current", "the content is one write behind"),
        ),
    ]
}

fn bind(principal: &'static str) -> Request {
    Request::Bind(Bind {
        scope: Scope {
            workspace: "desk",
            principal,
            sources: ALL.into(),
            operations: [Operation::Find, Operation::Read].into(),
        },
        session: None,
        version: Version(1),
        id: None,
    })
}

fn binds(sides: Sides, delays: (Tick, Tick)) -> (Sent, &'static str) {
    let mut world = world(sides, |world| {
        world.provider.grants.insert(BEN, ALL.into());
    });
    world.provider.controls.delay = delays.0;
    world.send(bind(ANA));
    world.now = 5;
    world.provider.controls.delay = delays.1;
    world.send(bind(BEN));
    let mut sent = world.sent.clone();
    sent.sort_by_key(|(tick, _)| *tick);
    let first = match &sent[0].1 {
        Reply::Bind(BindReply::Bound(binding)) => world.provider.made_for(binding.id),
        _ => None,
    };
    for (_, reply) in &mut sent {
        if let Reply::Bind(BindReply::Bound(binding)) = reply {
            binding.id = BindingId(0);
        }
    }
    (sent, first.unwrap_or("nobody"))
}

pub struct Row {
    pub choice: u8,
    pub name: &'static str,
    pub provider: &'static str,
    pub equal: bool,
    pub wanted_equal: bool,
    pub rights: (String, String),
}

pub fn rows() -> Vec<Row> {
    let mut rows = Vec::new();
    for (provider, other) in [("first", false), ("other", true)] {
        let sides = |choice: u8| match other {
            true => Sides::only(choice),
            false => Sides::FIRST,
        };
        let (left, right) = (binds(sides(1), (6, 3)), binds(sides(1), (8, 1)));
        let whose = |name: &str| format!("the binding that arrives first is {name}'s");
        rows.push(Row {
            choice: 1,
            name: "two Bind replies in one order; the same two in the other order",
            provider,
            equal: left.0 == right.0,
            wanted_equal: false,
            rights: (whose(left.1), whose(right.1)),
        });
        for twin in twins() {
            let left = step(sides(twin.choice), twin.worlds.0);
            let right = step(sides(twin.choice), twin.worlds.1);
            rows.push(Row {
                choice: twin.choice,
                name: twin.name,
                provider,
                equal: left == right,
                wanted_equal: twin.wanted_equal,
                rights: (twin.rights.0.to_owned(), twin.rights.1.to_owned()),
            });
        }
    }
    rows
}

pub fn print() {
    println!("twin\tchoice\tworlds\tprovider\treplies\twanted\tfirst world\tsecond world");
    let word = |equal: bool| match equal {
        true => "equal",
        false => "differ",
    };
    for row in rows() {
        let (equal, wanted) = (word(row.equal), word(row.wanted_equal));
        let (left, right) = &row.rights;
        let (choice, name, provider) = (row.choice, row.name, row.provider);
        println!("twin\t{choice}\t{name}\t{provider}\t{equal}\t{wanted}\t{left}\t{right}");
    }
}
