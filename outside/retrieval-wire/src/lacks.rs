use crate::consumer::{Found, Lack, Lacking};
use crate::sides::Picks;
use crate::wire::{Cause, Coverage, Freshness, Gap, Source};

pub(crate) fn of_sources(picks: Picks, sources: &[Source], found: &Found) -> Vec<Lack> {
    let mut lacks = Vec::new();
    for source in sources {
        let mut lack = |why: Lacking| {
            lacks.push(Lack {
                source: *source,
                key: None,
                why,
            })
        };
        let has = |cause: Cause| {
            let gap = Gap {
                source: *source,
                cause,
            };
            found.gaps.contains(&gap)
        };
        let bare_denial = picks.bare_gap_is_denial && has(Cause::Unstated);
        let Some(report) = found.sources.get(source) else {
            if found.unreported.contains(source) {
                lack(Lacking::Unreported);
            }
            continue;
        };
        let listed = found.gaps.iter().any(|gap| gap.source == *source);
        let listed = listed && picks.every_gap_lacks;
        let behind = report.freshness == Some(Freshness::Behind);
        match report.coverage {
            Coverage::Whole if listed && has(Cause::Denied) => lack(Lacking::Denied),
            Coverage::Whole if listed && has(Cause::Stale) && !behind => lack(Lacking::Stale),
            Coverage::Whole if listed && !behind => lack(Lacking::Unavailable),
            Coverage::Whole => {}
            Coverage::Part => lack(Lacking::Part),
            Coverage::None if has(Cause::Denied) || bare_denial => lack(Lacking::Denied),
            Coverage::None => lack(Lacking::Unavailable),
        }
        if behind {
            lack(Lacking::Stale);
        }
    }
    lacks
}
