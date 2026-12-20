use super::{
    ALL, ANA, Case, NOTES, Outcome, bound, config, found, make, passed_over, provider, same,
};
use crate::consumer::{BindEnd, FindEnd, ReadEnd};
use crate::flaw::Flaw;
use crate::wire::Key;

fn a_second_copy_of_a_reply_is_passed_over(flaw: Flaw) -> Outcome {
    let (mut world, mut consumer) = bound(flaw, provider())?;
    world.provider.controls.echo = true;
    found(consumer.find(&mut world, "orion", &ALL, 9, 5))?;
    let read = consumer.read(&mut world, NOTES, Key("n1"), 5);
    same!(matches!(read, ReadEnd::Content { .. }), true);
    same!(passed_over(&consumer.record), (1, 1));
    Ok(())
}

fn a_late_reply_to_a_consumer_before_is_passed_over(flaw: Flaw) -> Outcome {
    let (mut world, mut first) = bound(flaw, provider())?;
    world.provider.controls.delay = 6;
    same!(
        first.find(&mut world, "orion", &ALL, 9, 5),
        FindEnd::NoReply
    );
    world.provider.controls.delay = 0;
    let mut second = make(config(&[]), flaw);
    same!(second.bind(&mut world, ANA, &ALL, None), BindEnd::Bound);
    world.provider.controls.delay = 3;
    let found = found(second.find(&mut world, "zebra", &ALL, 9, 5))?;
    same!(found.hits, Vec::new());
    same!(passed_over(&second.record), (1, 1));
    Ok(())
}

pub fn cases() -> Vec<Case> {
    let case = |name, lays, run| Case { name, lays, run };
    vec![
        case(
            "a_second_copy_of_a_reply_is_passed_over",
            "a reply sent twice",
            a_second_copy_of_a_reply_is_passed_over,
        ),
        case(
            "a_late_reply_to_a_consumer_before_is_passed_over",
            "a reply behind its deadline, to a consumer that has started again",
            a_late_reply_to_a_consumer_before_is_passed_over,
        ),
    ]
}
