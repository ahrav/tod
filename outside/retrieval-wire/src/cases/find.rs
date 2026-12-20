use super::{
    ALL, ANA, Case, MAIL, NOTES, ORION, Outcome, bound, config, found, keys, make, need,
    passed_over, provider, same,
};
use crate::consumer::{BindEnd, Entry, FindEnd, Lack, Lacking, Why};
use crate::flaw::Flaw;
use crate::provider::{Outage, Stray};
use crate::step::{Evidence, Verdict};
use crate::wire::{Cause, Coverage, Freshness, Gap, Key, OWN, Source, SourceReport};

const NO_COVER: SourceReport = SourceReport {
    coverage: Coverage::None,
    freshness: None,
};

fn lack(source: Source, why: Lacking) -> Lack {
    Lack {
        source,
        key: None,
        why,
    }
}

fn gap(source: Source, cause: Cause) -> Gap {
    Gap { source, cause }
}

fn a_part_is_told_from_the_whole(flaw: Flaw) -> Outcome {
    let (mut world, mut consumer) = bound(flaw, provider())?;
    let unreached = [(NOTES, [Key("n1")].into())].into();
    world.provider.controls.unreached = unreached;
    let found = found(consumer.find(&mut world, "plan", &ALL, 9, 5))?;
    same!(found.hits, Vec::new());
    let part = SourceReport {
        coverage: Coverage::Part,
        freshness: Some(Freshness::Current),
    };
    same!(found.sources[&NOTES], part);
    same!(found.gaps, vec![gap(NOTES, Cause::Unavailable)]);
    let verdict = consumer.gather(&mut world, &need("plan", &[NOTES], 1));
    same!(verdict, Verdict::Stop(vec![lack(NOTES, Lacking::Part)]));
    same!(
        consumer.record,
        vec![Entry::Gap(lack(NOTES, Lacking::Part))]
    );
    Ok(())
}

fn stale_is_told_from_current(flaw: Flaw) -> Outcome {
    let (mut world, mut consumer) = bound(flaw, provider())?;
    world.provider.freeze(NOTES);
    world.provider.put(NOTES, Key("n4"), "plan b");
    let found = found(consumer.find(&mut world, "plan", &ALL, 9, 5))?;
    same!(keys(&found.hits), vec![(NOTES, "n1")]);
    let behind = SourceReport {
        coverage: Coverage::Whole,
        freshness: Some(Freshness::Behind),
    };
    same!(found.sources[&NOTES], behind);
    same!(found.gaps, Vec::new());
    let verdict = consumer.gather(&mut world, &need("plan", &[NOTES], 1));
    same!(verdict, Verdict::Stop(vec![lack(NOTES, Lacking::Stale)]));
    Ok(())
}

fn a_denial_is_told_and_asked_once(flaw: Flaw) -> Outcome {
    let (mut world, mut consumer) = bound(flaw, provider())?;
    world.provider.controls.denied.insert(MAIL);
    let found = found(consumer.find(&mut world, "zebra", &ALL, 9, 5))?;
    same!(found.hits, Vec::new());
    same!(found.sources[&MAIL], NO_COVER);
    same!(found.gaps, vec![gap(MAIL, Cause::Denied)]);
    let verdict = consumer.gather(&mut world, &need("zebra", &[MAIL], 3));
    same!(verdict, Verdict::Stop(vec![lack(MAIL, Lacking::Denied)]));
    same!(world.provider.finds(), 2);
    Ok(())
}

fn an_outage_of_a_source_is_told_and_asked_again(flaw: Flaw) -> Outcome {
    let (mut world, mut consumer) = bound(flaw, provider())?;
    world.provider.controls.down.insert(MAIL);
    let found = found(consumer.find(&mut world, "zebra", &ALL, 9, 5))?;
    same!(found.hits, Vec::new());
    same!(found.sources[&MAIL], NO_COVER);
    same!(found.gaps, vec![gap(MAIL, Cause::Unavailable)]);
    let verdict = consumer.gather(&mut world, &need("zebra", &[MAIL], 2));
    same!(
        verdict,
        Verdict::Stop(vec![lack(MAIL, Lacking::Unavailable)])
    );
    same!(world.provider.finds(), 3);
    Ok(())
}

fn a_silent_outage_ends_at_the_deadline(flaw: Flaw) -> Outcome {
    let (mut world, mut consumer) = bound(flaw, provider())?;
    world.provider.controls.outage = Outage::Silent;
    let start = world.now;
    same!(
        consumer.find(&mut world, "zebra", &ALL, 9, 5),
        FindEnd::NoReply
    );
    same!(world.now, start + 5);
    let verdict = consumer.gather(&mut world, &need("zebra", &[NOTES], 1));
    let lacks = ALL.map(|source| lack(source, Lacking::NoReply)).to_vec();
    same!(verdict, Verdict::Stop(lacks));
    Ok(())
}

fn a_stated_outage_is_told(flaw: Flaw) -> Outcome {
    let (mut world, mut consumer) = bound(flaw, provider())?;
    world.provider.controls.outage = Outage::Stated;
    let found = found(consumer.find(&mut world, "zebra", &ALL, 9, 5))?;
    same!(found.sources, ALL.map(|source| (source, NO_COVER)).into());
    let gaps = [MAIL, NOTES, OWN].map(|source| gap(source, Cause::Unavailable));
    same!(found.gaps, gaps.to_vec());
    Ok(())
}

fn a_reply_under_another_id_is_passed_over(flaw: Flaw) -> Outcome {
    let (mut world, mut consumer) = bound(flaw, provider())?;
    world.provider.controls.stray = Stray::Instead;
    same!(
        consumer.find(&mut world, "orion", &ALL, 9, 5),
        FindEnd::NoReply
    );
    same!(passed_over(&consumer.record), (1, 1));
    world.provider.controls.stray = Stray::Ahead;
    let found = found(consumer.find(&mut world, "orion", &ALL, 9, 5))?;
    same!(keys(&found.hits), ORION.to_vec());
    Ok(())
}

fn a_late_reply_is_passed_over(flaw: Flaw) -> Outcome {
    let (mut world, mut consumer) = bound(flaw, provider())?;
    world.provider.controls.delay = 6;
    let start = world.now;
    same!(
        consumer.find(&mut world, "orion", &ALL, 9, 5),
        FindEnd::NoReply
    );
    same!(world.now, start + 5);
    world.provider.controls.delay = 3;
    world.provider.put(NOTES, Key("n5"), "orion orion orion");
    let found = found(consumer.find(&mut world, "orion", &ALL, 9, 5))?;
    same!(keys(&found.hits)[0], (NOTES, "n5"));
    same!(passed_over(&consumer.record), (1, 1));
    Ok(())
}

fn a_reply_behind_a_cancel_is_passed_over(flaw: Flaw) -> Outcome {
    let (mut world, mut consumer) = bound(flaw, provider())?;
    world.provider.controls.delay = 3;
    world.cancel_at = Some(world.now + 2);
    let verdict = consumer.gather(&mut world, &need("orion", &ALL, 2));
    same!(verdict, Verdict::Cancelled);
    same!((world.provider.finds(), world.provider.reads()), (1, 0));
    world.provider.controls.delay = 2;
    let verdict = consumer.gather(&mut world, &need("zebra", &ALL, 1));
    same!(verdict, Verdict::Go(Evidence::default()));
    Ok(())
}

fn more_hits_than_the_limit_are_rejected(flaw: Flaw) -> Outcome {
    let (mut world, mut consumer) = bound(flaw, provider())?;
    world.provider.controls.overfull = true;
    let end = consumer.find(&mut world, "orion", &ALL, 2, 5);
    same!(end, FindEnd::Rejected(Why::OverLimit));
    Ok(())
}

fn hits_of_an_unasked_source_are_rejected(flaw: Flaw) -> Outcome {
    let (mut world, mut consumer) = bound(flaw, provider())?;
    world.provider.controls.spill = true;
    let end = consumer.find(&mut world, "orion", &[NOTES], 9, 5);
    same!(end, FindEnd::Rejected(Why::UnaskedSource));
    Ok(())
}

fn a_source_with_no_report_is_a_gap(flaw: Flaw) -> Outcome {
    let (mut world, mut consumer) = bound(flaw, provider())?;
    world.provider.controls.forgets.insert(MAIL);
    let found = found(consumer.find(&mut world, "zebra", &ALL, 9, 5))?;
    same!(found.unreported, [MAIL].into());
    let verdict = consumer.gather(&mut world, &need("zebra", &[MAIL], 1));
    same!(
        verdict,
        Verdict::Stop(vec![lack(MAIL, Lacking::Unreported)])
    );
    Ok(())
}

fn a_gap_of_an_unneeded_source_is_recorded(flaw: Flaw) -> Outcome {
    let (mut world, mut consumer) = bound(flaw, provider())?;
    world.provider.controls.denied.insert(MAIL);
    let verdict = consumer.gather(&mut world, &need("orion", &[NOTES], 1));
    let Verdict::Go(evidence) = verdict else {
        return Err(format!("{verdict:?} where the step goes on"));
    };
    same!(evidence.count, 4);
    same!(
        consumer.record,
        vec![Entry::Gap(lack(MAIL, Lacking::Denied))]
    );
    Ok(())
}

fn a_reply_at_the_deadline_is_in_time(flaw: Flaw) -> Outcome {
    let (mut world, mut consumer) = bound(flaw, provider())?;
    world.provider.controls.delay = 4;
    let start = world.now;
    let found = found(consumer.find(&mut world, "orion", &ALL, 9, 5))?;
    same!(keys(&found.hits), ORION.to_vec());
    same!(world.now, start + 5);
    Ok(())
}

fn a_source_outside_the_grant_answers_as_denied(flaw: Flaw) -> Outcome {
    let mut world = crate::world::World::new(provider());
    world.provider.grants.insert(ANA, [NOTES, OWN].into());
    let mut consumer = make(config(&[]), flaw);
    same!(consumer.bind(&mut world, ANA, &ALL, None), BindEnd::Bound);
    let granted = consumer
        .binding()
        .map(|binding| binding.scope.sources.clone());
    same!(granted, Some([NOTES, OWN].into()));
    let found = found(consumer.find(&mut world, "orion", &ALL, 9, 5))?;
    same!(found.gaps, vec![gap(MAIL, Cause::Denied)]);
    same!(found.sources[&MAIL], NO_COVER);
    Ok(())
}

pub fn cases() -> Vec<Case> {
    let case = |name, lays, run| Case { name, lays, run };
    let other_id = "a reply with another request id";
    vec![
        case(
            "a_reply_at_the_deadline_is_in_time",
            "a reply at its deadline",
            a_reply_at_the_deadline_is_in_time,
        ),
        case(
            "a_source_outside_the_grant_answers_as_denied",
            "a denial, by a grant narrower than asked",
            a_source_outside_the_grant_answers_as_denied,
        ),
        case(
            "a_part_is_told_from_the_whole",
            "partial coverage of one source",
            a_part_is_told_from_the_whole,
        ),
        case(
            "stale_is_told_from_current",
            "stale data",
            stale_is_told_from_current,
        ),
        case(
            "a_denial_is_told_and_asked_once",
            "a denial",
            a_denial_is_told_and_asked_once,
        ),
        case(
            "an_outage_of_a_source_is_told_and_asked_again",
            "an outage of one source",
            an_outage_of_a_source_is_told_and_asked_again,
        ),
        case(
            "a_silent_outage_ends_at_the_deadline",
            "an outage of the provider, no reply",
            a_silent_outage_ends_at_the_deadline,
        ),
        case(
            "a_stated_outage_is_told",
            "an outage of the provider, stated",
            a_stated_outage_is_told,
        ),
        case(
            "a_reply_under_another_id_is_passed_over",
            other_id,
            a_reply_under_another_id_is_passed_over,
        ),
        case(
            "a_late_reply_is_passed_over",
            "a reply behind its deadline",
            a_late_reply_is_passed_over,
        ),
        case(
            "a_reply_behind_a_cancel_is_passed_over",
            "a reply behind a cancel",
            a_reply_behind_a_cancel_is_passed_over,
        ),
        case(
            "more_hits_than_the_limit_are_rejected",
            "a reply over the limit",
            more_hits_than_the_limit_are_rejected,
        ),
        case(
            "hits_of_an_unasked_source_are_rejected",
            "a reply with a source that was not asked",
            hits_of_an_unasked_source_are_rejected,
        ),
        case(
            "a_source_with_no_report_is_a_gap",
            "a reply that reports one source less",
            a_source_with_no_report_is_a_gap,
        ),
        case(
            "a_gap_of_an_unneeded_source_is_recorded",
            "a denial",
            a_gap_of_an_unneeded_source_is_recorded,
        ),
    ]
}
