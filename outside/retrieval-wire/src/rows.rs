use std::collections::{BTreeMap, BTreeSet};

use crate::wire::{
    BindReply, BindingId, Coverage, Freshness, Hit, Operation, ReadOutcome, Reply, RequestId,
    Source, SourceReport, Version,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Rows {
    Bound {
        id: BindingId,
        version: Version,
        sources: BTreeSet<Source>,
        operations: BTreeSet<Operation>,
    },
    Refused,
    Found {
        id: RequestId,
        hits: Vec<Hit>,
        sources: BTreeMap<Source, SourceReport>,
        gaps: BTreeSet<Source>,
    },
    Read {
        id: RequestId,
        outcome: ReadOutcome,
    },
}

pub fn rows(reply: &Reply) -> Rows {
    match reply {
        Reply::Bind(BindReply::Bound(binding)) => Rows::Bound {
            id: binding.id,
            version: binding.version,
            sources: binding.scope.sources.clone(),
            operations: binding.scope.operations.clone(),
        },
        Reply::Bind(BindReply::Refused(_)) => Rows::Refused,
        Reply::Find(found) => Rows::Found {
            id: found.id,
            hits: found.hits.clone(),
            sources: found.sources.clone(),
            gaps: found.gaps.iter().map(|gap| gap.source).collect(),
        },
        Reply::Read(read) => Rows::Read {
            id: read.id,
            outcome: read.outcome.clone(),
        },
    }
}

/// `two_valued` reads coverage `None` as `Part` and an absent freshness as `Current`.
pub fn two_valued(reply: &Reply) -> Rows {
    let mut narrow = rows(reply);
    if let Rows::Found { sources, .. } = &mut narrow {
        for report in sources.values_mut() {
            if report.coverage == Coverage::None {
                report.coverage = Coverage::Part;
            }
            report.freshness = report.freshness.or(Some(Freshness::Current));
        }
    }
    narrow
}
