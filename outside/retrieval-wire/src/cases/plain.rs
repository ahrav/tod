use super::{
    ALL, ANA, BEN, Case, MAIL, NOTES, ORION, Outcome, bound, config, found, keys, make, need,
    provider, same, shown,
};
use crate::consumer::{BindEnd, FindEnd, ReadEnd, Why};
use crate::flaw::Flaw;
use crate::step::{Evidence, Verdict};
use crate::wire::{
    Coverage, Freshness, Key, OWN, Provenance, Request, Revision, SourceReport, Version,
};
use crate::world::World;

const WHOLE: SourceReport = SourceReport {
    coverage: Coverage::Whole,
    freshness: Some(Freshness::Current),
};

fn bind_gives_a_scoped_binding(flaw: Flaw) -> Outcome {
    let (_, consumer) = bound(flaw, provider())?;
    let binding = consumer.binding().ok_or("no binding is held")?;
    same!(binding.version, Version(1));
    same!(binding.scope.principal, ANA);
    same!(binding.scope.sources, ALL.into());
    Ok(())
}

fn find_ranks_source_qualified_keys(flaw: Flaw) -> Outcome {
    let (mut world, mut consumer) = bound(flaw, provider())?;
    let found = found(consumer.find(&mut world, "orion", &ALL, 9, 5))?;
    same!(keys(&found.hits), ORION.to_vec());
    same!(found.sources, ALL.map(|source| (source, WHOLE)).into());
    same!(found.gaps, Vec::new());
    same!(found.cut, false);
    Ok(())
}

fn no_match_is_complete_and_empty(flaw: Flaw) -> Outcome {
    let (mut world, mut consumer) = bound(flaw, provider())?;
    let found = found(consumer.find(&mut world, "zebra", &ALL, 9, 5))?;
    same!(found.hits, Vec::new());
    same!(found.sources, ALL.map(|source| (source, WHOLE)).into());
    same!(found.gaps, Vec::new());
    let verdict = consumer.gather(&mut world, &need("zebra", &ALL, 1));
    same!(verdict, Verdict::Go(Evidence::default()));
    same!(consumer.record, Vec::new());
    Ok(())
}

fn read_gives_content_revision_and_provenance(flaw: Flaw) -> Outcome {
    let (mut world, mut consumer) = bound(flaw, provider())?;
    found(consumer.find(&mut world, "orion", &ALL, 9, 5))?;
    let content = ReadEnd::Content {
        content: "the launch plan for orion".to_owned(),
        revision: Revision(1),
        provenance: Provenance {
            origin: "notes",
            written: 1,
        },
    };
    same!(consumer.read(&mut world, NOTES, Key("n1"), 5), content);
    Ok(())
}

fn find_keeps_the_limit(flaw: Flaw) -> Outcome {
    let (mut world, mut consumer) = bound(flaw, provider())?;
    let found = found(consumer.find(&mut world, "orion", &ALL, 2, 5))?;
    same!(keys(&found.hits), ORION[..2].to_vec());
    same!(found.cut, true);
    Ok(())
}

fn a_key_is_read_under_its_source(flaw: Flaw) -> Outcome {
    let (mut world, mut consumer) = bound(flaw, provider())?;
    found(consumer.find(&mut world, "orion", &ALL, 9, 5))?;
    let text = |end: ReadEnd| match end {
        ReadEnd::Content { content, .. } => content,
        other => format!("{other:?}"),
    };
    let mail = text(consumer.read(&mut world, MAIL, Key("n1"), 5));
    same!(mail, "orion copy in the mail");
    let notes = text(consumer.read(&mut world, NOTES, Key("n1"), 5));
    same!(notes, "the launch plan for orion");
    Ok(())
}

fn the_step_reads_every_hit(flaw: Flaw) -> Outcome {
    let (mut world, mut consumer) = bound(flaw, provider())?;
    let verdict = consumer.gather(&mut world, &need("orion", &ALL, 1));
    same!(shown(&verdict), ORION.to_vec());
    let Verdict::Go(evidence) = verdict else {
        return Err("the step stops".to_owned());
    };
    same!((evidence.count, evidence.more), (6, false));
    same!(world.provider.finds(), 1);
    same!(world.provider.reads(), 6);
    Ok(())
}

fn a_read_needs_a_revision_from_a_find(flaw: Flaw) -> Outcome {
    let (mut world, mut consumer) = bound(flaw, provider())?;
    same!(
        consumer.read(&mut world, NOTES, Key("n1"), 5),
        ReadEnd::Unseen
    );
    same!(world.provider.reads(), 0);
    found(consumer.find(&mut world, "orion", &ALL, 9, 5))?;
    same!(consumer.expected(NOTES, Key("n2")), Some(Revision(2)));
    let Some(Request::Read(read)) = ({
        consumer.read(&mut world, NOTES, Key("n2"), 5);
        world.provider.log.last().cloned()
    }) else {
        return Err("no read went out".to_owned());
    };
    same!(
        (read.source, read.key, read.expected),
        (NOTES, Key("n2"), Revision(2))
    );
    Ok(())
}

fn a_find_needs_a_binding(flaw: Flaw) -> Outcome {
    let mut world = World::new(provider());
    let mut consumer = make(config(&[]), flaw);
    same!(
        consumer.find(&mut world, "orion", &ALL, 9, 5),
        FindEnd::Unbound
    );
    same!(world.provider.log.len(), 0);
    Ok(())
}

fn a_hidden_own_record_stays_out(flaw: Flaw) -> Outcome {
    let run = |hidden: &[Key], mut provider: crate::provider::Provider| {
        if hidden.is_empty() {
            provider.remove(OWN, Key("o2"));
        }
        let mut world = World::new(provider);
        let mut consumer = make(config(hidden), flaw);
        let end = consumer.bind(&mut world, ANA, &ALL, None);
        (end, consumer.gather(&mut world, &need("orion", &ALL, 1)))
    };
    let (end, with) = run(&[Key("o2")], provider());
    same!(end, BindEnd::Bound);
    same!(shown(&with), ORION[..5].to_vec());
    same!(with, run(&[], provider()).1);
    Ok(())
}

fn another_principal_starts_with_nothing_kept(flaw: Flaw) -> Outcome {
    let (mut world, mut consumer) = bound(flaw, provider())?;
    found(consumer.find(&mut world, "orion", &ALL, 9, 5))?;
    let first = consumer.read(&mut world, MAIL, Key("m1"), 5);
    same!(matches!(first, ReadEnd::Content { .. }), true);
    same!(consumer.bind(&mut world, BEN, &ALL, None), BindEnd::Bound);
    same!(consumer.expected(MAIL, Key("m1")), None);
    same!(
        consumer.read(&mut world, MAIL, Key("m1"), 5),
        ReadEnd::Unseen
    );
    let verdict = consumer.gather(&mut world, &need("orion", &[NOTES], 1));
    let mail = |(source, _): &(crate::wire::Source, &str)| *source == MAIL;
    same!(shown(&verdict).iter().any(mail), false);
    Ok(())
}

fn an_own_record_that_was_not_offered_is_rejected(flaw: Flaw) -> Outcome {
    let mut world = World::new(provider());
    world.provider.controls.offers_all = true;
    let mut consumer = make(config(&[Key("o2")]), flaw);
    same!(consumer.bind(&mut world, ANA, &ALL, None), BindEnd::Bound);
    let end = consumer.find(&mut world, "orion", &ALL, 9, 5);
    same!(end, FindEnd::Rejected(Why::Unoffered));
    Ok(())
}

pub fn cases() -> Vec<Case> {
    let case = |name, lays, run| Case { name, lays, run };
    vec![
        case(
            "bind_gives_a_scoped_binding",
            "",
            bind_gives_a_scoped_binding,
        ),
        case(
            "find_ranks_source_qualified_keys",
            "",
            find_ranks_source_qualified_keys,
        ),
        case(
            "no_match_is_complete_and_empty",
            "",
            no_match_is_complete_and_empty,
        ),
        case(
            "read_gives_content_revision_and_provenance",
            "",
            read_gives_content_revision_and_provenance,
        ),
        case("find_keeps_the_limit", "", find_keeps_the_limit),
        case(
            "a_key_is_read_under_its_source",
            "",
            a_key_is_read_under_its_source,
        ),
        case("the_step_reads_every_hit", "", the_step_reads_every_hit),
        case(
            "a_read_needs_a_revision_from_a_find",
            "",
            a_read_needs_a_revision_from_a_find,
        ),
        case("a_find_needs_a_binding", "", a_find_needs_a_binding),
        case(
            "a_hidden_own_record_stays_out",
            "own: a record the principal may not see",
            a_hidden_own_record_stays_out,
        ),
        case(
            "another_principal_starts_with_nothing_kept",
            "own: a second principal",
            another_principal_starts_with_nothing_kept,
        ),
        case(
            "an_own_record_that_was_not_offered_is_rejected",
            "own: a record the principal may not see, returned though it was not offered",
            an_own_record_that_was_not_offered_is_rejected,
        ),
    ]
}
