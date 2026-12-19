use crate::consumer::{Found, Lack, Lacking};
use crate::sides::Picks;
use crate::step::Item;
use crate::wire::{Coverage, Freshness, Hit, Key, Revision, Source, SourceReport};

fn sound(picks: Picks, second: &Found, source: Source) -> bool {
    let whole_and_current = |report: &SourceReport| {
        report.coverage == Coverage::Whole && report.freshness == Some(Freshness::Current)
    };
    match second.sources.get(&source) {
        Some(report) => whole_and_current(report),
        None => picks.unreported_is_whole,
    }
}

fn listed(second: &Found, source: Source, key: Key) -> Option<Revision> {
    let same = |hit: &&Hit| hit.source == source && hit.key == key;
    second.hits.iter().find(same).map(|hit| hit.revision)
}

pub(crate) fn confirm(
    picks: Picks,
    second: &Found,
    items: &mut Vec<Item>,
    lacks: &mut Vec<Lack>,
) -> Vec<(Source, Key)> {
    let gone = |lack: &Lack| {
        let unlisted = |key: Key| listed(second, lack.source, key).is_none();
        let denied = picks.finds_after_denied && lack.why == Lacking::Denied;
        denied && sound(picks, second, lack.source) && lack.key.is_some_and(unlisted)
    };
    let slot = |lack: &Lack| Some((lack.source, lack.key?));
    let forgotten = lacks.iter().filter(|lack| gone(lack)).filter_map(slot);
    let forgotten: Vec<(Source, Key)> = forgotten.collect();
    lacks.retain(|lack| !gone(lack));
    if !picks.confirms_by_find {
        return forgotten;
    }
    let confirmed = |item: &Item| {
        let same = listed(second, item.source, item.key) == Some(item.revision);
        sound(picks, second, item.source) && same
    };
    for item in items.iter().filter(|item| !confirmed(item)) {
        lacks.push(Lack {
            source: item.source,
            key: Some(item.key),
            why: Lacking::Changed,
        });
    }
    let held = |hit: &Hit| {
        let item = |item: &Item| (item.source, item.key) == (hit.source, hit.key);
        let lack = |lack: &Lack| (lack.source, lack.key) == (hit.source, Some(hit.key));
        items.iter().any(item) || lacks.iter().any(lack)
    };
    let unread = second.hits.iter().filter(|hit| !held(hit)).map(|hit| Lack {
        source: hit.source,
        key: Some(hit.key),
        why: Lacking::Changed,
    });
    let unread: Vec<Lack> = unread.collect();
    lacks.extend(unread);
    items.retain(confirmed);
    forgotten
}
