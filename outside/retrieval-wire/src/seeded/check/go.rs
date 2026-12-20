use super::Step;
use crate::seeded::Rule;
use crate::step::{Evidence, Item};
use crate::wire::{Coverage, Freshness, Hit, ReadOutcome, SourceReport};

const WHOLE: SourceReport = SourceReport {
    coverage: Coverage::Whole,
    freshness: Some(Freshness::Current),
};

pub(super) fn go(step: &Step, evidence: &Evidence, rule: &mut dyn FnMut(bool, Rule)) {
    let need = step.need;
    rule(evidence.items.len() <= need.limit, Rule::Limit);
    rule(evidence.count == evidence.items.len(), Rule::Count);
    let reply = step.finds.last().and_then(|find| step.found(find));
    let Some(reply) = reply.filter(|reply| !step.unusable(reply)) else {
        rule(need.needed.is_empty(), Rule::Found);
        rule(evidence.items.is_empty(), Rule::Hits);
        rule(step.gap, Rule::Record);
        return;
    };
    let whole = |source| reply.sources.get(source) == Some(&WHOLE);
    rule(need.needed.iter().all(whole), Rule::Whole);
    rule(need.sources.iter().all(whole) || step.gap, Rule::Record);
    let content = |item: &Item| {
        let hit = Hit {
            source: item.source,
            key: item.key,
            revision: item.revision,
        };
        let read = match step.outcome((item.source, item.key)) {
            Some(ReadOutcome::Content {
                content, revision, ..
            }) => *content == item.content && *revision == item.revision,
            _ => false,
        };
        reply.hits.contains(&hit) && read
    };
    rule(evidence.items.iter().all(content), Rule::Content);
    let read = |hit: &&Hit| {
        let item = |item: &Item| (item.source, item.key) == (hit.source, hit.key);
        let missing = step.outcome((hit.source, hit.key)) == Some(&ReadOutcome::Missing);
        evidence.items.iter().any(item) || missing
    };
    let needed = |hit: &&Hit| need.needed.contains(&hit.source);
    rule(
        reply.hits.iter().filter(needed).all(|hit| read(&hit)),
        Rule::Reads,
    );
}
