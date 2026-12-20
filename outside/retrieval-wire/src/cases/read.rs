use super::{
    ALL, ANA, Case, MAIL, NOTES, ORION, Outcome, bound, found, need, provider, same, shown,
};
use crate::consumer::{Lack, Lacking, ReadEnd, Why};
use crate::flaw::Flaw;
use crate::provider::{Edit, Outage, Provider, Stray};
use crate::step::Verdict;
use crate::wire::{Key, Revision, Source};

const N1: Key = Key("n1");
const M1: Key = Key("m1");
const DRAFT: &str = "orion plan, second draft";

fn text(end: ReadEnd) -> String {
    match end {
        ReadEnd::Content { content, .. } => content,
        other => format!("{other:?}"),
    }
}

fn without_n1() -> Vec<(Source, &'static str)> {
    let kept = |entry: &&(Source, &str)| **entry != (NOTES, "n1");
    ORION.iter().filter(kept).copied().collect()
}

fn a_changed_revision_is_told(flaw: Flaw) -> Outcome {
    let (mut world, mut consumer) = bound(flaw, provider())?;
    found(consumer.find(&mut world, "orion", &ALL, 9, 5))?;
    world.provider.put(NOTES, N1, DRAFT);
    same!(consumer.read(&mut world, NOTES, N1, 5), ReadEnd::Changed);
    same!(consumer.expected(NOTES, N1), None);
    same!(consumer.read(&mut world, NOTES, N1, 5), ReadEnd::Unseen);
    same!(world.provider.reads(), 1);
    Ok(())
}

fn a_step_stops_at_a_changed_revision_or_finds_again(flaw: Flaw) -> Outcome {
    let edit = Edit::Put(NOTES, N1, DRAFT);
    let (mut world, mut consumer) = bound(flaw, provider())?;
    world.provider.controls.after_find = vec![edit];
    let verdict = consumer.gather(&mut world, &need("orion", &[NOTES], 1));
    let changed = Lack {
        source: NOTES,
        key: Some(N1),
        why: Lacking::Changed,
    };
    same!(verdict, Verdict::Stop(vec![changed]));
    let (mut world, mut consumer) = bound(flaw, provider())?;
    world.provider.controls.after_find = vec![edit];
    let verdict = consumer.gather(&mut world, &need("orion", &[NOTES], 2));
    let Verdict::Go(evidence) = verdict else {
        return Err(format!("{verdict:?} where the step goes on"));
    };
    let draft = |item: &&crate::step::Item| (item.source, item.key) == (NOTES, N1);
    let draft = evidence.items.iter().find(draft);
    let draft = draft.map(|item| (item.content.as_str(), item.revision));
    same!(draft, Some((DRAFT, Revision(9))));
    same!(world.provider.finds(), 2);
    Ok(())
}

fn content_under_another_revision_is_rejected(flaw: Flaw) -> Outcome {
    let (mut world, mut consumer) = bound(flaw, provider())?;
    world.provider.controls.silent_change = true;
    found(consumer.find(&mut world, "orion", &ALL, 9, 5))?;
    world.provider.put(NOTES, N1, DRAFT);
    let end = consumer.read(&mut world, NOTES, N1, 5);
    same!(end, ReadEnd::Rejected(Why::Revision));
    Ok(())
}

fn a_missing_key_is_told(flaw: Flaw) -> Outcome {
    let (mut world, mut consumer) = bound(flaw, provider())?;
    found(consumer.find(&mut world, "orion", &ALL, 9, 5))?;
    world.provider.remove(NOTES, N1);
    same!(consumer.read(&mut world, NOTES, N1, 5), ReadEnd::Missing);
    let (mut world, mut consumer) = bound(flaw, provider())?;
    world.provider.controls.after_find = vec![Edit::Remove(NOTES, N1)];
    let verdict = consumer.gather(&mut world, &need("orion", &ALL, 1));
    same!(shown(&verdict), without_n1());
    let Verdict::Go(evidence) = verdict else {
        return Err("the step stops".to_owned());
    };
    same!(evidence.count, 5);
    Ok(())
}

fn a_key_hidden_since_the_find_leaves_no_trace(flaw: Flaw) -> Outcome {
    let gather = |provider: Provider, edit: Option<Edit>| -> Result<Verdict, String> {
        let (mut world, mut consumer) = bound(flaw, provider)?;
        world.provider.controls.after_find = edit.into_iter().collect();
        Ok(consumer.gather(&mut world, &need("orion", &ALL, 1)))
    };
    let mut never = provider();
    never.remove(NOTES, N1);
    let never = gather(never, None)?;
    same!(shown(&never), without_n1());
    let since = gather(provider(), Some(Edit::Hide(ANA, NOTES, N1)))?;
    same!(since, never);
    let mut hidden = provider();
    hidden.hide(ANA, NOTES, N1);
    same!(gather(hidden, None)?, never);
    Ok(())
}

fn a_denied_read_is_told_and_asked_once(flaw: Flaw) -> Outcome {
    let (mut world, mut consumer) = bound(flaw, provider())?;
    found(consumer.find(&mut world, "orion", &ALL, 9, 5))?;
    world.provider.controls.denied.insert(MAIL);
    same!(consumer.read(&mut world, MAIL, M1, 5), ReadEnd::Denied);
    let (mut world, mut consumer) = bound(flaw, provider())?;
    world.provider.controls.after_find = vec![Edit::Deny(MAIL)];
    let verdict = consumer.gather(&mut world, &need("orion", &[MAIL], 3));
    let denied = |key: Key| Lack {
        source: MAIL,
        key: Some(key),
        why: Lacking::Denied,
    };
    same!(verdict, Verdict::Stop([M1, N1].map(denied).to_vec()));
    same!(world.provider.finds(), 1);
    Ok(())
}

fn an_unavailable_read_is_told(flaw: Flaw) -> Outcome {
    let (mut world, mut consumer) = bound(flaw, provider())?;
    found(consumer.find(&mut world, "orion", &ALL, 9, 5))?;
    world.provider.controls.down.insert(MAIL);
    same!(consumer.read(&mut world, MAIL, M1, 5), ReadEnd::Unavailable);
    world.provider.controls.outage = Outage::Stated;
    same!(
        consumer.read(&mut world, NOTES, N1, 5),
        ReadEnd::Unavailable
    );
    world.provider.controls.outage = Outage::Silent;
    let start = world.now;
    same!(consumer.read(&mut world, NOTES, N1, 5), ReadEnd::NoReply);
    same!(world.now, start + 5);
    let (mut world, mut consumer) = bound(flaw, provider())?;
    world.provider.controls.after_find = vec![Edit::Down(MAIL)];
    let verdict = consumer.gather(&mut world, &need("orion", &[MAIL], 1));
    same!(matches!(verdict, Verdict::Stop(_)), true);
    Ok(())
}

fn a_read_reply_under_another_id_is_passed_over(flaw: Flaw) -> Outcome {
    let (mut world, mut consumer) = bound(flaw, provider())?;
    found(consumer.find(&mut world, "orion", &ALL, 9, 5))?;
    world.provider.controls.stray = Stray::Ahead;
    let read = text(consumer.read(&mut world, NOTES, N1, 5));
    same!(read, "the launch plan for orion");
    world.provider.controls.stray = Stray::Instead;
    same!(consumer.read(&mut world, NOTES, N1, 5), ReadEnd::NoReply);
    Ok(())
}

fn a_late_read_reply_is_passed_over(flaw: Flaw) -> Outcome {
    let (mut world, mut consumer) = bound(flaw, provider())?;
    found(consumer.find(&mut world, "orion", &ALL, 9, 5))?;
    world.provider.controls.delay = 6;
    same!(consumer.read(&mut world, NOTES, N1, 5), ReadEnd::NoReply);
    world.provider.controls.delay = 3;
    let read = text(consumer.read(&mut world, MAIL, M1, 5));
    same!(read, "orion launch moved to june");
    Ok(())
}

fn a_second_read_asks_the_provider(flaw: Flaw) -> Outcome {
    let (mut world, mut consumer) = bound(flaw, provider())?;
    found(consumer.find(&mut world, "orion", &ALL, 9, 5))?;
    let first = consumer.read(&mut world, NOTES, N1, 5);
    same!(matches!(first, ReadEnd::Content { .. }), true);
    world.provider.hide(ANA, NOTES, N1);
    same!(consumer.read(&mut world, NOTES, N1, 5), ReadEnd::Missing);
    same!(world.provider.reads(), 2);
    Ok(())
}

pub fn cases() -> Vec<Case> {
    let case = |name, lays, run| Case { name, lays, run };
    let changed = "a changed revision at Read";
    vec![
        case(
            "a_changed_revision_is_told",
            changed,
            a_changed_revision_is_told,
        ),
        case(
            "a_step_stops_at_a_changed_revision_or_finds_again",
            changed,
            a_step_stops_at_a_changed_revision_or_finds_again,
        ),
        case(
            "content_under_another_revision_is_rejected",
            "a changed revision at Read, served as content",
            content_under_another_revision_is_rejected,
        ),
        case(
            "a_missing_key_is_told",
            "a missing key at Read",
            a_missing_key_is_told,
        ),
        case(
            "a_key_hidden_since_the_find_leaves_no_trace",
            "a hidden key",
            a_key_hidden_since_the_find_leaves_no_trace,
        ),
        case(
            "a_denied_read_is_told_and_asked_once",
            "a denial",
            a_denied_read_is_told_and_asked_once,
        ),
        case(
            "an_unavailable_read_is_told",
            "an outage",
            an_unavailable_read_is_told,
        ),
        case(
            "a_read_reply_under_another_id_is_passed_over",
            "a reply with another request id",
            a_read_reply_under_another_id_is_passed_over,
        ),
        case(
            "a_late_read_reply_is_passed_over",
            "a reply behind its deadline",
            a_late_read_reply_is_passed_over,
        ),
        case(
            "a_second_read_asks_the_provider",
            "a hidden key",
            a_second_read_asks_the_provider,
        ),
    ]
}
