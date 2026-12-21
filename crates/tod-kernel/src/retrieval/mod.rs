//! This module consumes the retrieval port.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use tod_core::identity::Identity;
use tod_core::ports::record_store::PageLimit;
use tod_core::ports::retrieval::{
    BindAnswer, BindRequest, Call, Cover, Dropped, FindAnswer, FindRequest, Found, Freshness, Hit,
    MemoryKey, Operation, Query, Refusal, Retrieval, Revision, SessionName, SourceName, VERSION,
};
use tod_core::records::{
    CompartmentId, CorrelationId, Cost, Key, RunId, Task, TaskId, Timestamp, TraceKind,
};
use tod_core::trace::{TraceContext, TraceLabel, TracePayload, run_entry_id};
use tod_core::verbs::{LEASE_TERM_MS, Lease};

use crate::gate::chain_reads;
use crate::{DenialKind, Kernel, KernelError, Plan};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Retention {
    Durable,
    ReferenceOnly,
    Transient,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Reason {
    Absent,
    SwitchedOff,
    Unavailable,
    Dropped,
    Ended,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum GapKind {
    Part,
    Stale,
    Missing,
    Denied,
    Unavailable(Reason),
    Rejected,
    Withheld(Retention),
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Gap {
    pub source: SourceName,
    pub kind: GapKind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub source: SourceName,
    pub key: MemoryKey,
    pub revision: Revision,
}

const REASONS: [&str; 5] = ["absent", "switched-off", "unavailable", "dropped", "ended"];

const CLASSES: [&str; 3] = ["durable", "reference-only", "transient"];

impl GapKind {
    fn words(self) -> String {
        match self {
            Self::Unavailable(reason) => format!("unavailable {}", REASONS[reason as usize]),
            Self::Withheld(class) => format!("withheld {}", CLASSES[class as usize]),
            kind => format!("{kind:?}").to_lowercase(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GatherQuery {
    text: Query,
    limit: PageLimit,
    deadline_ms: u64,
    sources: Vec<SourceName>,
    session: Option<SessionName>,
}

impl GatherQuery {
    /// `new` returns `Some` when `Query::new` accepts `text`, `PageLimit::new` accepts `limit`, `deadline_ms`
    /// lies in `1..=LEASE_TERM_MS / 3`, and `sources` is nonempty with each name once, none `tod` and none
    /// holding ASCII whitespace.
    #[must_use]
    pub fn new(
        text: &str,
        limit: usize,
        deadline_ms: u64,
        sources: Vec<SourceName>,
        session: Option<SessionName>,
    ) -> Option<Self> {
        let mut names = BTreeSet::from([SourceName::tod()]);
        let plain =
            |name: &SourceName| !name.as_str().bytes().any(|byte| byte.is_ascii_whitespace());
        let named = !sources.is_empty()
            && sources
                .iter()
                .all(|name| plain(name) && names.insert(name.clone()));
        let timed = (1..=LEASE_TERM_MS / 3).contains(&deadline_ms);
        let (text, limit) = (Query::new(text).ok()?, PageLimit::new(limit)?);
        (named && timed).then_some(Self {
            text,
            limit,
            deadline_ms,
            sources,
            session,
        })
    }
}

#[must_use]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Gathered {
    Whole {
        items: Vec<Item>,
        more: bool,
    },
    Partial {
        items: Vec<Item>,
        more: bool,
        gaps: BTreeSet<Gap>,
    },
}

impl Gathered {
    pub fn whole(&self) -> Result<&[Item], &BTreeSet<Gap>> {
        match self {
            Self::Whole { items, .. } => Ok(items),
            Self::Partial { gaps, .. } => Err(gaps),
        }
    }
}

pub struct Retriever {
    provider: Option<Arc<dyn Retrieval>>,
    list: BTreeMap<SourceName, Retention>,
    on: AtomicBool,
}

#[derive(Default)]
struct Out {
    gaps: BTreeSet<Gap>,
    items: Vec<Item>,
    more: bool,
    bound: Option<Identity>,
}

impl Out {
    fn stop<'a>(
        &mut self,
        sources: impl IntoIterator<Item = &'a SourceName>,
        kind: GapKind,
    ) -> Result<(), KernelError> {
        let gaps = sources
            .into_iter()
            .cloned()
            .map(|source| Gap { source, kind });
        self.gaps.extend(gaps);
        Ok(())
    }
}

impl Retriever {
    #[must_use]
    pub fn new(
        provider: Option<Arc<dyn Retrieval>>,
        list: BTreeMap<SourceName, Retention>,
    ) -> Self {
        let on = AtomicBool::new(false);
        Self { provider, list, on }
    }

    pub fn enable(&self) {
        self.on.store(true, Ordering::SeqCst);
    }

    pub fn disable(&self) {
        self.on.store(false, Ordering::SeqCst);
    }

    fn on(&self) -> bool {
        self.on.load(Ordering::SeqCst)
    }

    pub fn gather(
        &self,
        kernel: &Kernel,
        lease: &Lease,
        run: RunId,
        query: &GatherQuery,
    ) -> Result<Gathered, KernelError> {
        let (task, _) = kernel.running(lease)?;
        let id = run_entry_id(run, TraceLabel::Checkpoint, 0);
        let begun = kernel.run_entry(id, &task, run, TraceLabel::Checkpoint)?;
        begun.ok_or(KernelError::NotFound(Key::TraceEntry(id)))?;
        let deadline = kernel.now()?.as_millis().checked_add(query.deadline_ms);
        let deadline = Timestamp::from_millis(deadline.ok_or(KernelError::OutOfRange)?);
        let mut out = Out::default();
        self.provider_part(kernel, lease, deadline, query, &mut out)?;
        kernel.running(lease)?;
        let (items, more, gaps) = (out.items, out.more, out.gaps);
        if gaps.is_empty() {
            return Ok(Gathered::Whole { items, more });
        }
        let cost = Cost::from_billionths(0);
        let context = TraceContext::new(task.id, run, cost, task.scope, task.compartment);
        let kind = TraceKind::new("retrieval-gap").expect("a well-formed label");
        kernel.record_trace(
            &context,
            kind,
            TracePayload::Bytes(payload(out.bound, &gaps)),
        )?;
        assert!(!gaps.is_empty(), "a partial result names a gap");
        Ok(Gathered::Partial { items, more, gaps })
    }

    fn provider_part(
        &self,
        kernel: &Kernel,
        lease: &Lease,
        deadline: Timestamp,
        query: &GatherQuery,
        out: &mut Out,
    ) -> Result<(), KernelError> {
        let asked = &query.sources;
        let provider = match (&self.provider, self.on()) {
            (None, _) => return out.stop(asked, GapKind::Unavailable(Reason::Absent)),
            (Some(_), false) => return out.stop(asked, GapKind::Unavailable(Reason::SwitchedOff)),
            (Some(provider), true) => provider,
        };
        let Some(identity) = home_identity(kernel, lease.task)? else {
            return out.stop(asked, GapKind::Denied);
        };
        let mut left = BTreeSet::new();
        for source in asked {
            let kind = match self.list.get(source) {
                None => GapKind::Rejected,
                Some(Retention::Transient) => GapKind::Withheld(Retention::Transient),
                Some(_) => {
                    left.insert(source.clone());
                    continue;
                }
            };
            out.stop([source], kind)?;
        }
        if left.is_empty() {
            return Ok(());
        }
        kernel.running(lease)?;
        if !self.on() {
            return out.stop(&left, GapKind::Unavailable(Reason::SwitchedOff));
        }
        let durable = left
            .iter()
            .any(|source| self.list[source] == Retention::Durable);
        let read = durable.then_some(Operation::Read);
        let Ok(id) = kernel.mint(CorrelationId::mint) else {
            return out.stop(&left, GapKind::Rejected);
        };
        let request = BindRequest {
            call: Call { id, deadline },
            identity,
            sources: left,
            operations: [Operation::Find].into_iter().chain(read).collect(),
            session: query.session.clone(),
            versions: BTreeSet::from([VERSION]),
        };
        out.bound = Some(identity);
        let reply = provider.bind(&request);
        let accept = |now| reply.accept(&request.call, now);
        let offer = match self.judged(kernel, lease, accept)? {
            Ok(BindAnswer::Bound(offer)) => offer,
            Ok(BindAnswer::Refused(refusal)) => {
                return out.stop(&request.sources, refused(&refusal));
            }
            Err(reason) => return out.stop(&request.sources, GapKind::Unavailable(reason)),
        };
        let Some(binding) = request.take(offer) else {
            return out.stop(&request.sources, GapKind::Unavailable(Reason::Dropped));
        };
        let granted = binding.sources();
        out.stop(request.sources.difference(granted), GapKind::Denied)?;
        if granted.is_empty() {
            return Ok(());
        }
        let Ok(id) = kernel.mint(CorrelationId::mint) else {
            return out.stop(granted, GapKind::Rejected);
        };
        let request = FindRequest {
            call: Call { id, deadline },
            binding: binding.id().clone(),
            query: query.text.clone(),
            sources: granted.iter().cloned().collect(),
            candidates: Vec::new(),
            limit: query.limit,
        };
        let reply = provider.find(&request);
        let accept = |now| reply.accept(&request.call, now, &binding);
        let kind = match self.judged(kernel, lease, accept)? {
            Ok(FindAnswer::Found(found)) => return self.found(&request, found, out),
            Ok(FindAnswer::Unavailable) => GapKind::Unavailable(Reason::Unavailable),
            Ok(FindAnswer::Ended) => GapKind::Unavailable(Reason::Ended),
            Ok(FindAnswer::Rejected) => GapKind::Rejected,
            Err(reason) => GapKind::Unavailable(reason),
        };
        out.stop(&request.sources, kind)
    }

    fn judged<T>(
        &self,
        kernel: &Kernel,
        lease: &Lease,
        accept: impl FnOnce(Timestamp) -> Result<T, Dropped>,
    ) -> Result<Result<T, Reason>, KernelError> {
        let now = kernel.now()?;
        kernel.running(lease)?;
        if !self.on() {
            return Ok(Err(Reason::SwitchedOff));
        }
        Ok(accept(now).map_err(|_| Reason::Dropped))
    }

    fn found(&self, request: &FindRequest, found: Found, out: &mut Out) -> Result<(), KernelError> {
        let mut seen = BTreeSet::new();
        let kept = found.hits.len() <= request.limit.get()
            && found.hits.iter().all(|hit| match hit {
                Hit::Memory(source, key, _) => {
                    request.sources.contains(source) && seen.insert((source, key))
                }
                Hit::Record(..) => false,
            });
        if !kept {
            return out.stop(&request.sources, GapKind::Unavailable(Reason::Dropped));
        }
        let mut usable = BTreeSet::new();
        for source in &request.sources {
            let (used, lack) = covered(found.covers.get(source));
            if used {
                usable.insert(source);
            }
            if let Some(kind) = lack {
                out.stop([source], kind)?;
            }
        }
        for hit in found.hits {
            if let Hit::Memory(source, key, revision) = hit
                && usable.contains(&source)
            {
                match self.list[&source] {
                    Retention::Durable => out.items.push(Item {
                        source,
                        key,
                        revision,
                    }),
                    class => out.stop([&source], GapKind::Withheld(class))?,
                }
            }
        }
        out.more = found.more;
        Ok(())
    }
}

const fn covered(cover: Option<&Cover>) -> (bool, Option<GapKind>) {
    match cover {
        Some(Cover::Whole(Freshness::Behind(_)) | Cover::Part(Freshness::Behind(_))) => {
            (false, Some(GapKind::Stale))
        }
        Some(Cover::Whole(_)) => (true, None),
        Some(Cover::Part(_)) => (true, Some(GapKind::Part)),
        Some(Cover::Denied) => (false, Some(GapKind::Denied)),
        None | Some(Cover::Unavailable) => (false, Some(GapKind::Unavailable(Reason::Unavailable))),
    }
}

const fn refused(refusal: &Refusal) -> GapKind {
    match refusal {
        Refusal::Version(_) | Refusal::Unavailable => GapKind::Unavailable(Reason::Unavailable),
        Refusal::Scope => GapKind::Denied,
        Refusal::Session | Refusal::Rejected => GapKind::Rejected,
    }
}

fn home_identity(kernel: &Kernel, task: TaskId) -> Result<Option<Identity>, KernelError> {
    let identity = match kernel.identity(task) {
        Ok(identity) => identity,
        Err(KernelError::Denied(DenialKind::Read)) => return Ok(None),
        Err(error) => return Err(error),
    };
    let home = CompartmentId::of(identity.workspace().scope());
    kernel.attempt(|| {
        let key = Key::Task(task);
        let (row, version) = kernel.fetch::<Task>(key.clone())?;
        let mut rows = vec![(key, Some(version))];
        let chain = kernel.scope_chain(row.scope, &mut rows)?;
        if !kernel.unchanged(&rows)? {
            return Ok(Plan::Retry);
        }
        let reads = chain.is_some_and(|chain| chain_reads(&chain, home));
        Ok(Plan::Done(
            (row.compartment == home && reads).then_some(identity),
        ))
    })
}

fn payload(bound: Option<Identity>, gaps: &BTreeSet<Gap>) -> Vec<u8> {
    let mut text = String::from("retrieval-gap 1\n");
    if let Some(identity) = bound {
        let (workspace, principal) = (identity.workspace().scope(), identity.principal().scope());
        let _ = writeln!(text, "bind {workspace} {principal}");
    }
    for gap in gaps {
        let _ = writeln!(text, "{} {}", gap.source.as_str(), gap.kind.words());
    }
    text.into_bytes()
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use tod_core::ports::retrieval::SourceName;

    use super::{Gap, GapKind, Reason, Retention, payload};

    #[test]
    fn the_payload_writes_each_kind_reason_and_class_word_in_the_order_of_the_set() {
        let reasons = [
            Reason::Ended,
            Reason::Absent,
            Reason::Dropped,
            Reason::SwitchedOff,
            Reason::Unavailable,
        ];
        let mut kinds = vec![
            GapKind::Withheld(Retention::Transient),
            GapKind::Rejected,
            GapKind::Withheld(Retention::ReferenceOnly),
            GapKind::Denied,
            GapKind::Missing,
            GapKind::Stale,
            GapKind::Part,
        ];
        kinds.extend(reasons.map(GapKind::Unavailable));
        let source = SourceName::new("memo").unwrap();
        let gaps: BTreeSet<Gap> = kinds
            .into_iter()
            .map(|kind| Gap {
                source: source.clone(),
                kind,
            })
            .collect();
        let words = [
            "part",
            "stale",
            "missing",
            "denied",
            "unavailable absent",
            "unavailable switched-off",
            "unavailable unavailable",
            "unavailable dropped",
            "unavailable ended",
            "rejected",
            "withheld reference-only",
            "withheld transient",
        ];
        let lines: String = words
            .iter()
            .map(|words| format!("memo {words}\n"))
            .collect();
        let text = String::from_utf8(payload(None, &gaps)).unwrap();
        assert_eq!(text, format!("retrieval-gap 1\n{lines}"));
    }
}
