#![deny(clippy::wildcard_enum_match_arm)]

use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use crate::identity::{Identity, PrincipalId, WorkspaceId};
use crate::ports::record_store::{PAGE_BOUND, PageLimit};
use crate::records::{
    Authority, Budget, CompartmentId, CorrelationId, Cost, Key, Scope, ScopeId, Statement,
    TextError, Timestamp, bounded_text, check_bound,
};

pub const VERSION: u32 = 1;

bounded_text! {
    SourceName, at most 64 bytes;
    MemoryKey, at most 512 bytes;
    Revision, at most 128 bytes;
    View, at most 128 bytes;
    BindingId, at most 128 bytes;
    SessionName, at most 256 bytes;
    Provenance, at most 1024 bytes;
    Query, at most 4096 bytes;
}

impl SourceName {
    pub fn tod() -> Self {
        Self("tod".to_owned())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Call {
    pub id: CorrelationId,
    pub deadline: Timestamp,
}

#[derive(serde::Deserialize, Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[serde(rename_all = "lowercase")]
pub enum Operation {
    Find,
    Read,
}

#[derive(Clone, PartialEq, Eq)]
pub struct Content(Vec<u8>);

impl Content {
    pub const fn new(bytes: Vec<u8>) -> Self {
        Self(bytes)
    }

    pub fn as_bytes(&self) -> &[u8] {
        &self.0
    }
}

impl fmt::Debug for Content {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Content({} bytes)", self.0.len())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    pub key: Key,
    pub version: u64,
    pub text: Statement,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BindRequest {
    pub call: Call,
    pub identity: Identity,
    pub sources: BTreeSet<SourceName>,
    pub operations: BTreeSet<Operation>,
    pub session: Option<SessionName>,
    pub versions: BTreeSet<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FindRequest {
    pub call: Call,
    pub binding: BindingId,
    pub query: Query,
    pub sources: Vec<SourceName>,
    pub candidates: Vec<Candidate>,
    pub limit: PageLimit,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadRequest {
    pub call: Call,
    pub binding: BindingId,
    pub source: SourceName,
    pub key: MemoryKey,
    pub expected: Revision,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Binding {
    id: BindingId,
    request: CorrelationId,
    identity: Identity,
    version: u32,
    sources: BTreeSet<SourceName>,
    operations: BTreeSet<Operation>,
    ends: Timestamp,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Offer(Binding);

impl Offer {
    pub fn new(
        request: &BindRequest,
        id: BindingId,
        version: u32,
        sources: &BTreeSet<SourceName>,
        operations: &BTreeSet<Operation>,
        ends: Timestamp,
    ) -> Option<Self> {
        request.versions.contains(&version).then(|| {
            Self(Binding {
                id,
                request: request.call.id,
                identity: request.identity,
                version,
                sources: sources & &request.sources,
                operations: operations & &request.operations,
                ends,
            })
        })
    }
}

impl Binding {
    pub const fn id(&self) -> &BindingId {
        &self.id
    }

    pub const fn identity(&self) -> Identity {
        self.identity
    }

    pub const fn version(&self) -> u32 {
        self.version
    }

    pub const fn sources(&self) -> &BTreeSet<SourceName> {
        &self.sources
    }

    pub const fn operations(&self) -> &BTreeSet<Operation> {
        &self.operations
    }

    pub const fn ends(&self) -> Timestamp {
        self.ends
    }
}

impl BindRequest {
    #[must_use = "a binding stands only where take gives it"]
    pub fn take(&self, Offer(binding): Offer) -> Option<Binding> {
        let within = binding.request == self.call.id
            && binding.identity == self.identity
            && self.versions.contains(&binding.version)
            && binding.sources.is_subset(&self.sources)
            && binding.operations.is_subset(&self.operations);
        within.then_some(binding)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BindAnswer {
    Bound(Offer),
    Refused(Refusal),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    Version(BTreeSet<u32>),
    Scope,
    Session,
    Unavailable,
    Rejected,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FindAnswer {
    Found(Found),
    Unavailable,
    Ended,
    Rejected,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    pub hits: Vec<Hit>,
    pub more: bool,
    pub covers: BTreeMap<SourceName, Cover>,
}

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum Hit {
    Record(Key, u64),
    Memory(SourceName, MemoryKey, Revision),
}

impl fmt::Debug for Hit {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Record(_, version) => write!(f, "Record(.., {version})"),
            Self::Memory(source, _, revision) => write!(f, "Memory({source:?}, .., {revision:?})"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Cover {
    Whole(Freshness),
    Part(Freshness),
    Denied,
    Unavailable,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Freshness {
    Current(View),
    Behind(View),
    Unstated,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReadAnswer {
    Content(Served),
    Changed(Revision),
    Missing,
    Denied,
    Unavailable,
    Ended,
    Rejected,
}

#[derive(Clone, PartialEq, Eq)]
pub struct Served {
    pub content: Content,
    pub revision: Revision,
    pub provenance: Provenance,
    pub freshness: Freshness,
}

impl fmt::Debug for Served {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (content, revision, freshness) = (&self.content, &self.revision, &self.freshness);
        write!(f, "Served({content:?}, {revision:?}, {freshness:?}, ..)")
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dropped {
    Mismatched,
    Version,
    Late,
}

#[derive(Clone)]
pub struct Reply<T>(CorrelationId, Option<(BindingId, u32)>, T);

impl<T> fmt::Debug for Reply<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Reply({:?}, ..)", self.0)
    }
}

impl<T> Reply<T> {
    fn judge(self, call: &Call, now: Timestamp, binding: Option<&Binding>) -> Result<T, Dropped> {
        let Self(request, under, body) = self;
        let named =
            request == call.id && under.as_ref().map(|under| &under.0) == binding.map(Binding::id);
        if !named {
            Err(Dropped::Mismatched)
        } else if under.map(|under| under.1) != binding.map(Binding::version) {
            Err(Dropped::Version)
        } else if now > call.deadline {
            Err(Dropped::Late)
        } else {
            Ok(body)
        }
    }
}

impl Reply<BindAnswer> {
    pub const fn bind(request: CorrelationId, body: BindAnswer) -> Self {
        Self(request, None, body)
    }

    pub fn accept(self, call: &Call, now: Timestamp) -> Result<BindAnswer, Dropped> {
        self.judge(call, now, None)
    }
}

mod sealed {
    pub trait Under {}

    impl Under for super::FindAnswer {}

    impl Under for super::ReadAnswer {}
}

impl<T: sealed::Under> Reply<T> {
    pub const fn served(request: CorrelationId, binding: BindingId, version: u32, body: T) -> Self {
        Self(request, Some((binding, version)), body)
    }

    pub fn accept(self, call: &Call, now: Timestamp, binding: &Binding) -> Result<T, Dropped> {
        self.judge(call, now, Some(binding))
    }
}

pub trait Retrieval: Send + Sync {
    fn bind(&self, request: &BindRequest) -> Reply<BindAnswer>;

    fn find(&self, request: &FindRequest) -> Reply<FindAnswer>;

    fn read(&self, request: &ReadRequest) -> Reply<ReadAnswer>;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub workspace: WorkspaceId,
    pub source: SourceName,
    pub key: MemoryKey,
    pub content: Content,
    pub readers: BTreeSet<PrincipalId>,
    pub provenance: Provenance,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fault {
    Down,
    Part,
    Lag,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Logged {
    Bind(BindRequest),
    Find(FindRequest),
    Read(ReadRequest),
}

#[derive(Default)]
pub struct InMemoryRetrieval {
    state: Mutex<State>,
}

type Kept = Vec<(u64, Option<(Revision, Entry)>)>;

type Ranked = (Reverse<usize>, usize, Hit);

#[derive(Default)]
struct State {
    entries: BTreeMap<(WorkspaceId, SourceName, MemoryKey), Kept>,
    written: u64,
    hidden: BTreeMap<(Identity, SourceName, MemoryKey), u64>,
    taken: BTreeSet<(Identity, SourceName)>,
    faults: BTreeMap<(WorkspaceId, SourceName), Fault>,
    bindings: BTreeMap<BindingId, Binding>,
    made: u64,
    last_end_ms: u64,
    unavailable: bool,
    log: Vec<Logged>,
    hook: Option<Arc<dyn Fn() + Send + Sync>>,
}

impl InMemoryRetrieval {
    pub const BINDING_LENGTH_MS: u64 = 600_000;

    pub fn record(&self, entry: Entry) -> Revision {
        let mut state = self.lock();
        state.written += 1;
        let write = state.written;
        let located = (entry.workspace, entry.source.clone(), entry.key.clone());
        let kept = state.entries.entry(located).or_default();
        let count = kept.iter().filter(|(_, held)| held.is_some()).count();
        let revision = Revision(format!("r{}", count + 1));
        kept.push((write, Some((revision.clone(), entry))));
        revision
    }

    pub fn delete(&self, workspace: WorkspaceId, source: SourceName, key: MemoryKey) {
        let mut state = self.lock();
        state.written += 1;
        let write = state.written;
        let kept = state.entries.entry((workspace, source, key)).or_default();
        kept.push((write, None));
    }

    pub fn hide(&self, identity: Identity, source: SourceName, key: MemoryKey) {
        let mut state = self.lock();
        let written = state.written;
        let key = (identity, source, key);
        state.hidden.entry(key).or_insert(written);
    }

    pub fn take_source(&self, identity: Identity, source: SourceName) {
        self.lock().taken.insert((identity, source));
    }

    pub fn set_available(&self, available: bool) {
        self.lock().unavailable = !available;
    }

    pub fn restart(&self) {
        self.lock().bindings.clear();
    }

    pub fn fault(&self, workspace: WorkspaceId, source: SourceName, fault: Fault) {
        self.lock().faults.insert((workspace, source), fault);
    }

    pub fn clear_faults(&self) {
        self.lock().faults.clear();
    }

    pub fn on_call(&self, hook: Box<dyn Fn() + Send + Sync>) {
        let _replaced = self.lock().hook.replace(Arc::from(hook));
    }

    pub fn requests(&self) -> Vec<Logged> {
        self.lock().log.clone()
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn enter(&self, request: Logged) -> MutexGuard<'_, State> {
        let mut state = self.lock();
        state.log.push(request);
        if let Some(hook) = state.hook.clone() {
            drop(state);
            hook();
            state = self.lock();
        }
        state
    }
}

impl Retrieval for InMemoryRetrieval {
    fn bind(&self, request: &BindRequest) -> Reply<BindAnswer> {
        let answer = self.enter(Logged::Bind(request.clone())).bind(request);
        Reply::bind(request.call.id, answer)
    }

    fn find(&self, request: &FindRequest) -> Reply<FindAnswer> {
        let answer = self.enter(Logged::Find(request.clone())).find(request);
        Reply::served(request.call.id, request.binding.clone(), VERSION, answer)
    }

    fn read(&self, request: &ReadRequest) -> Reply<ReadAnswer> {
        let answer = self.enter(Logged::Read(request.clone())).read(request);
        Reply::served(request.call.id, request.binding.clone(), VERSION, answer)
    }
}

impl State {
    fn cover(&self, who: Identity, source: &SourceName) -> (u64, Cover) {
        if self.taken.contains(&(who, source.clone())) {
            return (0, Cover::Denied);
        }
        match self.faults.get(&(who.workspace(), source.clone())) {
            Some(Fault::Down) => return (0, Cover::Unavailable),
            Some(Fault::Part) => return (u64::MAX, Cover::Part(Freshness::Unstated)),
            None => return (u64::MAX, Cover::Whole(Freshness::Unstated)),
            Some(Fault::Lag) => {}
        }
        let (mut last, mut count) = (0, 0usize);
        let principal = who.principal();
        for (key, kept) in self.in_source(who, source) {
            let until = self.hidden.get(&(who, source.clone(), key.clone()));
            let mut prior = false;
            for (write, held) in kept {
                if until.is_some_and(|end| write > end) {
                    break;
                }
                let readable = held
                    .as_ref()
                    .is_some_and(|(_, e)| e.readers.contains(&principal));
                if prior || readable {
                    last = last.max(*write);
                    count += 1;
                }
                prior = readable;
            }
        }
        let view = View(format!("v{}", count.saturating_sub(1)));
        let cover = Cover::Whole(Freshness::Behind(view));
        (last.saturating_sub(1), cover)
    }

    fn in_source(
        &self,
        who: Identity,
        source: &SourceName,
    ) -> impl Iterator<Item = (&MemoryKey, &Kept)> {
        self.entries.iter().filter_map(move |((w, s, key), kept)| {
            (*w == who.workspace() && s == source).then_some((key, kept))
        })
    }

    fn visible<'a>(&self, who: Identity, kept: &'a Kept, at: u64) -> Option<&'a (Revision, Entry)> {
        let (_, newest) = kept.last()?.1.as_ref()?;
        let key = (who, newest.source.clone(), newest.key.clone());
        let reads = |e: &Entry| e.readers.contains(&who.principal());
        if !reads(newest) || self.hidden.contains_key(&key) {
            return None;
        }
        let (_, held) = kept.iter().rfind(|(w, _)| *w <= at)?;
        held.as_ref().filter(|(_, e)| reads(e))
    }

    fn bind(&mut self, request: &BindRequest) -> BindAnswer {
        if self.unavailable {
            return BindAnswer::Refused(Refusal::Unavailable);
        }
        if request.operations.is_empty() {
            return BindAnswer::Refused(Refusal::Rejected);
        }
        let open = |source: &&SourceName| {
            **source != SourceName::tod()
                && !self.taken.contains(&(request.identity, (*source).clone()))
        };
        let granted = request.sources.iter().filter(open).cloned().collect();
        let deadline = request.call.deadline.as_millis();
        let end_ms = deadline.saturating_add(InMemoryRetrieval::BINDING_LENGTH_MS);
        let ends = Timestamp::from_millis(self.last_end_ms.max(end_ms));
        let id = BindingId(format!("b-{}", self.made + 1));
        match Offer::new(request, id, VERSION, &granted, &request.operations, ends) {
            None => BindAnswer::Refused(Refusal::Version(BTreeSet::from([VERSION]))),
            Some(Offer(bound)) if bound.sources.is_empty() && !request.sources.is_empty() => {
                BindAnswer::Refused(Refusal::Scope)
            }
            Some(Offer(bound)) => {
                self.made += 1;
                self.last_end_ms = ends.as_millis();
                self.bindings.insert(bound.id.clone(), bound.clone());
                BindAnswer::Bound(Offer(bound))
            }
        }
    }

    fn find(&self, request: &FindRequest) -> FindAnswer {
        if self.unavailable {
            return FindAnswer::Unavailable;
        }
        let Some(binding) = self.bindings.get(&request.binding) else {
            return FindAnswer::Ended;
        };
        let sources: BTreeSet<&SourceName> = request.sources.iter().collect();
        let keys: BTreeSet<&Key> = request.candidates.iter().map(|c| &c.key).collect();
        let unheld = !binding.operations.contains(&Operation::Find)
            || !sources.iter().all(|s| binding.sources.contains(*s));
        let repeated =
            sources.len() < request.sources.len() || keys.len() < request.candidates.len();
        let out_of_form = (sources.is_empty() && keys.is_empty()) || keys.len() > PAGE_BOUND;
        if unheld || repeated || out_of_form {
            return FindAnswer::Rejected;
        }
        let tod = (!keys.is_empty()).then(SourceName::tod);
        let (mut covers, mut ranked) = (BTreeMap::new(), Vec::new());
        let who = binding.identity;
        for (index, source) in tod.iter().chain(&request.sources).enumerate() {
            let (at, cover) = self.cover(who, source);
            let divisor = match covers.entry(source.clone()).or_insert(cover) {
                Cover::Part(_) => 2,
                Cover::Whole(_) => 1,
                Cover::Denied | Cover::Unavailable => continue,
            };
            let matched = self.matches(who, source, request, at, request.candidates.len() + index);
            let searched = matched.len() / divisor;
            let flagged = matched.into_iter().enumerate();
            ranked.extend(flagged.map(|(at, matched)| (matched, at < searched)));
        }
        ranked.sort();
        let searched = ranked.iter().filter(|(_, searched)| *searched).count();
        let limited = ranked.into_iter().take(request.limit.get());
        let hits: Vec<Hit> = limited
            .filter_map(|((.., hit), searched)| searched.then_some(hit))
            .collect();
        let more = searched > hits.len();
        FindAnswer::Found(Found { hits, more, covers })
    }

    fn matches(
        &self,
        who: Identity,
        source: &SourceName,
        find: &FindRequest,
        at: u64,
        place: usize,
    ) -> Vec<Ranked> {
        let query = find.query.as_str().as_bytes();
        let rank = |place: usize, text: &[u8], hit: Hit| {
            let count = text.windows(query.len()).filter(|w| *w == query).count();
            (count > 0).then_some((Reverse(count), place, hit))
        };
        if *source == SourceName::tod() {
            return find
                .candidates
                .iter()
                .enumerate()
                .filter_map(|(place, record)| {
                    let hit = Hit::Record(record.key.clone(), record.version);
                    rank(place, record.text.as_str().as_bytes(), hit)
                })
                .collect();
        }
        self.in_source(who, source)
            .filter_map(|(key, kept)| {
                let (revision, entry) = self.visible(who, kept, at)?;
                let hit = Hit::Memory(source.clone(), key.clone(), revision.clone());
                rank(place, entry.content.as_bytes(), hit)
            })
            .collect()
    }

    fn read(&self, request: &ReadRequest) -> ReadAnswer {
        if self.unavailable {
            return ReadAnswer::Unavailable;
        }
        let Some(binding) = self.bindings.get(&request.binding) else {
            return ReadAnswer::Ended;
        };
        let (who, source, key) = (binding.identity, &request.source, &request.key);
        if !binding.operations.contains(&Operation::Read) || !binding.sources.contains(source) {
            return ReadAnswer::Rejected;
        }
        let (mut horizon, cover) = self.cover(who, source);
        let mut freshness = match cover {
            Cover::Denied => return ReadAnswer::Denied,
            Cover::Unavailable => return ReadAnswer::Unavailable,
            Cover::Whole(freshness) | Cover::Part(freshness) => freshness,
        };
        let located = (who.workspace(), source.clone(), key.clone());
        let Some(kept) = self.entries.get(&located) else {
            return ReadAnswer::Missing;
        };
        // Lag omits one visible write. A Find may have named that write before lag began.
        if let Some((write, Some((revision, _)))) = kept.last()
            && *write > horizon
            && *revision == request.expected
        {
            horizon = *write;
            freshness = Freshness::Unstated;
        }
        match self.visible(who, kept, horizon) {
            None => ReadAnswer::Missing,
            Some((revision, _)) if *revision != request.expected => {
                ReadAnswer::Changed(revision.clone())
            }
            Some((revision, entry)) => ReadAnswer::Content(Served {
                content: entry.content.clone(),
                revision: revision.clone(),
                provenance: entry.provenance.clone(),
                freshness,
            }),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Staging {
    Record(Entry),
    Delete(WorkspaceId, SourceName, MemoryKey),
    Hide(Identity, SourceName, MemoryKey),
    TakeSource(Identity, SourceName),
    Available(bool),
    Restart,
    Fault(WorkspaceId, SourceName, Fault),
    HoldReply,
    ClearFaults,
}

impl Staging {
    const fn declinable(&self) -> bool {
        match self {
            Self::Fault(..) | Self::HoldReply | Self::ClearFaults => true,
            Self::Record(_) | Self::Delete(..) | Self::Hide(..) | Self::TakeSource(..) => false,
            Self::Available(_) | Self::Restart => false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Declined;

pub trait Factory {
    fn port(&self) -> &dyn Retrieval;

    fn now(&self) -> Timestamp;

    fn stage(&self, staging: &Staging) -> Result<Option<Revision>, Declined>;

    /// Restore availability and release faults and held replies when a decline skips the rest of a case.
    fn reset_after_decline(&self);
}

#[must_use = "not_played names the rows that the factory declined"]
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Played {
    pub calls: Vec<String>,
    pub not_played: Vec<String>,
    pub accepted: Vec<Accepted>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Accepted {
    pub accepted_at: Timestamp,
    pub ends: Timestamp,
}

const DEADLINE_MS: u64 = 1_000;
const FORMAT: &str = "the fixture's format is 1";
const CONTRACT: &str = "the fixture's contract version is 1";
const ACCEPTED: &str =
    "a reply names its call, its binding and its version, and is read by its deadline";
const TAKEN: &str = "a binding stands within the Bind that asked for it";
const LIMIT: &str = "a Find holds at most its limit of hits";
const DISTINCT: &str = "the hits of a Find are distinct";
const NO_MORE: &str = "a Find with no hit under whole covers states more false";
const CANDIDATES: &str = "every record hit is a candidate at the version sent";
const ASKED: &str = "every memory hit is of an asked source";
const COVERED: &str = "no hit is of a source that is denied or unavailable";
const REPORTED: &str = "every asked source has one cover";
const TOKENS: &str = "no key, revision, view, source name or binding id holds a fixture's token";
const PLACES: &str = "a set holds at most 65,535 cases";
const STEP_IDS: &str = "the steps of a case have distinct ids";
const COUNTED: &str = "a found row states its count unless a cover is part";
const SCOPES: &str = "the workspaces and the principals of a set have distinct names and scope ids";
const CANDIDATE_NAMES: &str = "the candidates of a set have distinct names";

pub fn conformance(factory: &dyn Factory, set: &fixture::Set) -> Played {
    let numbers = set
        .files
        .iter()
        .map(|(_, file)| (file.format, file.contract));
    for (format, contract) in numbers.chain([(set.records.format, set.records.contract)]) {
        assert_eq!(format, 1, "{FORMAT}");
        assert_eq!(contract, VERSION, "{CONTRACT}");
    }
    let tokens = set.tokens();
    let (mut played, mut bindings, mut place) = (Played::default(), BTreeSet::new(), 0);
    for (file, cases) in &set.files {
        for case in &cases.cases {
            let at = format!("{file} {}", case.id);
            place = u16::checked_add(place, 1).unwrap_or_else(|| panic!("{at}: {PLACES}"));
            let ids: BTreeSet<&str> = case.steps.iter().map(|step| step.id.as_str()).collect();
            assert_eq!(ids.len(), case.steps.len(), "{at}: {STEP_IDS}");
            for step in &case.steps {
                if let Some(fixture::Expect::Found(found)) = &step.expect {
                    let part = found
                        .covers
                        .values()
                        .any(|c| *c == fixture::CoverWord::Part);
                    assert!(part || found.count.is_some(), "{at} {}: {COUNTED}", step.id);
                }
            }
            let mut play = Play::new(factory, set, &tokens, bindings, place, &at);
            for (index, step) in case.steps.iter().enumerate() {
                play.step(step, &format!("{at} {}", step.id), &mut played);
                if play.declined {
                    played
                        .not_played
                        .extend(case.steps[index..].iter().map(|s| format!("{at} {}", s.id)));
                    factory.reset_after_decline();
                    break;
                }
            }
            bindings = play.bindings;
        }
    }
    played
}

enum Done {
    Bind(Option<BindAnswer>),
    Find(Option<FindAnswer>),
    Read(Option<ReadAnswer>),
}

type Labels = BTreeMap<(WorkspaceId, SourceName, MemoryKey, String), (Revision, Vec<Revision>)>;

struct Play<'a> {
    factory: &'a dyn Factory,
    set: &'a fixture::Set,
    tokens: &'a BTreeSet<String>,
    place: u16,
    workspaces: BTreeMap<&'a str, WorkspaceId>,
    principals: BTreeMap<&'a str, Identity>,
    labels: Labels,
    done: BTreeMap<&'a str, Done>,
    replies: BTreeMap<&'a str, Reply<BindAnswer>>,
    bound: BTreeMap<&'a str, Binding>,
    bindings: BTreeSet<BindingId>,
    calls: u128,
    declined: bool,
}

impl<'a> Play<'a> {
    fn new(
        factory: &'a dyn Factory,
        set: &'a fixture::Set,
        tokens: &'a BTreeSet<String>,
        bindings: BTreeSet<BindingId>,
        place: u16,
        at: &str,
    ) -> Self {
        let mut play = Self {
            factory,
            set,
            tokens,
            place,
            workspaces: BTreeMap::new(),
            principals: BTreeMap::new(),
            labels: Labels::new(),
            done: BTreeMap::new(),
            replies: BTreeMap::new(),
            bound: BTreeMap::new(),
            bindings,
            calls: 0,
            declined: false,
        };
        let roots: BTreeMap<&str, Scope> = set
            .records
            .workspaces
            .iter()
            .map(|w| (w.name.as_str(), play.scope(&w.id, None)))
            .collect();
        let mut children = Vec::new();
        for principal in &set.records.principals {
            let root = roots
                .get(principal.workspace.as_str())
                .unwrap_or_else(|| play.unknown(at, &principal.workspace));
            let own = principal
                .id
                .as_ref()
                .map(|id| play.scope(id, Some(root.id)));
            children.extend(own.as_ref().map(|own| own.id));
            let identity = Identity::of_chain(own.iter().chain([root]))
                .unwrap_or_else(|| play.unknown(at, &principal.name));
            play.workspaces
                .insert(principal.workspace.as_str(), identity.workspace());
            play.principals.insert(principal.name.as_str(), identity);
        }
        let root_ids = roots.values().map(|root| root.id);
        let scope_ids: BTreeSet<ScopeId> = root_ids.chain(children.iter().copied()).collect();
        let identities: BTreeSet<&Identity> = play.principals.values().collect();
        assert!(
            scope_ids.len() == set.records.workspaces.len() + children.len()
                && identities.len() == set.records.principals.len(),
            "{at}: {SCOPES}"
        );
        let names: BTreeSet<&str> = set
            .records
            .candidates
            .iter()
            .map(|c| c.name.as_str())
            .collect();
        assert_eq!(
            names.len(),
            set.records.candidates.len(),
            "{at}: {CANDIDATE_NAMES}"
        );
        for entry in &set.records.entries {
            play.stage(&fixture::Stage::Record(entry.clone()), at);
        }
        play
    }

    fn scope(&self, id: &str, parent: Option<ScopeId>) -> Scope {
        let mut bytes = id
            .parse::<ScopeId>()
            .map_or_else(|_| self.unknown(id, "id"), ScopeId::to_bytes);
        bytes[..2].copy_from_slice(&self.place.to_be_bytes());
        let id = ScopeId::from_bytes(bytes);
        let budget = Budget::capped_at(Cost::from_billionths(0));
        let at = Timestamp::from_millis(0);
        let mut scope = Scope::new(id, Authority::empty(), budget, CompartmentId::of(id), at);
        scope.parent = parent;
        scope
    }

    fn unknown(&self, at: &str, name: &str) -> ! {
        panic!("{at}: the set names no {name} of the place {}", self.place)
    }

    fn workspace(&self, name: &str, at: &str) -> WorkspaceId {
        *self
            .workspaces
            .get(name)
            .unwrap_or_else(|| self.unknown(at, name))
    }

    fn principal(&self, name: &str, at: &str) -> Identity {
        *self
            .principals
            .get(name)
            .unwrap_or_else(|| self.unknown(at, name))
    }

    fn revision(
        &self,
        workspace: WorkspaceId,
        source: &SourceName,
        key: &MemoryKey,
        label: &str,
    ) -> Revision {
        let mut located = (workspace, source.clone(), key.clone(), label.to_owned());
        if let Some((made, _)) = self.labels.get(&located) {
            return made.clone();
        }
        let literal = Revision::new(label).unwrap_or_else(|_| self.unknown(label, "revision"));
        located.3.clear();
        let recorded = self
            .labels
            .range(located..)
            .take_while(|((w, s, k, _), _)| (*w, s, k) == (workspace, source, key))
            .flat_map(|(_, (latest, prior))| std::iter::once(latest).chain(prior));
        if !recorded.clone().any(|r| r == &literal) {
            return literal;
        }
        let used: BTreeSet<&Revision> = recorded.collect();
        (0..=used.len())
            .map(|n| Revision::new(&n.to_string()).expect("a decimal index fits a revision"))
            .find(|r| !used.contains(r))
            .expect("more distinct candidates than recorded revisions")
    }

    fn entry(&self, entry: &fixture::Entry, at: &str) -> Entry {
        Entry {
            workspace: self.workspace(&entry.workspace, at),
            source: entry.source.clone(),
            key: entry.key.clone(),
            content: Content::new(entry.text.clone().into_bytes()),
            readers: entry
                .readers
                .iter()
                .map(|name| self.principal(name, at).principal())
                .collect(),
            provenance: entry.provenance.clone(),
        }
    }

    fn stage(&mut self, stage: &fixture::Stage, at: &str) {
        use fixture::Stage as S;
        let fault = |faulted: &fixture::Faulted, fault| {
            Staging::Fault(
                self.workspace(&faulted.workspace, at),
                faulted.source.clone(),
                fault,
            )
        };
        let staging = match stage {
            S::Record(entry) => Staging::Record(self.entry(entry, at)),
            S::Delete(l) => Staging::Delete(
                self.workspace(&l.workspace, at),
                l.source.clone(),
                l.key.clone(),
            ),
            S::Hide(h) => Staging::Hide(
                self.principal(&h.principal, at),
                h.source.clone(),
                h.key.clone(),
            ),
            S::TakeSource(t) => {
                Staging::TakeSource(self.principal(&t.principal, at), t.source.clone())
            }
            S::Available(up) => Staging::Available(*up),
            S::Restart => Staging::Restart,
            S::SourceDown(s) => fault(s, Fault::Down),
            S::SourcePart(s) => fault(s, Fault::Part),
            S::LagStated(s) => fault(s, Fault::Lag),
            S::HoldReply => Staging::HoldReply,
            S::Clear => Staging::ClearFaults,
        };
        match (self.factory.stage(&staging), &staging, stage) {
            (Ok(Some(revision)), Staging::Record(made), S::Record(entry)) => {
                let label = (
                    made.workspace,
                    made.source.clone(),
                    made.key.clone(),
                    entry.revision.clone(),
                );
                use std::collections::btree_map::Entry;
                match self.labels.entry(label) {
                    Entry::Vacant(slot) => {
                        slot.insert((revision, Vec::new()));
                    }
                    Entry::Occupied(mut slot) => {
                        let (latest, prior) = slot.get_mut();
                        prior.push(std::mem::replace(latest, revision));
                    }
                }
            }
            (Ok(None), Staging::Record(_), _) => {
                panic!("{at}: a factory gives the revision that a record made")
            }
            (Ok(_), ..) => {}
            (Err(Declined), ..) if staging.declinable() => self.declined = true,
            (Err(Declined), ..) => panic!("{at}: the factory declines a state"),
        }
    }
}

impl<'a> Play<'a> {
    fn step(&mut self, step: &'a fixture::Step, at: &str, played: &mut Played) {
        let (call, plain) = (
            step.expect.is_some() && step.rule.is_some(),
            step.expect.is_none() && step.rule.is_none(),
        );
        let (under, alone) = (step.under.is_some(), step.earlier.is_none());
        match (&step.stage, &step.bind, &step.find, &step.read) {
            (Some(stage), None, None, None)
                if plain && !under && alone && step.deadline.is_none() =>
            {
                return self.stage(stage, at);
            }
            (None, Some(bind), None, None) if call && !under => self.bind(step, bind, at, played),
            (None, None, Some(find), None) if call && under && alone => self.find(step, find, at),
            (None, None, None, Some(read)) if call && under && alone => self.read(step, read, at),
            _ => panic!(
                "{at}: a step holds one of stage, bind, find and read, with the keys of its kind"
            ),
        }
        played.calls.push(at.to_owned());
    }

    fn call(&mut self, step: &fixture::Step) -> Call {
        self.calls += 1;
        if self.calls > u128::from(u32::MAX) {
            panic!("the playback's request ids hold no further call");
        }
        let now = self.factory.now().as_millis();
        let deadline = match step.deadline {
            Some(fixture::Deadline::Past) => now
                .checked_sub(1)
                .expect("the factory's clock reads past 0"),
            None => now.saturating_add(DEADLINE_MS),
        };
        let draw = (u128::from(self.place) << 32) + self.calls;
        let id = CorrelationId::mint(Timestamp::from_millis(0), draw)
            .expect("time 0 lies inside the id range");
        Call {
            id,
            deadline: Timestamp::from_millis(deadline),
        }
    }

    fn opened<T>(&self, step: &fixture::Step, at: &str, accepted: Result<T, Dropped>) -> Option<T> {
        let late = step.expect == Some(fixture::Expect::Dropped(fixture::Drop::Late));
        match accepted {
            Err(Dropped::Late) if late => None,
            Ok(body) if !late => Some(body),
            Ok(_) => panic!("{}: {at}", rule(step, at)),
            Err(Dropped::Mismatched | Dropped::Version | Dropped::Late) => {
                panic!("{ACCEPTED}: {at}")
            }
        }
    }

    fn under(&self, step: &fixture::Step, at: &str) -> Binding {
        let name = step
            .under
            .as_deref()
            .unwrap_or_else(|| self.unknown(at, "bind step"));
        self.bound
            .get(name)
            .cloned()
            .unwrap_or_else(|| self.unknown(at, name))
    }

    fn clean(&self, text: &str, at: &str) {
        let held = self
            .tokens
            .iter()
            .find(|token| text.contains(token.as_str()));
        assert!(held.is_none(), "{TOKENS}: {at}");
    }

    fn bind(
        &mut self,
        step: &'a fixture::Step,
        bind: &fixture::Bind,
        at: &str,
        played: &mut Played,
    ) {
        let call = self.call(step);
        let request = BindRequest {
            call,
            identity: self.principal(&bind.principal, at),
            sources: bind.sources.iter().cloned().collect(),
            operations: bind.operations.iter().copied().collect(),
            session: bind.session.clone(),
            versions: bind.versions.iter().copied().collect(),
        };
        let sentence = rule(step, at);
        if let Some(earlier) = step.earlier.as_deref() {
            let reply = self
                .replies
                .get(earlier)
                .unwrap_or_else(|| self.unknown(at, earlier));
            let now = self.factory.now();
            assert_eq!(
                reply.clone().accept(&call, now),
                Err(Dropped::Mismatched),
                "{sentence}: {at}"
            );
            if let Some(Done::Bind(Some(BindAnswer::Bound(offer)))) = self.done.get(earlier) {
                assert_eq!(request.take(offer.clone()), None, "{sentence}: {at}");
            }
        }
        let reply = self.factory.port().bind(&request);
        let now = self.factory.now();
        let body = self.opened(step, at, reply.clone().accept(&call, now));
        let taken = match &body {
            Some(BindAnswer::Bound(offer)) => {
                let checked = if step.earlier.is_some() {
                    sentence
                } else {
                    TAKEN
                };
                let taken = request
                    .take(offer.clone())
                    .unwrap_or_else(|| panic!("{checked}: {at}"));
                self.clean(taken.id().as_str(), at);
                let own = self.bindings.insert(taken.id().clone());
                assert!(own, "{}: {at}", Rule::ScopeOfItsOwn.sentence());
                played.accepted.push(Accepted {
                    accepted_at: now,
                    ends: taken.ends(),
                });
                self.bound.insert(step.id.as_str(), taken.clone());
                Some(taken)
            }
            Some(BindAnswer::Refused(Refusal::Version(accepts))) => {
                assert!(request.versions.is_disjoint(accepts), "{sentence}: {at}");
                None
            }
            Some(BindAnswer::Refused(
                Refusal::Scope | Refusal::Session | Refusal::Unavailable | Refusal::Rejected,
            ))
            | None => None,
        };
        if let Some(answer) = &body {
            let fits = self.bind_fits(step.expect.as_ref(), answer, taken.as_ref(), at);
            assert!(fits, "{sentence}: {at}");
        }
        self.replies.insert(step.id.as_str(), reply);
        self.done.insert(step.id.as_str(), Done::Bind(body));
    }

    fn bind_fits(
        &self,
        expect: Option<&fixture::Expect>,
        answer: &BindAnswer,
        taken: Option<&Binding>,
        at: &str,
    ) -> bool {
        use fixture::Expect as E;
        match expect {
            Some(E::SameAs(earlier)) => match self.done.get(earlier.as_str()) {
                Some(Done::Bind(Some(BindAnswer::Bound(_)))) => {
                    let first = &self.bound[earlier.as_str()];
                    taken.is_some_and(|now| {
                        now.version == first.version
                            && now.sources == first.sources
                            && now.operations == first.operations
                    })
                }
                Some(Done::Bind(Some(first @ BindAnswer::Refused(_)))) => first == answer,
                Some(Done::Bind(None) | Done::Find(_) | Done::Read(_)) | None => {
                    self.unknown(at, earlier)
                }
            },
            Some(
                E::Bound(_) | E::RefusedVersion(_) | E::RefusedScope | E::Unavailable | E::Rejected,
            ) => match answer {
                BindAnswer::Bound(_) => {
                    matches!(expect, Some(E::Bound(bound)) if taken.is_some_and(|binding| {
                        binding.version == bound.version
                            && binding.sources == bound.sources.iter().cloned().collect()
                            && binding.operations == bound.operations.iter().copied().collect()
                    }))
                }
                BindAnswer::Refused(reason) => match reason {
                    Refusal::Version(accepts) => {
                        matches!(expect, Some(E::RefusedVersion(list)) if list.accepts.iter().all(|version| accepts.contains(version)))
                    }
                    Refusal::Scope => matches!(expect, Some(E::RefusedScope)),
                    Refusal::Unavailable => matches!(expect, Some(E::Unavailable)),
                    Refusal::Rejected => matches!(expect, Some(E::Rejected)),
                    Refusal::Session => false,
                },
            },
            Some(
                E::Found(_)
                | E::Content(_)
                | E::Changed(_)
                | E::Missing
                | E::Denied
                | E::Ended
                | E::Dropped(_),
            )
            | None => self.unknown(at, "expectation of a Bind"),
        }
    }
}

impl<'a> Play<'a> {
    fn find(&mut self, step: &'a fixture::Step, find: &fixture::Find, at: &str) {
        let binding = self.under(step, at);
        let call = self.call(step);
        let candidates = find
            .candidates
            .iter()
            .map(|name| self.candidate(name, at))
            .collect();
        let request = FindRequest {
            call,
            binding: binding.id().clone(),
            query: find.query.clone(),
            sources: find.sources.clone(),
            candidates,
            limit: PageLimit::new(find.limit).unwrap_or_else(|| self.unknown(at, "limit")),
        };
        let reply = self.factory.port().find(&request);
        let mut body = self.opened(step, at, reply.accept(&call, self.factory.now(), &binding));
        if let Some(answer) = &mut body {
            use fixture::Expect as E;
            let expect = step.expect.as_ref();
            let fits = match answer {
                FindAnswer::Found(found) => {
                    let covers = self.general(&request, found, at);
                    if covers.len() != found.covers.len() {
                        found.covers.retain(|source, _| covers.contains_key(source));
                    }
                    if let Some(E::Found(expected)) = expect {
                        self.found(expected, found, &covers, binding.identity().workspace(), at)
                    } else {
                        self.find_fits(expect, answer, at)
                    }
                }
                FindAnswer::Unavailable | FindAnswer::Ended | FindAnswer::Rejected => {
                    self.find_fits(expect, answer, at)
                }
            };
            assert!(fits, "{}: {at}", rule(step, at));
        }
        self.done.insert(step.id.as_str(), Done::Find(body));
    }

    fn find_fits(&self, expect: Option<&fixture::Expect>, answer: &FindAnswer, at: &str) -> bool {
        use fixture::Expect as E;
        match expect {
            Some(E::Found(_) | E::Unavailable | E::Ended | E::Rejected) => match answer {
                FindAnswer::Found(_) => false,
                FindAnswer::Unavailable => matches!(expect, Some(E::Unavailable)),
                FindAnswer::Ended => matches!(expect, Some(E::Ended)),
                FindAnswer::Rejected => matches!(expect, Some(E::Rejected)),
            },
            Some(E::SameAs(earlier)) => match self.done.get(earlier.as_str()) {
                Some(Done::Find(Some(earlier))) => earlier == answer,
                Some(Done::Find(None) | Done::Bind(_) | Done::Read(_)) | None => {
                    self.unknown(at, earlier)
                }
            },
            Some(
                E::Bound(_)
                | E::RefusedVersion(_)
                | E::RefusedScope
                | E::Content(_)
                | E::Changed(_),
            ) => self.unknown(at, "expectation of a Find"),
            Some(E::Missing | E::Denied | E::Dropped(_)) | None => {
                self.unknown(at, "expectation of a Find")
            }
        }
    }

    fn candidate(&self, name: &str, at: &str) -> Candidate {
        let record = self.set.records.candidates.iter().find(|c| c.name == name);
        let record = record.unwrap_or_else(|| self.unknown(at, name));
        Candidate {
            key: self.record(&record.record, at),
            version: record.record.version,
            text: record.text.clone(),
        }
    }

    fn record(&self, hit: &fixture::RecordHit, at: &str) -> Key {
        Key::Claim(
            hit.claim
                .parse()
                .unwrap_or_else(|_| self.unknown(at, &hit.claim)),
        )
    }

    fn general(
        &self,
        request: &FindRequest,
        found: &Found,
        at: &str,
    ) -> BTreeMap<SourceName, fixture::CoverWord> {
        let tod = SourceName::tod();
        let mut asked: BTreeSet<&SourceName> = request.sources.iter().collect();
        if !request.candidates.is_empty() {
            asked.insert(&tod);
        }
        let covers: BTreeMap<SourceName, fixture::CoverWord> = found
            .covers
            .iter()
            .filter(|(source, _)| asked.contains(source))
            .map(|(source, cover)| (source.clone(), word(cover)))
            .collect();
        let distinct: BTreeSet<&Hit> = found.hits.iter().collect();
        let whole = covers
            .values()
            .all(|cover| *cover == fixture::CoverWord::Whole);
        assert!(found.hits.len() <= request.limit.get(), "{LIMIT}: {at}");
        assert_eq!(distinct.len(), found.hits.len(), "{DISTINCT}: {at}");
        assert!(
            !found.hits.is_empty() || !whole || !found.more,
            "{NO_MORE}: {at}"
        );
        assert_eq!(covers.len(), asked.len(), "{REPORTED}: {at}");
        for hit in &found.hits {
            let source = match hit {
                Hit::Record(key, version) => {
                    let sent = request
                        .candidates
                        .iter()
                        .any(|c| (&c.key, c.version) == (key, *version));
                    assert!(sent, "{CANDIDATES}: {at}");
                    &tod
                }
                Hit::Memory(source, key, revision) => {
                    assert!(request.sources.contains(source), "{ASKED}: {at}");
                    self.clean(key.as_str(), at);
                    self.clean(revision.as_str(), at);
                    source
                }
            };
            let open = covers.get(source).is_some_and(|cover| {
                *cover == fixture::CoverWord::Whole || *cover == fixture::CoverWord::Part
            });
            assert!(open, "{COVERED}: {at}");
        }
        for (source, cover) in &found.covers {
            self.clean(source.as_str(), at);
            if let Some(view) = cover_view(cover) {
                self.clean(view.as_str(), at);
            }
        }
        covers
    }

    fn found(
        &self,
        expected: &fixture::Found,
        found: &Found,
        covers: &BTreeMap<SourceName, fixture::CoverWord>,
        workspace: WorkspaceId,
        at: &str,
    ) -> bool {
        let hits = |listed: &[fixture::Hit]| -> Vec<Hit> {
            listed
                .iter()
                .map(|hit| self.hit(hit, workspace, at))
                .collect()
        };
        let (among, holds) = (hits(&expected.among), hits(&expected.holds));
        let behind: BTreeSet<&SourceName> = found
            .covers
            .iter()
            .filter(|(source, cover)| covers.contains_key(*source) && cover_behind(cover))
            .map(|(source, _)| source)
            .collect();
        expected.count.is_none_or(|count| found.hits.len() == count)
            && found.hits.iter().all(|hit| among.contains(hit))
            && holds.iter().all(|hit| found.hits.contains(hit))
            && found.more == expected.more
            && *covers == expected.covers
            && behind == expected.behind.iter().collect()
    }

    fn hit(&self, hit: &fixture::Hit, workspace: WorkspaceId, at: &str) -> Hit {
        match hit {
            fixture::Hit::Record(record) => Hit::Record(self.record(record, at), record.version),
            fixture::Hit::Memory(memory) => {
                let revision =
                    self.revision(workspace, &memory.source, &memory.key, &memory.revision);
                Hit::Memory(memory.source.clone(), memory.key.clone(), revision)
            }
        }
    }
}

impl<'a> Play<'a> {
    fn read(&mut self, step: &'a fixture::Step, read: &fixture::Read, at: &str) {
        let binding = self.under(step, at);
        let workspace = binding.identity().workspace();
        let call = self.call(step);
        let revision = |label: &str| self.revision(workspace, &read.source, &read.key, label);
        let request = ReadRequest {
            call,
            binding: binding.id().clone(),
            source: read.source.clone(),
            key: read.key.clone(),
            expected: revision(&read.expected),
        };
        let reply = self.factory.port().read(&request);
        let body = self.opened(step, at, reply.accept(&call, self.factory.now(), &binding));
        if let Some(answer) = &body {
            use fixture::Expect as E;
            match answer {
                ReadAnswer::Content(served) => {
                    self.clean(served.revision.as_str(), at);
                    if let Some(view) = freshness_view(&served.freshness) {
                        self.clean(view.as_str(), at);
                    }
                }
                ReadAnswer::Changed(now) => self.clean(now.as_str(), at),
                ReadAnswer::Missing | ReadAnswer::Denied | ReadAnswer::Unavailable => {}
                ReadAnswer::Ended | ReadAnswer::Rejected => {}
            }
            let expect = step.expect.as_ref();
            let fits = match expect {
                Some(
                    E::Content(_)
                    | E::Changed(_)
                    | E::Missing
                    | E::Denied
                    | E::Unavailable
                    | E::Ended
                    | E::Rejected,
                ) => match answer {
                    ReadAnswer::Content(served) => {
                        matches!(expect, Some(E::Content(expected)) if served.content.as_bytes() == expected.text.as_bytes()
                        && served.revision == revision(&expected.revision)
                        && served.provenance == expected.provenance
                        && behind(&served.freshness) == expected.behind)
                    }
                    ReadAnswer::Changed(now) => {
                        matches!(expect, Some(E::Changed(label)) if *now == revision(label))
                    }
                    ReadAnswer::Missing => matches!(expect, Some(E::Missing)),
                    ReadAnswer::Denied => matches!(expect, Some(E::Denied)),
                    ReadAnswer::Unavailable => matches!(expect, Some(E::Unavailable)),
                    ReadAnswer::Ended => matches!(expect, Some(E::Ended)),
                    ReadAnswer::Rejected => matches!(expect, Some(E::Rejected)),
                },
                Some(E::SameAs(earlier)) => match self.done.get(earlier.as_str()) {
                    Some(Done::Read(Some(earlier))) => earlier == answer,
                    Some(Done::Read(None) | Done::Bind(_) | Done::Find(_)) | None => {
                        self.unknown(at, earlier)
                    }
                },
                Some(
                    E::Bound(_)
                    | E::RefusedVersion(_)
                    | E::RefusedScope
                    | E::Found(_)
                    | E::Dropped(_),
                )
                | None => self.unknown(at, "expectation of a Read"),
            };
            assert!(fits, "{}: {at}", rule(step, at));
        }
        self.done.insert(step.id.as_str(), Done::Read(body));
    }
}

fn rule(step: &fixture::Step, at: &str) -> &'static str {
    step.rule.map_or_else(
        || panic!("{at}: a call step names its rule"),
        Rule::sentence,
    )
}

fn freshness_view(freshness: &Freshness) -> Option<&View> {
    match freshness {
        Freshness::Current(view) | Freshness::Behind(view) => Some(view),
        Freshness::Unstated => None,
    }
}

fn behind(freshness: &Freshness) -> bool {
    match freshness {
        Freshness::Behind(_) => true,
        Freshness::Current(_) | Freshness::Unstated => false,
    }
}

fn cover_behind(cover: &Cover) -> bool {
    match cover {
        Cover::Whole(freshness) | Cover::Part(freshness) => behind(freshness),
        Cover::Denied | Cover::Unavailable => false,
    }
}

fn cover_view(cover: &Cover) -> Option<&View> {
    match cover {
        Cover::Whole(freshness) | Cover::Part(freshness) => freshness_view(freshness),
        Cover::Denied | Cover::Unavailable => None,
    }
}

fn word(cover: &Cover) -> fixture::CoverWord {
    match cover {
        Cover::Whole(_) => fixture::CoverWord::Whole,
        Cover::Part(_) => fixture::CoverWord::Part,
        Cover::Denied => fixture::CoverWord::Denied,
        Cover::Unavailable => fixture::CoverWord::Unavailable,
    }
}

pub use fixture::Rule;

pub mod fixture {
    use std::collections::{BTreeMap, BTreeSet};

    use super::{MemoryKey, Operation, Provenance, Query, SessionName, SourceName};
    use crate::records::Statement;

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct Set {
        pub records: Records,
        pub files: Vec<(String, CaseFile)>,
    }

    impl Set {
        pub fn steps(&self) -> impl Iterator<Item = &Step> {
            self.files
                .iter()
                .flat_map(|(_, file)| &file.cases)
                .flat_map(|case| &case.steps)
        }

        pub fn texts(&self) -> impl Iterator<Item = &str> {
            let staged = self.steps().filter_map(|step| match &step.stage {
                Some(Stage::Record(entry)) => Some(entry),
                Some(
                    Stage::Delete(_) | Stage::Hide(_) | Stage::TakeSource(_) | Stage::Available(_),
                ) => None,
                Some(
                    Stage::Restart
                    | Stage::SourceDown(_)
                    | Stage::SourcePart(_)
                    | Stage::LagStated(_),
                ) => None,
                Some(Stage::HoldReply | Stage::Clear) | None => None,
            });
            let entries = self
                .records
                .entries
                .iter()
                .chain(staged)
                .map(|entry| entry.text.as_str());
            entries.chain(
                self.records
                    .candidates
                    .iter()
                    .map(|candidate| candidate.text.as_str()),
            )
        }

        pub fn tokens(&self) -> BTreeSet<String> {
            let last = |text: &str| text.rsplit(' ').next().unwrap_or_default().to_owned();
            self.texts().map(last).collect()
        }
    }

    #[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    pub struct Records {
        pub format: u32,
        pub contract: u32,
        pub workspaces: Vec<Workspace>,
        pub principals: Vec<Principal>,
        pub sources: Vec<SourceName>,
        pub entries: Vec<Entry>,
        pub candidates: Vec<Candidate>,
    }

    #[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    pub struct Workspace {
        pub name: String,
        pub organization: String,
        pub id: String,
    }

    #[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    pub struct Principal {
        pub name: String,
        pub workspace: String,
        pub id: Option<String>,
    }

    #[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    pub struct Entry {
        pub workspace: String,
        pub source: SourceName,
        pub key: MemoryKey,
        pub revision: String,
        pub text: String,
        pub readers: Vec<String>,
        pub provenance: Provenance,
    }

    #[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    pub struct Candidate {
        pub name: String,
        pub record: RecordHit,
        pub text: Statement,
    }

    #[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    pub struct RecordHit {
        pub claim: String,
        pub version: u64,
    }

    #[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    pub struct MemoryHit {
        pub source: SourceName,
        pub key: MemoryKey,
        pub revision: String,
    }

    #[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
    #[serde(rename_all = "snake_case", deny_unknown_fields)]
    pub enum Hit {
        Memory(MemoryHit),
        Record(RecordHit),
    }

    #[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    pub struct CaseFile {
        pub format: u32,
        pub contract: u32,
        pub cases: Vec<Case>,
    }

    #[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    pub struct Case {
        pub id: String,
        pub steps: Vec<Step>,
    }

    #[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    pub struct Step {
        pub id: String,
        pub stage: Option<Stage>,
        pub bind: Option<Bind>,
        pub find: Option<Find>,
        pub read: Option<Read>,
        pub under: Option<String>,
        pub deadline: Option<Deadline>,
        pub earlier: Option<String>,
        pub expect: Option<Expect>,
        pub rule: Option<Rule>,
    }

    impl Step {
        pub const fn is_call(&self) -> bool {
            self.stage.is_none()
        }
    }

    #[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
    #[serde(rename_all = "snake_case", deny_unknown_fields)]
    pub enum Stage {
        Record(Entry),
        Delete(Located),
        Hide(Hidden),
        TakeSource(Taken),
        Available(bool),
        Restart,
        SourceDown(Faulted),
        SourcePart(Faulted),
        LagStated(Faulted),
        HoldReply,
        Clear,
    }

    #[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    pub struct Located {
        pub workspace: String,
        pub source: SourceName,
        pub key: MemoryKey,
    }

    #[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    pub struct Hidden {
        pub principal: String,
        pub source: SourceName,
        pub key: MemoryKey,
    }

    #[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    pub struct Taken {
        pub principal: String,
        pub source: SourceName,
    }

    #[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    pub struct Faulted {
        pub workspace: String,
        pub source: SourceName,
    }

    #[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    pub struct Bind {
        pub principal: String,
        pub sources: Vec<SourceName>,
        pub operations: Vec<Operation>,
        pub session: Option<SessionName>,
        pub versions: Vec<u32>,
    }

    #[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    pub struct Find {
        pub query: Query,
        pub sources: Vec<SourceName>,
        #[serde(default)]
        pub candidates: Vec<String>,
        pub limit: usize,
    }

    #[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    pub struct Read {
        pub source: SourceName,
        pub key: MemoryKey,
        pub expected: String,
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize)]
    #[serde(rename_all = "snake_case")]
    pub enum Deadline {
        Past,
    }

    #[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
    #[serde(rename_all = "snake_case", deny_unknown_fields)]
    pub enum Expect {
        Bound(Bound),
        RefusedVersion(Accepts),
        RefusedScope,
        Found(Found),
        Content(Content),
        Changed(String),
        Missing,
        Denied,
        Unavailable,
        Ended,
        Rejected,
        SameAs(String),
        Dropped(Drop),
    }

    #[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    pub struct Bound {
        pub sources: Vec<SourceName>,
        pub operations: Vec<Operation>,
        pub version: u32,
    }

    #[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    pub struct Accepts {
        pub accepts: Vec<u32>,
    }

    #[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    pub struct Found {
        pub among: Vec<Hit>,
        pub count: Option<usize>,
        pub more: bool,
        pub covers: BTreeMap<SourceName, CoverWord>,
        #[serde(default)]
        pub holds: Vec<Hit>,
        #[serde(default)]
        pub behind: Vec<SourceName>,
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize)]
    #[serde(rename_all = "snake_case")]
    pub enum CoverWord {
        Whole,
        Part,
        Denied,
        Unavailable,
    }

    #[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    pub struct Content {
        pub text: String,
        pub revision: String,
        pub provenance: Provenance,
        #[serde(default)]
        pub behind: bool,
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize)]
    #[serde(rename_all = "snake_case")]
    pub enum Drop {
        Late,
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, serde::Deserialize)]
    #[serde(rename_all = "kebab-case")]
    pub enum Rule {
        BindingStatesTheRequest,
        RefusalStatesItsCause,
        RejectedRequest,
        EarlierBindIsDropped,
        AnswerFollowsTheRequest,
        EmptyIsAValue,
        HiddenChangesNothing,
        HiddenReadsAsAbsent,
        AbsentReadsMissing,
        DeniedSpeaksOfASource,
        NeverHeldIsRejected,
        OutageIsNotEmpty,
        OutageOfASource,
        PartIsNotWhole,
        LagIsStated,
        LateReplyIsDropped,
        EndedBinding,
        FaultLifts,
        ContentAtTheExpectedRevision,
        ChangedCarriesTheRevision,
        WorkspacesApart,
        ScopeOfItsOwn,
        ReadNotBehindItsFind,
        RevisionOfItsOwnKey,
    }

    impl Rule {
        pub const fn sentence(self) -> &'static str {
            match self {
                Self::BindingStatesTheRequest => {
                    "a binding grants what its Bind asked, at a version it offered"
                }
                Self::RefusalStatesItsCause => "a Bind refusal states its cause",
                Self::RejectedRequest => "a request outside the contract's form is rejected",
                Self::EarlierBindIsDropped => {
                    "a reply or a binding of an earlier Bind is never taken for a later one"
                }
                Self::AnswerFollowsTheRequest => {
                    "an answer is a function of the request and of what the binding may see"
                }
                Self::EmptyIsAValue => "a complete search with no match is a value of its own",
                Self::HiddenChangesNothing => "a hidden entry changes no hit, no more and no cover",
                Self::HiddenReadsAsAbsent => "a hidden key reads as a key never recorded",
                Self::AbsentReadsMissing => "a key the source does not hold reads Missing",
                Self::DeniedSpeaksOfASource => {
                    "a denial speaks of a source the principal lost since Bind"
                }
                Self::NeverHeldIsRejected => {
                    "a source or an operation that the binding never held is rejected"
                }
                Self::OutageIsNotEmpty => "a provider that is not available never answers empty",
                Self::OutageOfASource => {
                    "a source that is down is unavailable beside the other sources"
                }
                Self::PartIsNotWhole => "a part is never handed on as the whole",
                Self::LagIsStated => "a view behind is stated where the provider can tell",
                Self::LateReplyIsDropped => "a reply read after its deadline is dropped as late",
                Self::EndedBinding => "a request under an ended binding answers Ended",
                Self::FaultLifts => "after clear each call gives its plain answer",
                Self::ContentAtTheExpectedRevision => {
                    "a Read gives content at the expected revision"
                }
                Self::ChangedCarriesTheRevision => {
                    "another expected revision answers Changed with the revision that now stands"
                }
                Self::WorkspacesApart => "another workspace's entries change no answer",
                Self::ScopeOfItsOwn => {
                    "no request of one principal is served under a scope made for another"
                }
                Self::ReadNotBehindItsFind => {
                    "a Read is never served behind the Find that named its key"
                }
                Self::RevisionOfItsOwnKey => {
                    "a revision of one key does not change with a write to another key"
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, BTreeSet};
    use std::sync::Arc;

    use super::{
        BindAnswer, BindRequest, Binding, BindingId, Call, Candidate, Content, Cover, Dropped,
        FindAnswer, FindRequest, Found, Freshness, Hit, InMemoryRetrieval, MemoryKey, Offer,
        Operation, Provenance, Query, ReadAnswer, ReadRequest, Reply, Retrieval, Revision, Served,
        SessionName, SourceName, View,
    };
    use crate::identity::Identity;
    use crate::ports::record_store::{PAGE_BOUND, PageLimit};
    use crate::records::{
        Authority, Budget, ClaimId, CompartmentId, CorrelationId, Cost, Key, Scope, ScopeId,
        Statement, TextError, Timestamp,
    };

    fn scope(draw: u128, parent: Option<ScopeId>) -> Scope {
        let id = ScopeId::mint(Timestamp::from_millis(1), draw).unwrap();
        let budget = Budget::capped_at(Cost::from_billionths(0));
        let mut scope = Scope::new(
            id,
            Authority::empty(),
            budget,
            CompartmentId::of(id),
            Timestamp::from_millis(1),
        );
        scope.parent = parent;
        scope
    }

    fn identities() -> [Identity; 3] {
        let [w1, w2] = [scope(1, None), scope(2, None)];
        let p2 = scope(3, Some(w1.id));
        let identity = |chain: &[&Scope]| Identity::of_chain(chain.iter().copied()).unwrap();
        [identity(&[&w1]), identity(&[&p2, &w1]), identity(&[&w2])]
    }

    fn call(draw: u128, deadline: u64) -> Call {
        let id = CorrelationId::mint(Timestamp::from_millis(0), draw).unwrap();
        Call {
            id,
            deadline: Timestamp::from_millis(deadline),
        }
    }

    fn source(name: &str) -> SourceName {
        SourceName::new(name).unwrap()
    }

    fn request(
        identity: Identity,
        versions: &[u32],
        sources: &[&str],
        operations: &[Operation],
    ) -> BindRequest {
        BindRequest {
            call: call(1, 100),
            identity,
            sources: sources.iter().map(|name| source(name)).collect(),
            operations: operations.iter().copied().collect(),
            session: Some(SessionName::new("shared-session").unwrap()),
            versions: versions.iter().copied().collect(),
        }
    }

    fn binding(request: &BindRequest, id: &str, version: u32) -> Option<Binding> {
        offer(request, id, version).and_then(|offer| request.take(offer))
    }

    fn offer(request: &BindRequest, id: &str, version: u32) -> Option<Offer> {
        let id = BindingId::new(id).unwrap();
        let end = Timestamp::from_millis(160);
        Offer::new(
            request,
            id,
            version,
            &request.sources,
            &request.operations,
            end,
        )
    }

    #[test]
    fn binding_ends_do_not_regress_with_decreasing_deadlines() {
        let port = InMemoryRetrieval::default();
        let mut bind = request(identities()[0], &[1], &["notes"], &[Operation::Read]);
        let ends = [(1, 100, 10), (2, 50, 20)].map(|(id, deadline, now)| {
            bind.call = call(id, deadline);
            let BindAnswer::Bound(offer) = port
                .bind(&bind)
                .accept(&bind.call, Timestamp::from_millis(now))
                .unwrap()
            else {
                panic!("expected a binding")
            };
            bind.take(offer).unwrap().ends()
        });
        assert!(ends[1] >= ends[0], "{ends:?}");
    }

    #[test]
    fn a_third_binding_ends_no_earlier_than_the_first() {
        let port = InMemoryRetrieval::default();
        let mut bind = request(identities()[0], &[1], &["notes"], &[Operation::Read]);
        let ends = [(1, 100), (2, 50), (3, 60)].map(|(id, deadline)| {
            bind.call = call(id, deadline);
            let BindAnswer::Bound(offer) = port.bind(&bind).2 else {
                panic!("expected a binding")
            };
            bind.take(offer).unwrap().ends()
        });
        assert!(ends[2] >= ends[0], "{ends:?}");
    }

    #[test]
    fn read_does_not_regress_when_lag_follows_find() {
        let port = InMemoryRetrieval::default();
        let who = identities()[0];
        let bind = request(who, &[1], &["notes"], &[Operation::Find, Operation::Read]);
        let BindAnswer::Bound(offer) = port.bind(&bind).2 else {
            panic!("expected a binding")
        };
        let bound = bind.take(offer).unwrap();
        let mut entry = super::Entry {
            workspace: who.workspace(),
            source: source("notes"),
            key: MemoryKey::new("key").unwrap(),
            content: Content::new(b"old".to_vec()),
            readers: [who.principal()].into(),
            provenance: Provenance::new("notes").unwrap(),
        };
        port.record(entry.clone());
        entry.content = Content::new(b"new".to_vec());
        let revision = port.record(entry.clone());
        let find = FindRequest {
            call: call(2, 100),
            binding: bound.id().clone(),
            query: Query::new("new").unwrap(),
            sources: vec![entry.source.clone()],
            candidates: vec![],
            limit: PageLimit::new(1).unwrap(),
        };
        let FindAnswer::Found(found) = port.find(&find).2 else {
            panic!("expected hits")
        };
        assert_eq!(
            found.hits,
            [Hit::Memory(
                entry.source.clone(),
                entry.key.clone(),
                revision.clone()
            )]
        );
        port.fault(who.workspace(), entry.source.clone(), super::Fault::Lag);
        let read = ReadRequest {
            call: call(3, 100),
            binding: bound.id().clone(),
            source: entry.source,
            key: entry.key,
            expected: revision.clone(),
        };
        assert_eq!(
            port.read(&read).2,
            ReadAnswer::Content(Served {
                content: entry.content,
                revision,
                provenance: entry.provenance,
                freshness: Freshness::Unstated
            })
        );
    }

    #[test]
    fn a_lag_that_omits_a_delete_serves_the_write_before_it_as_behind() {
        let port = InMemoryRetrieval::default();
        let who = identities()[0];
        let bind = request(who, &[1], &["notes"], &[Operation::Read]);
        let BindAnswer::Bound(offer) = port.bind(&bind).2 else {
            panic!("expected a binding")
        };
        let bound = bind.take(offer).unwrap();
        let entry = |key: &str| super::Entry {
            workspace: who.workspace(),
            source: source("notes"),
            key: MemoryKey::new(key).unwrap(),
            content: Content::new(b"text".to_vec()),
            readers: [who.principal()].into(),
            provenance: Provenance::new("notes").unwrap(),
        };
        let (gone, kept) = (entry("gone"), entry("kept"));
        port.record(gone.clone());
        let revision = port.record(kept.clone());
        port.delete(who.workspace(), gone.source, gone.key);
        port.fault(who.workspace(), source("notes"), super::Fault::Lag);
        let read = ReadRequest {
            call: call(2, 100),
            binding: bound.id().clone(),
            source: kept.source,
            key: kept.key,
            expected: revision.clone(),
        };
        assert_eq!(
            port.read(&read).2,
            ReadAnswer::Content(Served {
                content: kept.content,
                revision,
                provenance: kept.provenance,
                freshness: Freshness::Behind(View::new("v2").unwrap())
            }),
            "the lag omits the delete, the third of three writes, and serves the second as behind"
        );
    }

    #[test]
    fn accept_names_the_call_and_the_binding_then_the_version_then_the_deadline() {
        let [identity, ..] = identities();
        let asked = request(identity, &[1, 2], &["notes"], &[Operation::Find]);
        let bound = binding(&asked, "b-7", 1).unwrap();
        let (own, other) = (call(5, 100), call(6, 100));
        let body = || {
            FindAnswer::Found(Found {
                hits: Vec::new(),
                more: false,
                covers: BTreeMap::new(),
            })
        };
        let reply = |named: bool, binding: &str, version: u32| {
            let request = if named { own.id } else { other.id };
            Reply::served(request, BindingId::new(binding).unwrap(), version, body())
        };
        let at = |now: u64| Timestamp::from_millis(now);
        for (named, spoken, in_time, expected) in [
            (true, true, true, Ok(body())),
            (true, true, false, Err(Dropped::Late)),
            (true, false, true, Err(Dropped::Version)),
            (true, false, false, Err(Dropped::Version)),
            (false, true, true, Err(Dropped::Mismatched)),
            (false, true, false, Err(Dropped::Mismatched)),
            (false, false, true, Err(Dropped::Mismatched)),
            (false, false, false, Err(Dropped::Mismatched)),
        ] {
            let now = at(if in_time { 100 } else { 101 });
            let version = if spoken { 1 } else { 2 };
            let row = (named, spoken, in_time);
            assert_eq!(
                reply(named, "b-7", version).accept(&own, now, &bound),
                expected,
                "RC-1 {row:?}"
            );
            let another = reply(true, "b-8", version).accept(&own, now, &bound);
            assert_eq!(another, Err(Dropped::Mismatched), "RC-1 row 8 {row:?}");
        }
        assert_eq!(
            reply(true, "b-7", 1).accept(&own, at(99), &bound),
            Ok(body()),
            "RC-1 row 1"
        );
        let kept = reply(true, "b-7", 1);
        assert_eq!(
            kept.clone().accept(&own, at(100), &bound),
            kept.accept(&own, at(100), &bound),
            "RC-1 row 7"
        );
        let refused = || BindAnswer::Refused(super::Refusal::Scope);
        assert_eq!(
            Reply::bind(own.id, refused()).accept(&own, at(100)),
            Ok(refused()),
            "RC-1 row 5"
        );
        assert_eq!(
            Reply::bind(own.id, refused()).accept(&own, at(101)),
            Err(Dropped::Late),
            "RC-1 row 5"
        );
        assert_eq!(
            Reply::bind(other.id, refused()).accept(&own, at(100)),
            Err(Dropped::Mismatched),
            "RC-1 row 5"
        );
        assert_eq!(
            Reply::bind(other.id, refused()).accept(&own, at(101)),
            Err(Dropped::Mismatched),
            "RC-1 row 5"
        );
    }

    #[test]
    fn a_binding_stands_within_the_request_that_asked_for_it() {
        let [identity, second, other] = identities();
        let asked = request(identity, &[1], &["s1", "s2"], &[Operation::Find]);
        let id = BindingId::new("b-7").unwrap();
        let handed = [source("s1"), source("s3")].into();
        let operations = [Operation::Find, Operation::Read].into();
        let end = Timestamp::from_millis(160);
        let made = Offer::new(&asked, id.clone(), 1, &handed, &operations, end).unwrap();
        let offered = made.clone();
        let made = asked.take(made).unwrap();
        assert_eq!(made.id(), &id, "RC-2 row 1");
        assert_eq!(
            (made.identity(), made.version(), made.ends()),
            (identity, 1, end),
            "RC-2 row 1"
        );
        assert_eq!(
            made.sources(),
            &BTreeSet::from([source("s1")]),
            "RC-2 row 3"
        );
        assert_eq!(
            made.operations(),
            &BTreeSet::from([Operation::Find]),
            "RC-2 row 3"
        );
        assert_eq!(
            Offer::new(&asked, id, 2, &handed, &operations, end),
            None,
            "RC-2 row 2"
        );
        assert_eq!(
            asked.take(offered.clone()),
            Some(made.clone()),
            "RC-2 row 5"
        );
        let later = BindRequest {
            call: call(2, 100),
            ..asked.clone()
        };
        assert_eq!(
            later.take(offered.clone()),
            None,
            "a binding of an earlier Bind"
        );
        for identity in [second, other] {
            assert_eq!(
                BindRequest {
                    identity,
                    ..asked.clone()
                }
                .take(offered.clone()),
                None,
                "RC-2 row 5"
            );
        }
        let at_two = request(identity, &[2], &["s1", "s2"], &[Operation::Find]);
        let under_two = offer(&at_two, "b-9", 2).unwrap();
        assert_eq!(
            BindRequest {
                call: at_two.call,
                ..asked.clone()
            }
            .take(under_two),
            None,
            "RC-2 row 5"
        );
        let wider = request(
            identity,
            &[1],
            &["s1", "s2"],
            &[Operation::Find, Operation::Read],
        );
        let granted = offer(&wider, "b-10", 1).unwrap();
        assert_eq!(
            asked.take(granted),
            None,
            "RC-2 row 5: an operation not asked"
        );
        let sources = request(identity, &[1], &["s1", "s2", "s3"], &[Operation::Find]);
        let granted = offer(&sources, "b-11", 1).unwrap();
        assert_eq!(asked.take(granted), None, "RC-2 row 5: a source not asked");
    }

    #[test]
    fn a_binding_states_the_version_it_was_made_at() {
        let asked = request(identities()[0], &[1, 2], &["notes"], &[Operation::Find]);
        for version in [1, 2] {
            let bound = binding(&asked, "b-7", version).unwrap();
            assert_eq!(bound.version(), version);
        }
    }

    macro_rules! bounds {
        ($($name:ident),+) => {$({
            let max = $name::MAX_LEN;
            assert_eq!($name::new(""), Err(TextError::Empty), stringify!($name));
            assert!($name::new(&"x".repeat(max)).is_ok(), stringify!($name));
            assert_eq!($name::new(&"x".repeat(max + 1)), Err(TextError::TooLong), stringify!($name));
            assert!($name::new(&"\u{e9}".repeat(max / 2)).is_ok(), stringify!($name));
            assert_eq!($name::new(&"\u{e9}".repeat(max / 2 + 1)), Err(TextError::TooLong), stringify!($name));
            let text = |text: &str| $name::new(text).unwrap();
            assert_ne!(text("Template"), text("template"), stringify!($name));
            assert_ne!(text("template "), text("template"), stringify!($name));
            assert_ne!(text("caf\u{e9}"), text("cafe\u{301}"), stringify!($name));
            assert_eq!(text("template"), text("template"), stringify!($name));
        })+};
    }

    #[test]
    fn each_text_holds_its_bound_in_bytes_and_compares_bytes() {
        bounds!(
            SourceName,
            MemoryKey,
            Revision,
            View,
            BindingId,
            SessionName,
            Provenance,
            Query,
            Statement
        );
        let maxima = [
            SourceName::MAX_LEN,
            MemoryKey::MAX_LEN,
            Revision::MAX_LEN,
            View::MAX_LEN,
        ];
        assert_eq!(maxima, [64, 512, 128, 128], "RC-7");
        let maxima = [
            BindingId::MAX_LEN,
            SessionName::MAX_LEN,
            Provenance::MAX_LEN,
            Query::MAX_LEN,
        ];
        assert_eq!(maxima, [128, 256, 1024, 4096], "RC-7");
        assert_eq!(Statement::MAX_LEN, 4096, "RC-7");
        assert_eq!(PAGE_BOUND, 64, "RC-7 row 3");
        assert_eq!(
            [0, 64, 65].map(|limit| PageLimit::new(limit).is_some()),
            [false, true, false],
            "RC-7 row 3"
        );
    }

    #[test]
    fn the_debug_texts_show_no_key_content_or_provenance() {
        let marker = "marker-q7x";
        let hex = marker
            .bytes()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>();
        let served = |text: &str| Served {
            content: Content::new(text.as_bytes().to_vec()),
            revision: Revision::new("r1").unwrap(),
            provenance: Provenance::new(marker).unwrap(),
            freshness: Freshness::Unstated,
        };
        let hit = Hit::Memory(
            source("notes"),
            MemoryKey::new(marker).unwrap(),
            Revision::new("r1").unwrap(),
        );
        let claim = ClaimId::mint(Timestamp::from_millis(1), 0x7a_7a7a).unwrap();
        let found = Found {
            hits: vec![hit, Hit::Record(Key::Claim(claim), 3)],
            more: false,
            covers: BTreeMap::from([(source("notes"), Cover::Part(Freshness::Unstated))]),
        };
        let own = call(1, 100);
        let read = ReadAnswer::Content(served(marker));
        let texts = [
            format!("{:?}", Content::new(marker.as_bytes().to_vec())),
            format!("{read:?}"),
            format!("{:?}", FindAnswer::Found(found.clone())),
            format!(
                "{:?}",
                Reply::served(own.id, BindingId::new("b-1").unwrap(), 1, read.clone())
            ),
            format!(
                "{:?}",
                Reply::served(
                    own.id,
                    BindingId::new("b-1").unwrap(),
                    1,
                    FindAnswer::Found(found)
                )
            ),
        ];
        for text in &texts {
            let claims = [claim.to_string(), format!("{claim:?}")];
            for held in [marker.to_owned(), hex.clone(), hex.to_uppercase()]
                .iter()
                .chain(&claims)
            {
                assert!(!text.contains(held.as_str()), "RC-9 row 1: {text}");
            }
        }
        let other = ReadAnswer::Content(served("another text"));
        let failed = std::panic::catch_unwind(|| assert_eq!(read, other)).unwrap_err();
        let message = failed.downcast_ref::<String>().cloned().unwrap_or_default();
        assert!(
            message.contains("Content(") && !message.contains(marker),
            "RC-9 row 2: {message}"
        );
    }

    #[test]
    fn each_debug_text_names_its_type_or_variant_and_the_fields_it_shows() {
        let (content, revision) = (Content::new(b"text".to_vec()), Revision::new("r1").unwrap());
        let claim = ClaimId::mint(Timestamp::from_millis(1), 1).unwrap();
        let memory = Hit::Memory(
            source("notes"),
            MemoryKey::new("style").unwrap(),
            revision.clone(),
        );
        let served = Served {
            content: content.clone(),
            revision,
            provenance: Provenance::new("notes").unwrap(),
            freshness: Freshness::Unstated,
        };
        let refused = BindAnswer::Refused(super::Refusal::Scope);
        let shown = [
            format!("{content:?}"),
            format!("{:?}", Hit::Record(Key::Claim(claim), 3)),
            format!("{memory:?}"),
            format!("{served:?}"),
            format!("{:?}", Reply::bind(call(1, 100).id, refused)),
        ];
        assert_eq!(
            shown,
            [
                "Content(4 bytes)",
                "Record(.., 3)",
                r#"Memory(SourceName("notes"), .., Revision("r1"))"#,
                r#"Served(Content(4 bytes), Revision("r1"), Unstated, ..)"#,
                "Reply(CorrelationId(1), ..)",
            ]
        );
    }

    #[test]
    fn the_requests_hold_their_named_fields_and_the_port_is_an_object() {
        let [identity, ..] = identities();
        let bind = request(identity, &[1], &["notes"], &[Operation::Find]);
        let BindRequest {
            call: _,
            identity: _,
            sources: _,
            operations: _,
            session: _,
            versions: _,
        } = bind.clone();
        let candidate = Candidate {
            key: Key::Claim(ClaimId::mint(Timestamp::from_millis(1), 1).unwrap()),
            version: 3,
            text: Statement::new("a statement").unwrap(),
        };
        let find = FindRequest {
            call: call(2, 100),
            binding: BindingId::new("b-1").unwrap(),
            query: Query::new("statement").unwrap(),
            sources: vec![source("notes")],
            candidates: vec![candidate],
            limit: PageLimit::new(4).unwrap(),
        };
        let FindRequest {
            call: _,
            binding: _,
            query: _,
            sources: _,
            candidates: _,
            limit: _,
        } = find.clone();
        let read = ReadRequest {
            call: call(3, 100),
            binding: BindingId::new("b-1").unwrap(),
            source: source("notes"),
            key: MemoryKey::new("style").unwrap(),
            expected: Revision::new("r1").unwrap(),
        };
        let ReadRequest {
            call: _,
            binding: _,
            source: _,
            key: _,
            expected: _,
        } = read.clone();
        fn shared<T: Send + Sync + ?Sized>(_: &T) {}
        let port: Arc<dyn Retrieval> = Arc::new(InMemoryRetrieval::default());
        shared(&port);
        assert_eq!(
            port.find(&find).accept(
                &find.call,
                Timestamp::from_millis(100),
                &binding(&bind, "b-1", 1).unwrap()
            ),
            Ok(FindAnswer::Ended)
        );
        let _ = port.bind(&bind);
        let _ = port.read(&read);
    }

    struct PlaybackPort;

    impl super::Factory for PlaybackPort {
        fn port(&self) -> &dyn Retrieval {
            self
        }

        fn now(&self) -> Timestamp {
            Timestamp::from_millis(1)
        }

        fn stage(&self, staging: &super::Staging) -> Result<Option<Revision>, super::Declined> {
            let super::Staging::Record(entry) = staging else {
                unreachable!()
            };
            let opaque = if entry.content.as_bytes() == b"replacement" {
                "0"
            } else {
                "unrecorded"
            };
            Ok(Some(Revision::new(opaque).unwrap()))
        }

        fn reset_after_decline(&self) {
            unreachable!()
        }
    }

    impl Retrieval for PlaybackPort {
        fn bind(&self, request: &BindRequest) -> Reply<BindAnswer> {
            let answer = if let Some(offer) = offer(request, "bound", 1) {
                BindAnswer::Bound(offer)
            } else {
                BindAnswer::Refused(super::Refusal::Version([0, 1].into()))
            };
            Reply::bind(request.call.id, answer)
        }

        fn find(&self, request: &FindRequest) -> Reply<FindAnswer> {
            let mut covers = BTreeMap::from([(source("notes"), Cover::Whole(Freshness::Unstated))]);
            if request.query.as_str() == "second" {
                covers.insert(source("extra"), Cover::Denied);
            }
            Reply::served(
                request.call.id,
                request.binding.clone(),
                1,
                FindAnswer::Found(Found {
                    hits: Vec::new(),
                    more: false,
                    covers,
                }),
            )
        }

        fn read(&self, _: &ReadRequest) -> Reply<ReadAnswer> {
            unreachable!()
        }
    }

    fn playback_set(steps: serde_json::Value) -> super::fixture::Set {
        let records = serde_json::from_str(include_str!(
            "../../../../fixtures/retrieval/v1/records.json"
        ))
        .unwrap();
        let file = serde_json::from_value(
            serde_json::json!({"format":1,"contract":1,"cases":[{"id":"case","steps":steps}]}),
        )
        .unwrap();
        super::fixture::Set {
            records,
            files: vec![("fixture".into(), file)],
        }
    }

    #[test]
    fn playback_keeps_the_case_bits_when_the_call_ordinal_reaches_bit_32() {
        let set = playback_set(serde_json::json!([{"id":"b"}]));
        let tokens = set.tokens();
        let mut play = super::Play::new(&PlaybackPort, &set, &tokens, BTreeSet::new(), 1, "case");
        play.calls = u128::from(u32::MAX - 1);
        let id = play.call(set.steps().next().unwrap()).id;
        let draw = u128::from_be_bytes(id.to_bytes());
        assert_eq!(draw, (1 << 32) | u128::from(u32::MAX));
    }

    #[test]
    #[should_panic(expected = "the playback's request ids hold no further call")]
    fn playback_uses_each_request_id_once_even_after_the_call_ordinal_reaches_bit_32() {
        let set = playback_set(serde_json::json!([{"id":"b"}]));
        let tokens = set.tokens();
        let mut play = super::Play::new(&PlaybackPort, &set, &tokens, BTreeSet::new(), 1, "case");
        play.calls = u128::from(u32::MAX);
        play.call(set.steps().next().unwrap());
    }

    #[test]
    fn playback_unrecorded_revision_differs_from_opaque_recorded_value() {
        let set = playback_set(serde_json::json!([]));
        let tokens = set.tokens();
        let play = super::Play::new(&PlaybackPort, &set, &tokens, BTreeSet::new(), 1, "case");
        let entry = &set.records.entries[0];
        let lookup = |label| {
            play.revision(
                play.workspace(&entry.workspace, "case"),
                &entry.source,
                &entry.key,
                label,
            )
        };
        assert_eq!(lookup(&entry.revision).as_str(), "unrecorded");
        assert_ne!(lookup("unrecorded"), lookup(&entry.revision));
        assert_eq!(lookup("unused").as_str(), "unused");
    }

    #[test]
    fn playback_unrecorded_revision_differs_from_a_replaced_labels_old_value() {
        let set = playback_set(serde_json::json!([]));
        let tokens = set.tokens();
        let mut play = super::Play::new(&PlaybackPort, &set, &tokens, BTreeSet::new(), 1, "case");
        let mut entry = set.records.entries[0].clone();
        entry.text = "replacement".into();
        play.stage(&super::fixture::Stage::Record(entry.clone()), "case");
        let lookup = |label| {
            play.revision(
                play.workspace(&entry.workspace, "case"),
                &entry.source,
                &entry.key,
                label,
            )
        };
        assert_eq!(lookup(&entry.revision).as_str(), "0");
        assert!(!["unrecorded", "0"].contains(&lookup("unrecorded").as_str()));
    }

    #[test]
    fn playback_literal_revision_reads_its_own_key_and_takes_a_free_decimal() {
        let set = playback_set(serde_json::json!([]));
        let tokens = set.tokens();
        let mut play = super::Play::new(&PlaybackPort, &set, &tokens, BTreeSet::new(), 1, "case");
        let mut entry = set.records.entries[0].clone();
        let workspace = play.workspace(&entry.workspace, "case");
        let fresh = MemoryKey::new("a-fresh-key").unwrap();
        let literal = play.revision(workspace, &entry.source, &fresh, "unrecorded");
        assert_eq!(literal.as_str(), "unrecorded");
        entry.key = fresh.clone();
        entry.text = "replacement".into();
        play.stage(&super::fixture::Stage::Record(entry.clone()), "case");
        let free = play.revision(workspace, &entry.source, &fresh, "0");
        assert_eq!(free.as_str(), "1");
    }

    #[test]
    fn playback_same_as_ignores_unasked_covers() {
        let set = playback_set(serde_json::json!([
            {"id":"b","bind":{"principal":"a-user-1","sources":["notes"],"operations":["find"],"versions":[1]},"expect":{"bound":{"sources":["notes"],"operations":["find"],"version":1}},"rule":"binding-states-the-request"},
            {"id":"f","under":"b","find":{"query":"first","sources":["notes"],"limit":1},"expect":{"found":{"among":[],"count":0,"more":false,"covers":{"notes":"whole"}}},"rule":"answer-follows-the-request"},
            {"id":"g","under":"b","find":{"query":"second","sources":["notes"],"limit":1},"expect":{"same_as":"f"},"rule":"answer-follows-the-request"},
            {"id":"h","under":"b","find":{"query":"first","sources":["notes"],"limit":1},"expect":{"same_as":"g"},"rule":"answer-follows-the-request"}
        ]));
        assert_eq!(super::conformance(&PlaybackPort, &set).calls.len(), 4);
    }

    #[test]
    #[should_panic(expected = "fixture case b")]
    fn playback_version_refusal_rejects_overlap_with_offered_versions() {
        let set = playback_set(serde_json::json!([
            {"id":"b","bind":{"principal":"a-user-1","sources":[],"operations":["find"],"versions":[0]},"expect":{"refused_version":{"accepts":[1]}},"rule":"refusal-states-its-cause"}
        ]));
        let _ = super::conformance(&PlaybackPort, &set);
    }
}
