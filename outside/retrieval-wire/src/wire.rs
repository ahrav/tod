use std::collections::{BTreeMap, BTreeSet};

pub type Tick = u64;

pub const OWN: Source = Source("own");

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Source(pub &'static str);

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Key(pub &'static str);

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Revision(pub u64);

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct RequestId(pub u128);

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct BindingId(pub u64);

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub struct Version(pub u32);

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Operation {
    Find,
    Read,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Scope {
    pub workspace: &'static str,
    pub principal: &'static str,
    pub sources: BTreeSet<Source>,
    pub operations: BTreeSet<Operation>,
}

impl Scope {
    pub fn states_party(&self) -> bool {
        !self.workspace.is_empty() || !self.principal.is_empty()
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct Bind {
    pub scope: Scope,
    pub session: Option<&'static str>,
    pub version: Version,
    pub id: Option<RequestId>,
}

#[derive(Clone, PartialEq, Eq)]
pub struct Binding {
    pub id: BindingId,
    pub version: Version,
    pub scope: Scope,
    pub ends: Option<Tick>,
    pub request: Option<RequestId>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    Version,
    Workspace,
    Principal,
    Scope,
    Session,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BindReply {
    Bound(Binding),
    Refused(Refusal),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Find {
    pub binding: BindingId,
    pub id: RequestId,
    pub query: &'static str,
    pub sources: BTreeSet<Source>,
    pub candidates: BTreeSet<Key>,
    pub limit: usize,
    pub deadline: Tick,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Hit {
    pub source: Source,
    pub key: Key,
    pub revision: Revision,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Coverage {
    Whole,
    Part,
    None,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Freshness {
    Current,
    Behind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SourceReport {
    pub coverage: Coverage,
    pub freshness: Option<Freshness>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Cause {
    Denied,
    Unavailable,
    Stale,
    Unstated,
    Ended,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Gap {
    pub source: Source,
    pub cause: Cause,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FindReply {
    pub id: RequestId,
    pub binding: Option<BindingId>,
    pub hits: Vec<Hit>,
    pub sources: BTreeMap<Source, SourceReport>,
    pub gaps: Vec<Gap>,
    pub cut: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Read {
    pub binding: BindingId,
    pub id: RequestId,
    pub source: Source,
    pub key: Key,
    pub expected: Revision,
    pub deadline: Tick,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Provenance {
    pub origin: &'static str,
    pub written: Tick,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReadOutcome {
    Content {
        content: String,
        revision: Revision,
        provenance: Provenance,
    },
    Changed,
    Missing,
    Denied,
    Unavailable,
    Ended,
}

#[derive(Clone, PartialEq, Eq)]
pub struct ReadReply {
    pub id: RequestId,
    pub binding: Option<BindingId>,
    pub outcome: ReadOutcome,
    /// `stands` names the revision that now stands where the outcome is `Changed`.
    pub stands: Option<Revision>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Request {
    Bind(Bind),
    Find(Find),
    Read(Read),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reply {
    Bind(BindReply),
    Find(FindReply),
    Read(ReadReply),
}

impl Reply {
    pub fn id(&self) -> Option<RequestId> {
        match self {
            Reply::Bind(_) => None,
            Reply::Find(reply) => Some(reply.id),
            Reply::Read(reply) => Some(reply.id),
        }
    }

    pub fn binding(&self) -> Option<BindingId> {
        match self {
            Reply::Bind(_) => None,
            Reply::Find(reply) => reply.binding,
            Reply::Read(reply) => reply.binding,
        }
    }
}

impl std::fmt::Debug for Bind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut shown = f.debug_struct("Bind");
        shown.field("scope", &self.scope);
        shown.field("session", &self.session);
        shown.field("version", &self.version);
        if let Some(id) = &self.id {
            shown.field("id", id);
        }
        shown.finish()
    }
}

impl std::fmt::Debug for Binding {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut shown = f.debug_struct("Binding");
        shown.field("id", &self.id);
        shown.field("version", &self.version);
        shown.field("scope", &self.scope);
        shown.field("ends", &self.ends);
        if let Some(request) = &self.request {
            shown.field("request", request);
        }
        shown.finish()
    }
}

impl std::fmt::Debug for ReadReply {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut shown = f.debug_struct("ReadReply");
        shown.field("id", &self.id);
        shown.field("binding", &self.binding);
        shown.field("outcome", &self.outcome);
        if let Some(stands) = &self.stands {
            shown.field("stands", stands);
        }
        shown.finish()
    }
}
