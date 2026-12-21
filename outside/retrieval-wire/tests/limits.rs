use retrieval_wire::cases::{ALL, ANA, NOTES, bound, config, make, need, provider};
use retrieval_wire::consumer::{BindEnd, FindEnd, ReadEnd};
use retrieval_wire::flaw::Flaw;
use retrieval_wire::provider::{Edit, Outage};
use retrieval_wire::step::Verdict;
use retrieval_wire::wire::{Key, Revision};
use retrieval_wire::world::World;

const N1: Key = Key("n1");

#[test]
fn a_read_from_an_old_view_reads_as_content() {
    let (mut world, mut consumer) = bound(Flaw::None, provider()).unwrap();
    consumer.find(&mut world, "orion", &ALL, 9, 5);
    world.provider.freeze(NOTES);
    let newer = world.provider.put(NOTES, N1, "orion plan, second draft");
    world.provider.controls.stale_reads = true;
    let ReadEnd::Content {
        content, revision, ..
    } = consumer.read(&mut world, NOTES, N1, 5)
    else {
        panic!("the read gives no content");
    };
    assert_eq!(content, "the launch plan for orion");
    assert_eq!((revision, newer), (Revision(1), Revision(9)));
}

#[test]
fn a_hidden_key_that_reads_as_denied_stops_the_step() {
    let gather = |denied: bool| {
        let (mut world, mut consumer) = bound(Flaw::None, provider()).unwrap();
        world.provider.controls.hidden_reads_denied = denied;
        world.provider.controls.after_find = vec![Edit::Hide(ANA, NOTES, N1)];
        consumer.gather(&mut world, &need("orion", &[NOTES], 1))
    };
    assert!(matches!(gather(false), Verdict::Go(_)));
    assert!(matches!(gather(true), Verdict::Stop(_)));
}

#[test]
fn a_late_reply_to_an_earlier_bind_of_the_same_principal_is_taken() {
    let mut world = World::new(provider());
    let mut consumer = make(config(&[]), Flaw::None);
    world.provider.controls.delay = 6;
    assert_eq!(consumer.bind(&mut world, ANA, &ALL, None), BindEnd::NoReply);
    world.provider.controls.delay = 3;
    assert_eq!(consumer.bind(&mut world, ANA, &ALL, None), BindEnd::Bound);
    assert_eq!(world.now, 7);
    assert_eq!(world.provider.bindings(), 2);
    let held = consumer.binding().map(|binding| binding.id.0);
    assert_eq!(held, Some(1));
}

#[test]
fn no_reply_reads_the_same_for_an_outage_and_a_late_reply() {
    let find = |lay: fn(&mut World)| {
        let (mut world, mut consumer) = bound(Flaw::None, provider()).unwrap();
        lay(&mut world);
        let end = consumer.find(&mut world, "orion", &ALL, 9, 5);
        (end, world.now, consumer.record)
    };
    let outage = find(|world| world.provider.controls.outage = Outage::Silent);
    let late = find(|world| world.provider.controls.delay = 6);
    assert_eq!(outage.0, FindEnd::NoReply);
    assert_eq!(outage, late);
}
