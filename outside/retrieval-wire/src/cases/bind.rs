use super::{ALL, ANA, BEN, Case, NOTES, Outcome, config, make, provider, same};
use crate::consumer::{BindEnd, FindEnd, Why};
use crate::flaw::Flaw;
use crate::provider::Outage;
use crate::wire::{Refusal, Version};
use crate::world::World;

fn an_unsupported_version_is_refused(flaw: Flaw) -> Outcome {
    let mut provider = provider();
    provider.versions = [Version(2)].into();
    let mut world = World::new(provider);
    let mut consumer = make(config(&[]), flaw);
    let end = consumer.bind(&mut world, ANA, &ALL, None);
    same!(end, BindEnd::Refused(Refusal::Version));
    same!(consumer.binding(), None);
    same!(
        consumer.find(&mut world, "orion", &ALL, 9, 5),
        FindEnd::Unbound
    );
    same!(world.provider.finds(), 0);
    Ok(())
}

fn a_binding_under_another_version_is_rejected(flaw: Flaw) -> Outcome {
    let mut provider = provider();
    provider.versions = [Version(2)].into();
    provider.controls.lower_version = Some(Version(2));
    let mut world = World::new(provider);
    let mut consumer = make(config(&[]), flaw);
    let end = consumer.bind(&mut world, ANA, &ALL, None);
    same!(end, BindEnd::Rejected(Why::Version));
    same!(consumer.binding(), None);
    same!(
        consumer.find(&mut world, "orion", &ALL, 9, 5),
        FindEnd::Unbound
    );
    same!(world.provider.finds(), 0);
    Ok(())
}

fn a_reply_to_an_earlier_bind_is_passed_over(flaw: Flaw) -> Outcome {
    let mut world = World::new(provider());
    world.provider.grants.insert(BEN, ALL.into());
    let mut consumer = make(config(&[]), flaw);
    world.provider.controls.delay = 6;
    same!(consumer.bind(&mut world, ANA, &ALL, None), BindEnd::NoReply);
    same!(world.now, 5);
    world.provider.controls.delay = 3;
    same!(consumer.bind(&mut world, BEN, &ALL, None), BindEnd::Bound);
    let principal = consumer.binding().map(|binding| binding.scope.principal);
    same!(principal, Some(BEN));
    same!(world.now, 9);
    Ok(())
}

fn a_bind_with_no_reply_ends_at_its_wait(flaw: Flaw) -> Outcome {
    let mut world = World::new(provider());
    world.provider.controls.outage = Outage::Silent;
    let mut consumer = make(config(&[]), flaw);
    same!(consumer.bind(&mut world, ANA, &ALL, None), BindEnd::NoReply);
    same!(world.now, 5);
    same!(consumer.binding(), None);
    Ok(())
}

fn a_refusal_states_its_cause(flaw: Flaw) -> Outcome {
    let refusal = |lay: fn(&mut World), principal| {
        let mut world = World::new(provider());
        lay(&mut world);
        let mut consumer = make(config(&[]), flaw);
        let end = consumer.bind(&mut world, principal, &ALL, None);
        (end, consumer.binding().is_some())
    };
    let untrusted = refusal(|world| world.provider.workspaces.clear(), ANA);
    same!(untrusted, (BindEnd::Refused(Refusal::Workspace), false));
    let unknown = refusal(|_| {}, "eve");
    same!(unknown, (BindEnd::Refused(Refusal::Principal), false));
    let ungranted = refusal(
        |world| drop(world.provider.grants.insert(ANA, [].into())),
        ANA,
    );
    same!(ungranted, (BindEnd::Refused(Refusal::Scope), false));
    let mut world = World::new(provider());
    world.provider.needs_session = true;
    let mut consumer = make(config(&[]), flaw);
    let end = consumer.bind(&mut world, ANA, &ALL, None);
    same!(end, BindEnd::Refused(Refusal::Session));
    let end = consumer.bind(&mut world, ANA, &ALL, Some("s1"));
    same!(end, BindEnd::Bound);
    Ok(())
}

fn a_binding_wider_than_asked_is_passed_over(flaw: Flaw) -> Outcome {
    let mut world = World::new(provider());
    world.provider.controls.widens = true;
    let mut consumer = make(config(&[]), flaw);
    let end = consumer.bind(&mut world, ANA, &[NOTES], None);
    same!(end, BindEnd::NoReply);
    same!(consumer.binding(), None);
    same!(world.now, 5);
    Ok(())
}

pub fn cases() -> Vec<Case> {
    let case = |name, lays, run| Case { name, lays, run };
    vec![
        case(
            "a_refusal_states_its_cause",
            "a refusal at Bind for another cause",
            a_refusal_states_its_cause,
        ),
        case(
            "a_binding_wider_than_asked_is_passed_over",
            "a binding wider than asked",
            a_binding_wider_than_asked_is_passed_over,
        ),
        case(
            "an_unsupported_version_is_refused",
            "an incompatible version at Bind, refused",
            an_unsupported_version_is_refused,
        ),
        case(
            "a_binding_under_another_version_is_rejected",
            "an incompatible version at Bind, bound under another",
            a_binding_under_another_version_is_rejected,
        ),
        case(
            "a_reply_to_an_earlier_bind_is_passed_over",
            "a reply behind its deadline, at Bind",
            a_reply_to_an_earlier_bind_is_passed_over,
        ),
        case(
            "a_bind_with_no_reply_ends_at_its_wait",
            "an outage of the provider, no reply",
            a_bind_with_no_reply_ends_at_its_wait,
        ),
    ]
}
