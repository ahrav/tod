use std::collections::{BTreeMap, BTreeSet};
use std::error::Error;
use std::fmt;
use std::fs::{self, File, OpenOptions, Permissions};
use std::io::{self, Read, Write};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use tod_core::port_error::PortErrorKind;
use tod_core::ports::clock::Clock;
use tod_core::records::{CompartmentId, SourceId, TaskId};
use tod_store_sqlite::HostClock;

use super::Stops;
use super::args::Region;
use super::layout::{DATA, HEALTH, Layout, TOD};
use super::stop::Stop;
use crate::operator::{LastWord, Process};
use crate::render::UNHELD;
use crate::stores::RECORDS;
use crate::triage::route;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reason {
    Stores,
    Spool,
    Sink,
    Connections,
    Listener,
    Gate,
}

impl Reason {
    #[must_use]
    pub const fn word(self) -> &'static str {
        match self {
            Self::Stores => "stores",
            Self::Spool => "spool",
            Self::Sink => "sink",
            Self::Connections => "connections",
            Self::Listener => "listener",
            Self::Gate => "gate",
        }
    }
}

/// `Refusal` displays `<word>: <entry>: <found>` on one line, escaping carriage returns and line feeds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
    reason: Reason,
    text: String,
}

impl Refusal {
    #[must_use]
    pub fn new(reason: Reason, entry: impl fmt::Display, found: impl fmt::Display) -> Self {
        let text = format!("{}: {entry}: {found}", reason.word());
        let text = if text.contains(['\r', '\n']) {
            text.replace('\r', "\\r").replace('\n', "\\n")
        } else {
            text
        };
        Self { reason, text }
    }

    #[must_use]
    pub const fn reason(&self) -> Reason {
        self.reason
    }
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.text)
    }
}

impl Error for Refusal {}

/// For `map_err`, `refused` produces a `Refusal` whose `found` text joins the error's text and the text of each
/// `source` behind it with `: `.
pub fn refused<E: Error>(reason: Reason, entry: impl fmt::Display) -> impl FnOnce(E) -> Refusal {
    move |error| {
        let mut found = error.to_string();
        let mut source = error.source();
        while let Some(cause) = source {
            found = format!("{found}: {cause}");
            source = cause.source();
        }
        Refusal::new(reason, entry, found)
    }
}

/// When used with `map_err`, `refused_at` builds the entry path only on `Err`.
pub fn refused_at<'a, E: Error>(
    reason: Reason,
    dir: &'a std::path::Path,
    part: &'a str,
) -> impl FnOnce(E) -> Refusal + 'a {
    move |error| refused(reason, dir.join(part).display())(error)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Starting,
    Healthy,
    Unhealthy(Reason),
}

impl Status {
    #[must_use]
    pub const fn word(self) -> &'static str {
        match self {
            Self::Starting => "starting",
            Self::Healthy => "healthy",
            Self::Unhealthy(_) => "unhealthy",
        }
    }
}

pub struct HealthFile {
    pub(super) layout: Layout,
    clock: Arc<dyn Clock>,
    /// `listing` calls `host` once for a document's `host_ms`, and its readings can fall. `new` sets it to read `clock`,
    /// and `wire::wire` sets it to `OsClock::sample` of that same clock, so an `at_ms` that `put` writes later stands at or
    /// above each `host_ms` before it.
    pub host: HostClock,
    started_at_ms: u64,
    region: Region,
    stops: Stops,
    last: Option<Status>,
    /// When `unheld` is true and `last` is `Some(Status::Healthy)`, the health document reports `degraded` with reason
    /// `UNHELD` when none of the reasons that `listing` takes ahead of `UNHELD` holds.
    pub(super) unheld: bool,
    /// The tasks that the loop's last `Kernel::undecoded` returned.
    pub(super) undecoded: BTreeSet<TaskId>,
    kept: Option<File>,
    staged: Option<io::Result<File>>,
    tried: Option<u8>,
    written: Option<u8>,
}

impl HealthFile {
    pub fn new(layout: &Layout, region: Region, clock: Arc<dyn Clock>, stops: Stops) -> Self {
        let started_at_ms = clock.now().as_millis();
        let host = Arc::clone(&clock);
        Self {
            layout: layout.clone(),
            clock,
            host: Arc::new(move || host.now()),
            started_at_ms,
            region,
            stops,
            last: None,
            unheld: false,
            undecoded: BTreeSet::new(),
            kept: None,
            staged: None,
            tried: None,
            written: None,
        }
    }

    pub fn stage(&mut self) {
        self.staged = None;
        let made = match fs::remove_file(self.layout.health_next()) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
            _ => OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(self.layout.health_next()),
        };
        let made = made.and_then(|file| {
            file.set_permissions(Permissions::from_mode(0o600))?;
            Ok(file)
        });
        self.staged = Some(made);
    }

    pub fn write(&mut self, status: Status) -> io::Result<()> {
        if self.last == Some(status) {
            return Ok(());
        }
        if !follows(self.last, status) {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        self.put(status, self.written, false)
    }

    pub fn walked(&mut self, done: u64, of: u64) {
        if self.last != Some(Status::Starting) || of == 0 {
            return;
        }
        let tenth = u8::try_from(u128::from(done) * 10 / u128::from(of)).map_or(10, |n| n.min(10));
        if self.tried.is_some_and(|tried| tenth <= tried) {
            return;
        }
        self.tried = Some(tenth);
        if self.put(Status::Starting, Some(tenth), true).is_ok() {
            self.written = Some(tenth);
        }
    }

    fn put(&mut self, status: Status, tenth: Option<u8>, progress: bool) -> io::Result<()> {
        self.layout.make()?;
        if self.kept.is_none() {
            self.kept = File::open(self.layout.tod()).ok();
        }
        let line = self.line(status, tenth, self.clock.now().as_millis());
        match fs::remove_file(self.layout.health_new()) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
            _ => {}
        }
        (self.stops)(Stop::Cleared);
        if !progress && let Some(written) = self.write_staged(status, &line) {
            return written;
        }
        drop(self.kept.take());
        let created = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(self.layout.health_new());
        let written = created.and_then(|mut file| {
            file.set_permissions(Permissions::from_mode(0o600))?;
            file.write_all(line.as_bytes())
        });
        self.kept = File::open(self.layout.tod()).ok();
        written.map_err(|error| match &self.staged {
            Some(Err(staging)) => io::Error::new(
                error.kind(),
                format!("{error}: no file was staged ahead of this write: {staging}"),
            ),
            _ => error,
        })?;
        if progress {
            return fs::rename(self.layout.health_new(), self.layout.health());
        }
        (self.stops)(Stop::Written(status));
        fs::rename(self.layout.health_new(), self.layout.health())?;
        self.last = Some(status);
        if status == Status::Starting {
            (self.stops)(Stop::Starting);
        }
        Ok(())
    }

    fn write_staged(&mut self, status: Status, line: &str) -> Option<io::Result<()>> {
        let Some(Ok(mut file)) = self.staged.take_if(|staged| staged.is_ok()) else {
            return None;
        };
        let linked = fs::hard_link(self.layout.health_next(), self.layout.health_new());
        let _ = fs::remove_file(self.layout.health_next());
        if let Err(error) = linked {
            return (error.kind() != io::ErrorKind::NotFound).then_some(Err(error));
        }
        if let Err(error) = names(&file, self.layout.health_new()) {
            let _ = fs::remove_file(self.layout.health_new());
            return Some(Err(error));
        }
        let mode = Permissions::from_mode(0o600);
        let reset = file.set_len(0).and_then(|()| file.set_permissions(mode));
        let written = reset.and_then(|()| file.write_all(line.as_bytes()));
        Some(written.and_then(|()| {
            (self.stops)(Stop::Written(status));
            fs::rename(self.layout.health_new(), self.layout.health())?;
            self.last = Some(status);
            drop(file);
            self.stage();
            Ok(())
        }))
    }

    fn line(&self, status: Status, tenth: Option<u8>, at_ms: u64) -> String {
        let reason =
            reason(status, tenth).map_or_else(|| "null".to_owned(), |text| format!("\"{text}\""));
        format!(
            "{{\"v\":1,\"status\":\"{}\",\"reason\":{reason},\"at_ms\":{at_ms},\"started_at_ms\":{},\"pid\":{},\"mode\":\"shadow\",\"region\":\"{}\"}}\n",
            status.word(),
            self.started_at_ms,
            std::process::id(),
            self.region.as_str(),
        )
    }
}

impl Drop for HealthFile {
    fn drop(&mut self) {
        if let Some(Ok(file)) = &self.staged
            && names(file, self.layout.health_next()).is_ok()
        {
            let _ = fs::remove_file(self.layout.health_next());
        }
    }
}

fn names(file: &File, name: &Path) -> io::Result<()> {
    use std::os::unix::fs::MetadataExt;
    let id = |found: fs::Metadata| (found.dev(), found.ino());
    let same = id(file.metadata()?) == id(fs::symlink_metadata(name)?);
    same.then_some(())
        .ok_or_else(|| io::Error::other("the staged name names another file"))
}

const fn follows(last: Option<Status>, next: Status) -> bool {
    match (last, next) {
        (None, Status::Starting)
        | (Some(Status::Starting | Status::Healthy), Status::Healthy | Status::Unhealthy(_))
        | (Some(Status::Unhealthy(_)), Status::Unhealthy(_)) => true,
        (None, Status::Healthy | Status::Unhealthy(_))
        | (Some(_), Status::Starting)
        | (Some(Status::Unhealthy(_)), Status::Healthy) => false,
    }
}

fn reason(status: Status, tenth: Option<u8>) -> Option<String> {
    match (status, tenth) {
        (Status::Starting, Some(tenth)) => Some(format!("spool-check-{tenth}-of-10")),
        (Status::Starting, None) | (Status::Healthy, _) => None,
        (Status::Unhealthy(reason), _) => Some(reason.word().to_owned()),
    }
}

/// `AHEAD_MS` stands between `run::IDLE`, the 5,000 ms of the loop's longest wait, and `setup::STALE_AFTER_MS`, the
/// 60,000 ms of a stale source.
const AHEAD_MS: u64 = 10_000;

/// `Shown::bytes` answers a document that reads `healthy`, `task_undecoded` or `UNHELD` as `pass_standing` once its post is
/// more than `STANDING_MS` old.
/// `serve/agent.rs` asserts that `STANDING_MS` is above a provider's call, the end of a run and one `run::IDLE` together.
pub(super) const STANDING_MS: u64 = 90_000;

const WORD_BYTES: u64 = 4_096;

#[derive(serde::Deserialize)]
struct Word {
    v: u8,
    status: String,
    #[serde(deserialize_with = "<Option<String> as serde::Deserialize>::deserialize")]
    reason: Option<String>,
    at_ms: u64,
    pid: u32,
}

#[must_use]
pub fn beside(data: &Path) -> Option<LastWord> {
    let data = fs::canonicalize(data).ok()?;
    if !data.ends_with(Path::new(TOD).join(DATA)) {
        return None;
    }
    let health = data.parent()?.join(HEALTH);
    if fs::symlink_metadata(&health).is_err_and(|error| error.kind() == io::ErrorKind::NotFound) {
        return None;
    }
    Some(last_word(&health).unwrap_or_default())
}

fn last_word(health: &Path) -> Option<LastWord> {
    let flags = super::setup::SINK_FLAGS?;
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(flags)
        .open(health)
        .ok()?;
    let found = file.metadata().ok()?;
    if !found.is_file() || found.len() > WORD_BYTES {
        return None;
    }
    let mut text = String::new();
    file.take(WORD_BYTES).read_to_string(&mut text).ok()?;
    let line = text
        .strip_suffix('\n')
        .filter(|line| !line.contains('\n') && line.trim_start().starts_with('{'))?;
    let word: Word = serde_json::from_str(line)
        .ok()
        .filter(|word: &Word| word.v == 1)?;
    Some(LastWord {
        status: Some(word.status),
        reason: word.reason,
        pid: Some(word.pid),
        process: process(word.pid),
        at_ms: Some(word.at_ms),
    })
}

fn process(pid: u32) -> Process {
    if !cfg!(target_os = "linux") {
        return Process::Unknown;
    }
    let table = Path::new("/proc/self/stat").exists();
    judge(fs::read(format!("/proc/{pid}/stat")), table)
}

fn judge(stat: io::Result<Vec<u8>>, table: bool) -> Process {
    match stat {
        Err(error) if error.kind() == io::ErrorKind::NotFound && table => Process::Gone,
        Err(_) => Process::Unknown,
        Ok(stat) => {
            let end = stat.iter().rposition(|&byte| byte == b')');
            let after = end.and_then(|end| stat.get(end + 1..));
            match after.and_then(|after| after.iter().find(|byte| !byte.is_ascii_whitespace())) {
                Some(b'Z' | b'X') => Process::Gone,
                Some(_) => Process::Live,
                None => Process::Unknown,
            }
        }
    }
}

/// The figures of one pass of the loop that the health document holds beside the file's members.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Figures {
    pub at_ms: Option<u64>,
    pub paused: Option<bool>,
    pub leases_held: u8,
    pub state: &'static str,
    pub accepted: Option<u64>,
    pub pending: Option<u64>,
    pub oldest_pending_age_ms: Option<u64>,
    pub append_failure_kind: Option<&'static str>,
    pub append_failure_age_ms: Option<u64>,
    pub unread: Option<u64>,
    pub pending_after_ms: Option<u64>,
    pub old_work: Option<bool>,
    pub refused_direct: u64,
    pub refused_verified: u64,
    pub passes: u64,
}

#[derive(serde::Serialize)]
struct Document<'a> {
    v: u8,
    status: &'a str,
    reason: Option<&'a str>,
    at_ms: Option<u64>,
    host_ms: u64,
    store_ahead_ms: Option<u64>,
    started_at_ms: u64,
    pid: u32,
    mode: &'a str,
    region: &'a str,
    paused: Option<bool>,
    leases_held: u8,
    passes: u64,
    sources: Vec<Source<'a>>,
    gate: Gate,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    projects: Vec<Project<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    undecoded: Option<Undecoded>,
}

#[derive(serde::Serialize)]
struct Undecoded {
    store: &'static str,
    count: usize,
    tasks: Vec<String>,
}

#[derive(serde::Serialize)]
struct Project<'a> {
    name: &'a str,
    #[serde(flatten)]
    source: Source<'a>,
}

#[derive(serde::Serialize)]
struct Source<'a> {
    source: &'a str,
    state: &'a str,
    accepted: Option<u64>,
    pending: Option<u64>,
    oldest_pending_age_ms: Option<u64>,
    append_failure_kind: Option<&'a str>,
    append_failure_age_ms: Option<u64>,
    unread: Option<u64>,
    pending_after_ms: Option<u64>,
    old_work: Option<bool>,
}

impl<'a> Source<'a> {
    fn of(source: &'a str, figures: &Figures) -> Self {
        Self {
            source,
            state: figures.state,
            accepted: figures.accepted,
            pending: figures.pending,
            oldest_pending_age_ms: figures.oldest_pending_age_ms,
            append_failure_kind: figures.append_failure_kind,
            append_failure_age_ms: figures.append_failure_age_ms,
            unread: figures.unread,
            pending_after_ms: figures.pending_after_ms,
            old_work: figures.old_work,
        }
    }
}

#[derive(serde::Serialize)]
struct Gate {
    refused_direct: u64,
    refused_verified: u64,
}

/// `HealthFile::document` produces the serialized JSON that `Shown` accepts. The second field is the document's
/// `store_ahead_ms` where it is above `AHEAD_MS`. The third field is a second encoding of a document that reads `healthy`,
/// `task_undecoded` or `UNHELD`: it reads `degraded` with the reason `pass_standing` and is equal in every other member.
pub struct HealthDocument(Arc<[u8]>, pub(super) Option<u64>, Option<Arc<[u8]>>);

impl HealthDocument {
    #[must_use]
    pub fn bytes(&self) -> &[u8] {
        &self.0
    }
}

impl HealthFile {
    /// `document` derives `status` and `reason` from `last`, `undecoded`, `unheld`, `written`, `host`, `figures.at_ms` and
    /// `figures.append_failure_kind`.
    #[must_use]
    pub fn document(&self, figures: &Figures) -> HealthDocument {
        self.listing(&[(route::Source::Held, *figures)], &[], &[]).0
    }

    /// When `last` is `Status::Healthy`, the document reads `degraded` with the first reason that holds:
    /// `source_refuses_posts` when a listed source or project has an `append_failure_kind`, `log_pass_held` when
    /// `pass_held` has an entry and a listed source or project has an `unread` other than `Some(0)`,
    /// `store_clock_unreadable` when `at_ms` of `sources[0]` is `None`, `store_clock_ahead` when that `at_ms` stands more
    /// than `AHEAD_MS` ahead of `host_ms`, `task_undecoded` when `undecoded` has an entry, `UNHELD` when `unheld` is true.
    /// In every other case it reports `last.unwrap_or(Status::Starting)` with the
    /// reason computed from that status and `written`. `listing` also returns `pass_held` when `last` is `Status::Healthy`
    /// and the condition of `log_pass_held` holds, whichever reason the document shows, and an empty slice otherwise.
    pub(super) fn listing<'a>(
        &self,
        sources: &[(route::Source, Figures)],
        projects: &[(&str, &SourceId, Figures)],
        pass_held: &'a [CompartmentId],
    ) -> (HealthDocument, &'a [CompartmentId]) {
        let (_, figures) = &sources[0];
        let status = self.last.unwrap_or(Status::Starting);
        let host_ms = (self.host)().as_millis();
        let store_ahead_ms = figures.at_ms.map(|at| at.saturating_sub(host_ms));
        let ahead = store_ahead_ms.filter(|ahead| *ahead > AHEAD_MS);
        let clock = match store_ahead_ms {
            None => Some("store_clock_unreadable"),
            Some(_) => ahead.map(|_| "store_clock_ahead"),
        };
        let undecoded = !self.undecoded.is_empty();
        let (word, reason) = match status {
            Status::Healthy if clock.is_some() => ("degraded", clock.map(str::to_owned)),
            Status::Healthy if undecoded => ("degraded", Some("task_undecoded".to_owned())),
            Status::Healthy if self.unheld => ("degraded", Some(UNHELD.to_owned())),
            _ => (status.word(), reason(status, self.written)),
        };
        let sample = self.undecoded.iter().take(2);
        let listed = sources.iter().map(|(_, figures)| figures);
        let mut listed = listed.chain(projects.iter().map(|(_, _, figures)| figures));
        let mut all = listed.clone();
        let refuses = status == Status::Healthy && all.any(|one| one.append_failure_kind.is_some());
        let degraded = status == Status::Healthy
            && !pass_held.is_empty()
            && listed.any(|figures| figures.unread != Some(0));
        let (word, reason, covered) = if degraded {
            ("degraded", Some("log_pass_held"), pass_held)
        } else {
            (word, reason.as_deref(), &pass_held[..0])
        };
        let refused = ("degraded", Some("source_refuses_posts"));
        let (word, reason) = if refuses { refused } else { (word, reason) };
        let mut document = Document {
            v: 1,
            status: word,
            reason,
            at_ms: figures.at_ms,
            host_ms,
            store_ahead_ms,
            started_at_ms: self.started_at_ms,
            pid: std::process::id(),
            mode: "shadow",
            region: self.region.as_str(),
            paused: figures.paused,
            leases_held: figures.leases_held,
            passes: figures.passes,
            sources: Vec::from_iter(
                sources
                    .iter()
                    .map(|(source, figures)| Source::of(source.name(), figures)),
            ),
            gate: Gate {
                refused_direct: figures.refused_direct,
                refused_verified: figures.refused_verified,
            },
            projects: Vec::from_iter(projects.iter().map(|(name, source, figures)| Project {
                name,
                source: Source::of(source.as_str(), figures),
            })),
            undecoded: undecoded.then(|| Undecoded {
                store: RECORDS,
                count: self.undecoded.len(),
                tasks: sample.map(TaskId::to_string).collect(),
            }),
        };
        let encoded = |document: &_| serde_json::to_vec(document).expect("the members encode");
        let own = encoded(&document).into();
        let stands = word == "healthy" || matches!(reason, Some("task_undecoded" | UNHELD));
        (document.status, document.reason) = ("degraded", Some("pass_standing"));
        let standing = stands.then(|| encoded(&document).into());
        (HealthDocument(own, ahead, standing), covered)
    }
}

#[derive(Clone)]
pub struct Shown {
    /// The last posted document, behind the reading of `clock` at its post.
    slot: Arc<std::sync::Mutex<(Instant, HealthDocument)>>,
    /// `show` and `bytes` read `clock` while they hold the guard of `slot`. `new` sets it to `Instant::now`, the process's
    /// monotonic clock.
    pub clock: Arc<dyn Fn() -> Instant + Send + Sync>,
    route: Arc<std::sync::Mutex<BTreeMap<SourceId, Route>>>,
    pub(super) routed: bool,
    appending: Arc<std::sync::Mutex<()>>,
}

#[derive(Debug, Clone, Copy, Default)]
struct Route {
    kind: Option<PortErrorKind>,
    since_ms: Option<u64>,
}

/// `Failure` pairs one source's `kind` with its `since_ms` timestamp, in that order.
pub type Failure = (Option<PortErrorKind>, Option<u64>);

impl Shown {
    #[must_use]
    pub fn new(first: HealthDocument) -> Self {
        Self {
            slot: Arc::new(std::sync::Mutex::new((Instant::now(), first))),
            clock: Arc::new(Instant::now),
            route: Arc::default(),
            routed: false,
            appending: Arc::default(),
        }
    }

    /// Both return values reflect the same route snapshot.
    #[must_use]
    pub fn failure(&self, source: &SourceId) -> Failure {
        let route = held(&self.route).get(source).copied().unwrap_or_default();
        (route.kind, route.since_ms)
    }

    pub(super) fn fail(&self, source: &SourceId, kind: Option<PortErrorKind>) {
        held(&self.route).entry(source.clone()).or_default().kind = kind;
    }

    /// `still` copies every route under one lock. The returned `Shown` shares `slot` and `appending` with `self` and owns
    /// the copied `route`, so a later `fail` on `self` leaves it unchanged.
    pub(super) fn still(&self) -> Self {
        let mut still = self.clone();
        still.route = Arc::new(std::sync::Mutex::new(held(&self.route).clone()));
        still
    }

    /// When `route.kind` is `Some`, `sample` preserves `route.since_ms` if set and assigns `at_ms` otherwise. When
    /// `route.kind` is `None`, `sample` clears `route.since_ms`.
    pub(super) fn sample(&self, source: &SourceId, at_ms: Option<u64>) -> Failure {
        let mut routes = held(&self.route);
        let route = routes.entry(source.clone()).or_default();
        route.since_ms = route.kind.and(route.since_ms.or(at_ms));
        (route.kind, route.since_ms)
    }

    /// `intake::answer` and `hand_over` each hold the guard of `appending` from `producer.append` through `shown.fail`, so
    /// the kinds that `fail` stores in `route` follow the order in which the appends end.
    pub(super) fn appending(&self) -> std::sync::MutexGuard<'_, ()> {
        held(&self.appending)
    }

    pub fn show(&self, document: HealthDocument) {
        let mut slot = self.slot();
        *slot = ((self.clock)(), document);
    }

    /// `bytes` returns the last posted document, or the third field of its `HealthDocument` where that is `Some` and the
    /// post is more than `STANDING_MS` old.
    #[must_use]
    pub fn bytes(&self) -> Arc<[u8]> {
        let slot = self.slot();
        let (posted, HealthDocument(own, _, standing)) = &*slot;
        let stands = (self.clock)().saturating_duration_since(*posted);
        let old = stands > Duration::from_millis(STANDING_MS);
        Arc::clone(standing.as_ref().filter(|_| old).unwrap_or(own))
    }

    fn slot(&self) -> std::sync::MutexGuard<'_, (Instant, HealthDocument)> {
        held(&self.slot)
    }
}

fn held<T>(value: &std::sync::Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    value
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use std::io;
    use std::path::Path;
    use std::sync::Arc;
    use std::time::Instant;

    use tod_core::ports::clock::InMemoryClock;
    use tod_core::records::{CompartmentId, ScopeId, SourceId, TaskId, Timestamp};

    use super::{Figures, HealthDocument, HealthFile, Reason, Shown, Status, judge};
    use crate::operator::Process;
    use crate::serve::args;
    use crate::serve::layout::Layout;
    use crate::triage::route;

    #[test]
    fn a_stat_entry_reads_its_state_behind_the_last_parenthesis() {
        let read = |stat: &[u8]| judge(Ok(stat.to_vec()), true);
        assert_eq!(read(b"42 (tod) S 1 42"), Process::Live);
        assert_eq!(read(b"42 (tod) R 1 42"), Process::Live);
        assert_eq!(read(b"42 (tod) Z 1 42"), Process::Gone);
        assert_eq!(read(b"42 (tod) X 1 42"), Process::Gone);
        assert_eq!(
            read(b"42 (a) Z b) S 1 42"),
            Process::Live,
            "a name that holds `) Z`"
        );
        assert_eq!(
            read(b"42 (\xff\xfe) Z 1 42"),
            Process::Gone,
            "a name outside UTF-8"
        );
        assert_eq!(
            read(b"42 (\xff) S 1 42"),
            Process::Live,
            "a name outside UTF-8"
        );
        assert_eq!(read(b"42 (tod)"), Process::Unknown, "no state");
        assert_eq!(read(b"42 (tod)  \n"), Process::Unknown, "a blank state");
        assert_eq!(read(b"42 tod S"), Process::Unknown, "no parenthesis");
    }

    #[test]
    fn an_absent_entry_is_gone_only_beside_a_readable_process_table() {
        let absent = || Err(io::ErrorKind::NotFound.into());
        assert_eq!(judge(absent(), true), Process::Gone);
        assert_eq!(judge(absent(), false), Process::Unknown, "no process table");
        let denied = || Err(io::ErrorKind::PermissionDenied.into());
        assert_eq!(judge(denied(), true), Process::Unknown);
        assert_eq!(judge(denied(), false), Process::Unknown);
    }

    /// A healthy file, and the figures of a source with one unread delivery.
    fn made() -> (HealthFile, Figures) {
        let words = "--mode shadow --port 1 --destination private --region r1".split(' ');
        let args = args::parse(words.map(Into::into)).expect("the words of a start");
        let layout = Layout::new(Path::new("/")).expect("a layout");
        let clock = Arc::new(InMemoryClock::new(Timestamp::from_millis(1)));
        let mut file = HealthFile::new(&layout, args.region().clone(), clock, Arc::new(|_| {}));
        file.last = Some(Status::Healthy);
        let read = Figures {
            at_ms: Some(1),
            paused: Some(false),
            leases_held: 0,
            state: "busy",
            accepted: Some(1),
            pending: Some(0),
            oldest_pending_age_ms: None,
            append_failure_kind: None,
            append_failure_age_ms: None,
            unread: Some(1),
            pending_after_ms: Some(5),
            old_work: Some(false),
            refused_direct: 0,
            refused_verified: 0,
            passes: 1,
        };
        (file, read)
    }

    #[test]
    fn a_held_pass_beside_an_unread_delivery_degrades_whatever_each_other_figure_reads() {
        let (file, read) = made();
        let scope = ScopeId::mint(Timestamp::from_millis(1), 1).expect("an id");
        let held = [CompartmentId::of(scope)];
        for figures in [
            read,
            Figures {
                at_ms: None,
                ..read
            },
            Figures {
                paused: Some(true),
                ..read
            },
            Figures {
                paused: None,
                ..read
            },
            Figures {
                append_failure_kind: Some("full"),
                ..read
            },
        ]
        .map(|row| [row.at_ms, Some(10_002), None].map(|at_ms| Figures { at_ms, ..row }))
        .concat()
        {
            let (document, told) = file.listing(&[(route::Source::Held, figures)], &[], &held);
            let text = String::from_utf8(document.bytes().to_vec()).expect("a text");
            let refused = figures.append_failure_kind;
            let reason = refused.map_or("log_pass_held", |_| "source_refuses_posts");
            let opening = &format!(r#"{{"v":1,"status":"degraded","reason":"{reason}","#);
            assert!(text.starts_with(opening), "{text}");
            assert_eq!(told, held, "{figures:?}");
        }
    }

    #[test]
    fn a_held_pass_degrades_a_healthy_document_beside_an_unread_delivery_alone() {
        let words = "--mode shadow --port 1 --destination private --region r1".split(' ');
        let args = args::parse(words.map(Into::into)).expect("the words of a start");
        let layout = Layout::new(Path::new("/")).expect("a layout");
        let clock = Arc::new(InMemoryClock::new(Timestamp::from_millis(1)));
        let mut file = HealthFile::new(&layout, args.region().clone(), clock, Arc::new(|_| {}));
        let figures = |unread| Figures {
            at_ms: Some(1),
            paused: Some(false),
            leases_held: 1,
            state: "stale",
            accepted: Some(2),
            pending: Some(3),
            oldest_pending_age_ms: Some(4),
            append_failure_kind: None,
            append_failure_age_ms: None,
            unread,
            pending_after_ms: Some(5),
            old_work: Some(true),
            refused_direct: 6,
            refused_verified: 7,
            passes: 8,
        };
        let project = SourceId::new("acme").expect("a source");
        let scopes = [1, 2].map(|draw| ScopeId::mint(Timestamp::from_millis(1), draw));
        let held = scopes.map(|scope| CompartmentId::of(scope.expect("an id")));
        let values = [None, Some(0), Some(1)];
        for status in [
            Status::Starting,
            Status::Healthy,
            Status::Unhealthy(Reason::Gate),
        ] {
            file.last = Some(status);
            for row in 0..27 {
                let counts = [row / 9, row / 3 % 3, row % 3].map(|at| values[at]);
                let [first, second, third] = counts.map(figures);
                let sources = [
                    (route::Source::Triage, first),
                    (route::Source::Held, second),
                ];
                let projects = [("acme", &project, third)];
                let landed = file.listing(&sources, &projects, &[]).0;
                let landed = String::from_utf8(landed.bytes().to_vec()).expect("a text");
                assert!(landed.contains(&format!(r#""status":"{}""#, status.word())));
                let (document, covered) = file.listing(&sources, &projects, &held);
                let text = String::from_utf8(document.bytes().to_vec()).expect("a text");
                let mut failed = sources;
                failed[0].1.append_failure_kind = Some("outcome_unknown");
                let (refused, told) = file.listing(&failed, &projects, &held);
                let word = r#""degraded","reason":"source_refuses_posts""#;
                let whole = landed.replace(r#""healthy","reason":null"#, word);
                let whole = whole.replacen(r#"kind":null"#, r#"kind":"outcome_unknown""#, 1);
                let refused = (refused.bytes(), told);
                assert_eq!(refused, (whole.as_bytes(), covered), "{counts:?}");
                if status != Status::Healthy || counts == [Some(0); 3] {
                    let plain = (landed, &held[..0]);
                    assert_eq!((text, covered), plain, "{status:?} {counts:?}");
                    continue;
                }
                let ahead = r#"{"v":1,"status":"healthy","reason":null,"#;
                let rest = landed.strip_prefix(ahead).expect("the landed opening");
                let opening = r#"{"v":1,"status":"degraded","reason":"log_pass_held","#;
                let degraded = (format!("{opening}{rest}"), &held[..]);
                assert_eq!((text, covered), degraded, "{counts:?}");
            }
        }
    }

    #[test]
    fn an_undecoded_task_is_told_behind_a_held_pass_and_ahead_of_an_unheld_operation() {
        let (mut file, mut figures) = made();
        let at = Timestamp::from_millis(1);
        let passes = [CompartmentId::of(ScopeId::mint(at, 1).expect("an id"))];
        let tasks = [1, 2, 3].map(|draw| TaskId::mint(at, draw).expect("an id"));
        file.unheld = true;
        let gate = Status::Unhealthy(Reason::Gate);
        let (level, ahead) = (Some(10_001), Some(10_002));
        for (last, count, held, at_ms, reason) in [
            (Status::Healthy, 3, &passes[..], None, "log_pass_held"),
            (Status::Healthy, 3, &passes, ahead, "log_pass_held"),
            (Status::Healthy, 2, &passes, level, "source_refuses_posts"),
            (Status::Healthy, 1, &[], None, "store_clock_unreadable"),
            (Status::Healthy, 1, &[], ahead, "store_clock_ahead"),
            (Status::Healthy, 1, &[], level, "task_undecoded"),
            (Status::Healthy, 0, &[], level, "operations_unheld"),
            (gate, 2, &passes, None, "gate"),
            (gate, 2, &passes, ahead, "gate"),
            (Status::Starting, 1, &[], ahead, ""),
        ] {
            file.last = Some(last);
            file.undecoded = tasks[..count].iter().copied().collect();
            figures.append_failure_kind = (reason == "source_refuses_posts").then_some("refused");
            let other = if at_ms == level { ahead } else { level };
            let [first, later] = [at_ms, other].map(|at_ms| Figures { at_ms, ..figures });
            let listed = [(route::Source::Triage, first), (route::Source::Held, later)];
            let (HealthDocument(own, _, standing), _) = file.listing(&listed, &[], held);
            let document: serde_json::Value = serde_json::from_slice(&own).expect("a document");
            let word = [last.word(), "degraded"][usize::from(last == Status::Healthy)];
            assert_eq!(document["status"], word);
            let shown = (!reason.is_empty()).then_some(reason);
            let read = serde_json::json!([document["reason"], document["at_ms"]]);
            assert_eq!(read, serde_json::json!([shown, at_ms]));
            let first = Vec::from_iter(tasks[..count].iter().take(2).map(TaskId::to_string));
            let member = serde_json::json!({ "store": "records", "count": count, "tasks": first });
            let member = (count > 0).then_some(&member);
            assert_eq!(document.get("undecoded"), member, "{reason}");
            let mut past = document;
            past["reason"] = "pass_standing".into();
            let past = matches!(reason, "task_undecoded" | "operations_unheld").then_some(past);
            let standing = standing.map(|own| serde_json::from_slice(&own).expect("a document"));
            assert_eq!(standing, past, "{reason} past the bound of its post");
        }
    }

    #[test]
    fn a_post_and_a_read_take_their_moment_under_the_lock_and_a_read_copies_no_byte() {
        let (file, read) = made();
        let mut shown = Shown::new(file.document(&read));
        let slot = Arc::clone(&shown.slot);
        shown.clock = Arc::new(move || {
            assert!(slot.try_lock().is_err(), "the slot is locked");
            Instant::now()
        });
        shown.show(file.document(&read));
        assert!(Arc::ptr_eq(&shown.bytes(), &shown.bytes()));
    }

    #[test]
    fn an_unheld_operation_degrades_the_document_of_a_healthy_file_alone() {
        let args = "--mode shadow --port 8443 --destination private --region r1";
        let args = crate::serve::args::parse(args.split(' ').map(Into::into));
        let args = args.unwrap_or_else(|_| panic!("the words of a start"));
        let layout = crate::serve::layout::Layout::new(std::path::Path::new("/")).unwrap();
        let at = tod_core::records::Timestamp::from_millis(1);
        let clock = std::sync::Arc::new(tod_core::ports::clock::InMemoryClock::new(at));
        let stops = std::sync::Arc::new(|_: crate::serve::stop::Stop<'_>| {});
        let mut file = HealthFile::new(&layout, args.region().clone(), clock, stops);
        let figures = Figures {
            at_ms: Some(1),
            paused: Some(false),
            leases_held: 0,
            state: "busy",
            accepted: Some(1),
            pending: Some(1),
            oldest_pending_age_ms: Some(1),
            append_failure_kind: None,
            append_failure_age_ms: None,
            unread: Some(0),
            pending_after_ms: Some(1),
            old_work: Some(false),
            refused_direct: 0,
            refused_verified: 0,
            passes: 1,
        };
        let healthy = "\"status\":\"healthy\",\"reason\":null,";
        let degraded = "\"status\":\"degraded\",\"reason\":\"operations_unheld\",";
        let unhealthy = Status::Unhealthy(Reason::Stores);
        let written = [Status::Starting, Status::Healthy, unhealthy].map(Some);
        for last in [None].into_iter().chain(written) {
            (file.last, file.unheld) = (last, false);
            let sound = String::from_utf8(file.document(&figures).0.to_vec()).unwrap();
            file.unheld = true;
            let unheld = String::from_utf8(file.document(&figures).0.to_vec()).unwrap();
            assert_eq!(unheld.contains(degraded), last == Some(Status::Healthy));
            assert_eq!(unheld, sound.replace(healthy, degraded), "{last:?}");
            let mut figures = figures;
            figures.append_failure_kind = Some("unavailable");
            let sound = unheld.replace("operations_unheld", "source_refuses_posts");
            let sound = sound.replace(r#"kind":null"#, r#"kind":"unavailable""#);
            for unheld in [true, false] {
                file.unheld = unheld;
                let refused = String::from_utf8(file.document(&figures).0.to_vec()).unwrap();
                assert_eq!(refused, sound, "{last:?} {unheld}");
            }
        }
        let line = file.line(Status::Healthy, None, 1);
        assert!(line.contains(healthy), "the file's word: {line}");
    }
}
