use std::collections::{BTreeMap, BTreeSet};

use crate::wire::{
    BindReply, BindingId, Hit, Operation, ReadOutcome, Reply, RequestId, Source, SourceReport,
    Version,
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
