use retrieval_wire::cases::{ALL, ANA, MAIL, NOTES, bound, provider};
use retrieval_wire::consumer::ReadEnd;
use retrieval_wire::flaw::Flaw;
use retrieval_wire::wire::Key;

const N1: Key = Key("n1");

fn read_after(lay: fn(&mut retrieval_wire::world::World)) -> ReadEnd {
    let (mut world, mut consumer) = bound(Flaw::None, provider()).unwrap();
    consumer.find(&mut world, "orion", &ALL, 9, 5);
    lay(&mut world);
    consumer.read(&mut world, NOTES, N1, 5)
}

#[test]
fn a_hidden_key_with_a_newer_revision_answers_missing() {
    let end = read_after(|world| {
        world.provider.put(NOTES, N1, "orion plan, second draft");
        world.provider.hide(ANA, NOTES, N1);
    });
    assert_eq!(end, ReadEnd::Missing);
}

#[test]
fn a_denied_source_that_is_also_out_answers_denied() {
    let end = read_after(|world| {
        world.provider.controls.down.insert(NOTES);
        world.provider.controls.denied.insert(NOTES);
    });
    assert_eq!(end, ReadEnd::Denied);
}

#[test]
fn an_outage_answers_ahead_of_a_hidden_or_a_changed_key() {
    let end = read_after(|world| {
        world.provider.put(NOTES, N1, "orion plan, second draft");
        world.provider.hide(ANA, NOTES, N1);
        world.provider.controls.down.insert(NOTES);
    });
    assert_eq!(end, ReadEnd::Unavailable);
    let other = read_after(|world| {
        world
            .provider
            .controls
            .down
            .insert(MAIL)
            .then_some(())
            .unwrap()
    });
    assert!(matches!(other, ReadEnd::Content { .. }));
}
