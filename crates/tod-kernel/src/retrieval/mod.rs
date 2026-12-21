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
    CompartmentId, CorrelationId, Cost, Key, RunId, ScopeId, Task, TaskId, Timestamp, TraceKind,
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
    #[must_use]
    pub fn new(
        text: &str,
        limit: usize,
        deadline_ms: u64,
        sources: Vec<SourceName>,
        session: Option<SessionName>,
    ) -> Option<Self> {
        let mut names = BTreeSet::from([SourceName::tod()]);
        let named = !sources.is_empty() && sources.iter().all(|name| names.insert(name.clone()));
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
    reached: Vec<SourceName>,
    gaps: BTreeSet<Gap>,
    items: Vec<Item>,
    more: bool,
    bound: Option<Identity>,
}

impl Out {
    fn put(&mut self, source: SourceName, kind: GapKind) {
        self.gaps.insert(Gap { source, kind });
    }

    fn stop(&mut self, kind: GapKind) -> Result<(), KernelError> {
        for source in self.reached.clone() {
            self.put(source, kind);
        }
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
        out.reached.clone_from(&query.sources);
        self.provider_part(kernel, lease, &task, deadline, query, &mut out)?;
        kernel.running(lease)?;
        let (items, more, gaps) = (out.items, out.more, out.gaps);
        if gaps.is_empty() {
            return Ok(Gathered::Whole { items, more });
        }
        let mut text = String::from("retrieval-gap 1\n");
        if let Some(identity) = out.bound {
            let hex = |scope: ScopeId| format!("{:032x}", u128::from_be_bytes(scope.to_bytes()));
            let workspace = hex(identity.workspace().scope());
            let _ = writeln!(
                text,
                "bind {workspace} {}",
                hex(identity.principal().scope())
            );
        }
        for gap in &gaps {
            let _ = writeln!(text, "{} {}", gap.source.as_str(), gap.kind.words());
        }
        let cost = Cost::from_billionths(0);
        let context = TraceContext::new(task.id, run, cost, task.scope, task.compartment);
        let kind = TraceKind::new("retrieval-gap").map_err(|_| KernelError::Unavailable)?;
        kernel.record_trace(&context, kind, TracePayload::Bytes(text.into_bytes()))?;
        assert!(!gaps.is_empty(), "a partial result names a gap");
        Ok(Gathered::Partial { items, more, gaps })
    }

    fn provider_part(
        &self,
        kernel: &Kernel,
        lease: &Lease,
        task: &Task,
        deadline: Timestamp,
        query: &GatherQuery,
        out: &mut Out,
    ) -> Result<(), KernelError> {
        let provider = match (&self.provider, self.on.load(Ordering::SeqCst)) {
            (None, _) => return out.stop(GapKind::Unavailable(Reason::Absent)),
            (Some(_), false) => return out.stop(GapKind::Unavailable(Reason::SwitchedOff)),
            (Some(provider), true) => provider,
        };
        let identity = match kernel.identity(task.id) {
            Ok(identity) if reads_home(kernel, task.id, identity)? => identity,
            Ok(_) | Err(KernelError::Denied(DenialKind::Read)) => return out.stop(GapKind::Denied),
            Err(error) => return Err(error),
        };
        let mut left = BTreeSet::new();
        for source in &query.sources {
            match self.list.get(source) {
                None => out.put(source.clone(), GapKind::Rejected),
                Some(Retention::Transient) => {
                    out.put(source.clone(), GapKind::Withheld(Retention::Transient));
                }
                Some(_) => drop(left.insert(source.clone())),
            }
        }
        out.reached = left.iter().cloned().collect();
        if left.is_empty() {
            return Ok(());
        }
        kernel.running(lease)?;
        let durable = left
            .iter()
            .any(|source| self.list[source] == Retention::Durable);
        let read = durable.then_some(Operation::Read);
        let Ok(id) = kernel.mint(CorrelationId::mint) else {
            return out.stop(GapKind::Rejected);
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
        let offer = match self.judged(kernel, lease, out, |now| reply.accept(&request.call, now))? {
            Some(BindAnswer::Bound(offer)) => offer,
            Some(BindAnswer::Refused(refusal)) => return out.stop(refused(&refusal)),
            None => return Ok(()),
        };
        let Some(binding) = request.take(offer) else {
            return out.stop(GapKind::Unavailable(Reason::Dropped));
        };
        for source in request.sources.difference(binding.sources()) {
            out.put(source.clone(), GapKind::Denied);
        }
        out.reached = binding.sources().iter().cloned().collect();
        if out.reached.is_empty() {
            return Ok(());
        }
        let Ok(id) = kernel.mint(CorrelationId::mint) else {
            return out.stop(GapKind::Rejected);
        };
        let request = FindRequest {
            call: Call { id, deadline },
            binding: binding.id().clone(),
            query: query.text.clone(),
            sources: out.reached.clone(),
            candidates: Vec::new(),
            limit: query.limit,
        };
        let reply = provider.find(&request);
        let accept = |now| reply.accept(&request.call, now, &binding);
        let kind = match self.judged(kernel, lease, out, accept)? {
            Some(FindAnswer::Found(found)) => return self.found(&request, found, out),
            Some(FindAnswer::Unavailable) => GapKind::Unavailable(Reason::Unavailable),
            Some(FindAnswer::Ended) => GapKind::Unavailable(Reason::Ended),
            Some(FindAnswer::Rejected) => GapKind::Rejected,
            None => return Ok(()),
        };
        out.stop(kind)
    }

    fn judged<T>(
        &self,
        kernel: &Kernel,
        lease: &Lease,
        out: &mut Out,
        accept: impl FnOnce(Timestamp) -> Result<T, Dropped>,
    ) -> Result<Option<T>, KernelError> {
        let now = kernel.now()?;
        kernel.running(lease)?;
        let accepted = match self.on.load(Ordering::SeqCst) {
            true => accept(now).map_err(|_| Reason::Dropped),
            false => Err(Reason::SwitchedOff),
        };
        match accepted {
            Ok(body) => Ok(Some(body)),
            Err(reason) => out.stop(GapKind::Unavailable(reason)).map(|()| None),
        }
    }

    fn found(&self, request: &FindRequest, found: Found, out: &mut Out) -> Result<(), KernelError> {
        let mut seen = BTreeSet::new();
        let asked = |source| request.sources.contains(source);
        let shaped = found.hits.iter().all(|hit| match hit {
            Hit::Memory(source, key, _) => asked(source) && seen.insert((source, key)),
            Hit::Record(..) => false,
        });
        if !shaped || found.hits.len() > request.limit.get() {
            return out.stop(GapKind::Unavailable(Reason::Dropped));
        }
        let mut usable = BTreeSet::new();
        for source in &request.sources {
            let kind = match found.covers.get(source) {
                Some(Cover::Whole(Freshness::Behind(_)) | Cover::Part(Freshness::Behind(_))) => {
                    GapKind::Stale
                }
                Some(Cover::Whole(_)) => {
                    usable.insert(source);
                    continue;
                }
                Some(Cover::Part(_)) => {
                    usable.insert(source);
                    GapKind::Part
                }
                Some(Cover::Denied) => GapKind::Denied,
                None | Some(Cover::Unavailable) => GapKind::Unavailable(Reason::Unavailable),
            };
            out.put(source.clone(), kind);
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
                    class => out.put(source, GapKind::Withheld(class)),
                }
            }
        }
        out.more = found.more;
        Ok(())
    }
}

const fn refused(refusal: &Refusal) -> GapKind {
    match refusal {
        Refusal::Version(_) | Refusal::Unavailable => GapKind::Unavailable(Reason::Unavailable),
        Refusal::Scope => GapKind::Denied,
        Refusal::Session | Refusal::Rejected => GapKind::Rejected,
    }
}

fn reads_home(kernel: &Kernel, task: TaskId, identity: Identity) -> Result<bool, KernelError> {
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
        Ok(Plan::Done(row.compartment == home && reads))
    })
}
