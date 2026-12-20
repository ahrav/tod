use super::asks::{scope_from, scope_into};
use super::{In, Out};
use crate::wire::{
    BindReply, Binding, BindingId, Cause, Coverage, FindReply, Freshness, Gap, Hit, Key,
    Provenance, ReadOutcome, ReadReply, Refusal, Reply, RequestId, Revision, Source, SourceReport,
    Version,
};

const REFUSALS: [Refusal; 5] = [
    Refusal::Version,
    Refusal::Workspace,
    Refusal::Principal,
    Refusal::Scope,
    Refusal::Session,
];

const CAUSES: [Cause; 5] = [
    Cause::Denied,
    Cause::Unavailable,
    Cause::Stale,
    Cause::Unstated,
    Cause::Ended,
];

const COVERAGES: [Coverage; 3] = [Coverage::Whole, Coverage::Part, Coverage::None];

fn code<T: PartialEq>(all: &[T], value: &T) -> u8 {
    all.iter().position(|one| one == value).unwrap_or(all.len()) as u8
}

fn of<T: Copy>(all: &[T], code: u8) -> Option<T> {
    all.get(usize::from(code)).copied()
}

fn freshness_code(freshness: Option<Freshness>) -> u8 {
    match freshness {
        None => 0,
        Some(Freshness::Current) => 1,
        Some(Freshness::Behind) => 2,
    }
}

fn freshness_of(code: u8) -> Option<Option<Freshness>> {
    match code {
        0 => Some(None),
        1 => Some(Some(Freshness::Current)),
        2 => Some(Some(Freshness::Behind)),
        _ => None,
    }
}

fn find_into(out: &mut Out, reply: &FindReply) {
    out.wide(reply.id.0);
    out.maybe(reply.binding.map(|binding| binding.0));
    out.word(reply.hits.len() as u64);
    for hit in &reply.hits {
        out.text(hit.source.0);
        out.text(hit.key.0);
        out.word(hit.revision.0);
    }
    out.word(reply.sources.len() as u64);
    for (source, report) in &reply.sources {
        out.text(source.0);
        out.byte(code(&COVERAGES, &report.coverage));
        out.byte(freshness_code(report.freshness));
    }
    out.word(reply.gaps.len() as u64);
    for gap in &reply.gaps {
        out.text(gap.source.0);
        out.byte(code(&CAUSES, &gap.cause));
    }
    out.byte(u8::from(reply.cut));
}

fn find_from(bytes: &mut In) -> Option<FindReply> {
    let id = RequestId(bytes.wide()?);
    let binding = bytes.maybe()?.map(BindingId);
    let hit = |bytes: &mut In| {
        Some(Hit {
            source: Source(bytes.text()?),
            key: Key(bytes.text()?),
            revision: Revision(bytes.word()?),
        })
    };
    let count = bytes.count()?;
    let hits: Option<Vec<Hit>> = (0..count).map(|_| hit(bytes)).collect();
    let report = |bytes: &mut In| {
        let source = Source(bytes.text()?);
        let coverage = of(&COVERAGES, bytes.byte()?)?;
        let freshness = freshness_of(bytes.byte()?)?;
        Some((
            source,
            SourceReport {
                coverage,
                freshness,
            },
        ))
    };
    let count = bytes.count()?;
    let sources: Option<_> = (0..count).map(|_| report(bytes)).collect();
    let gap = |bytes: &mut In| {
        Some(Gap {
            source: Source(bytes.text()?),
            cause: of(&CAUSES, bytes.byte()?)?,
        })
    };
    let count = bytes.count()?;
    let gaps: Option<Vec<Gap>> = (0..count).map(|_| gap(bytes)).collect();
    Some(FindReply {
        id,
        binding,
        hits: hits?,
        sources: sources?,
        gaps: gaps?,
        cut: bytes.byte()? == 1,
    })
}

fn outcome_into(out: &mut Out, outcome: &ReadOutcome) {
    let code = match outcome {
        ReadOutcome::Content { .. } => 0,
        ReadOutcome::Changed => 1,
        ReadOutcome::Missing => 2,
        ReadOutcome::Denied => 3,
        ReadOutcome::Unavailable => 4,
        ReadOutcome::Ended => 5,
    };
    out.byte(code);
    if let ReadOutcome::Content {
        content,
        revision,
        provenance,
    } = outcome
    {
        out.text(content);
        out.word(revision.0);
        out.text(provenance.origin);
        out.word(provenance.written);
    }
}

fn outcome_from(bytes: &mut In) -> Option<ReadOutcome> {
    Some(match bytes.byte()? {
        0 => ReadOutcome::Content {
            content: bytes.text()?.to_owned(),
            revision: Revision(bytes.word()?),
            provenance: Provenance {
                origin: bytes.text()?,
                written: bytes.word()?,
            },
        },
        1 => ReadOutcome::Changed,
        2 => ReadOutcome::Missing,
        3 => ReadOutcome::Denied,
        4 => ReadOutcome::Unavailable,
        5 => ReadOutcome::Ended,
        _ => return None,
    })
}

pub fn reply_into(reply: &Reply) -> Vec<u8> {
    let mut out = Out::default();
    match reply {
        Reply::Bind(BindReply::Bound(binding)) => {
            out.byte(0);
            out.word(binding.id.0);
            out.word(u64::from(binding.version.0));
            scope_into(&mut out, &binding.scope);
            out.maybe(binding.ends);
            out.maybe_wide(binding.request.map(|id| id.0));
        }
        Reply::Bind(BindReply::Refused(refusal)) => {
            out.byte(1);
            out.byte(code(&REFUSALS, refusal));
        }
        Reply::Find(reply) => {
            out.byte(2);
            find_into(&mut out, reply);
        }
        Reply::Read(reply) => {
            out.byte(3);
            out.wide(reply.id.0);
            out.maybe(reply.binding.map(|binding| binding.0));
            outcome_into(&mut out, &reply.outcome);
            out.maybe(reply.stands.map(|revision| revision.0));
        }
    }
    out.0
}

/// `reply_from` returns a reply only when decoding it consumes the entire `body`.
pub fn reply_from(body: &[u8]) -> Option<Reply> {
    let mut bytes = In(body);
    let reply = match bytes.byte()? {
        0 => Reply::Bind(BindReply::Bound(Binding {
            id: BindingId(bytes.word()?),
            version: Version(u32::try_from(bytes.word()?).ok()?),
            scope: scope_from(&mut bytes)?,
            ends: bytes.maybe()?,
            request: bytes.maybe_wide()?.map(RequestId),
        })),
        1 => Reply::Bind(BindReply::Refused(of(&REFUSALS, bytes.byte()?)?)),
        2 => Reply::Find(find_from(&mut bytes)?),
        3 => Reply::Read(ReadReply {
            id: RequestId(bytes.wide()?),
            binding: bytes.maybe()?.map(BindingId),
            outcome: outcome_from(&mut bytes)?,
            stands: bytes.maybe()?.map(Revision),
        }),
        _ => return None,
    };
    bytes.is_empty().then_some(reply)
}
