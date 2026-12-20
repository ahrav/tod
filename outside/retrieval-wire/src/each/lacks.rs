use crate::consumer::{Found, Lack, Lacking};
use crate::wire::{Cause, Coverage, Freshness, Gap, Source};

pub(super) fn of_sources(sources: &[Source], found: &Found) -> Vec<Lack> {
    let mut lacks = Vec::new();
    for source in sources.iter().copied() {
        let mut lack = |why| {
            lacks.push(Lack {
                source,
                key: None,
                why,
            })
        };
        let has = |cause| found.gaps.contains(&Gap { source, cause });
        let Some(report) = found.sources.get(&source) else {
            if found.unreported.contains(&source) {
                lack(Lacking::Unreported);
            }
            continue;
        };
        let listed = found.gaps.iter().any(|gap| gap.source == source);
        let behind = report.freshness == Some(Freshness::Behind);
        match report.coverage {
            Coverage::Whole if listed && has(Cause::Denied) => lack(Lacking::Denied),
            Coverage::Whole if listed && has(Cause::Stale) && !behind => lack(Lacking::Stale),
            Coverage::Whole if listed && !behind => lack(Lacking::Unavailable),
            Coverage::Whole => {}
            Coverage::Part => lack(Lacking::Part),
            Coverage::None if has(Cause::Denied) => lack(Lacking::Denied),
            Coverage::None => lack(Lacking::Unavailable),
        }
        if behind {
            lack(Lacking::Stale);
        }
    }
    lacks
}
