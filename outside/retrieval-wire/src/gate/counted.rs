//! `Counted` wraps a record store handle so tests can inject hooks and measure reads and commits by phase.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Instant;

use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::ports::record_store::{
    CommitError, DueIndex, IndexEntry, PageLimit, PendingSummary, RecordKind, RecordStore,
    Transaction, Versioned,
};
use tod_core::records::{
    CorrelationId, DeliveryId, EventId, Key as RowKey, SourceId, TaskId, Timestamp,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Phase {
    #[default]
    Walk,
    Reread,
    Check,
    Expose,
    Judge,
    Lease,
}

impl Phase {
    pub const ALL: [Phase; 6] = [
        Phase::Walk,
        Phase::Reread,
        Phase::Check,
        Phase::Expose,
        Phase::Judge,
        Phase::Lease,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Phase::Walk => "the walk",
            Phase::Reread => "the reread",
            Phase::Check => "the checks of the identity and the home rule",
            Phase::Expose => "the put of exposed",
            Phase::Judge => "the judge",
            Phase::Lease => "the checks of the lease",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Tally {
    pub gate_reads: u64,
    pub gets: u64,
    pub pages: u64,
    pub commits: u64,
    pub refused: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Span {
    pub gets: u64,
    pub pages: u64,
    pub commits: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Cost {
    pub phase: Phase,
    pub by: [Tally; 6],
    /// `nanos[i]` sums the wall time of the inner store's calls in phase `i`, in nanoseconds.
    pub nanos: [Span; 6],
}

impl Cost {
    pub fn at(&mut self) -> &mut Tally {
        &mut self.by[self.phase as usize]
    }

    fn span(&mut self) -> &mut Span {
        &mut self.nanos[self.phase as usize]
    }

    pub fn spans_since(&self, earlier: &Cost) -> [Span; 6] {
        std::array::from_fn(|at| {
            let (now, then) = (self.nanos[at], earlier.nanos[at]);
            Span {
                gets: now.gets - then.gets,
                pages: now.pages - then.pages,
                commits: now.commits - then.commits,
            }
        })
    }

    pub fn since(&self, earlier: &Cost) -> [Tally; 6] {
        std::array::from_fn(|at| {
            let (now, then) = (self.by[at], earlier.by[at]);
            Tally {
                gate_reads: now.gate_reads - then.gate_reads,
                gets: now.gets - then.gets,
                pages: now.pages - then.pages,
                commits: now.commits - then.commits,
                refused: now.refused - then.refused,
            }
        })
    }
}

pub type GetHook = Box<dyn FnMut() + Send>;
pub type CommitHook = Box<dyn FnMut(&Transaction) + Send>;
pub type Refusal = Box<dyn Fn(&Transaction) -> Option<CommitError> + Send>;

#[derive(Default)]
pub struct Hooks {
    pub at_get: Option<(RowKey, GetHook)>,
    /// For a matching key, `after_get` runs after `self.inner.get(key)` returns and before the caller receives
    /// the result.
    pub after_get: Option<(RowKey, GetHook)>,
    pub failing_get: Option<RowKey>,
    pub before_commit: Option<CommitHook>,
    /// `after_commit` runs after `inner.commit` returns `Ok(())` and before `Counted::commit` returns.
    pub after_commit: Option<CommitHook>,
    pub refusing: Option<Refusal>,
    pub commits: Vec<Result<(), CommitError>>,
}

pub struct Counted {
    inner: Arc<dyn RecordStore>,
    cost: Arc<Mutex<Cost>>,
    hooks: Mutex<Hooks>,
    made: Instant,
    /// Each pair records nanoseconds since `made`: the first sample precedes `inner.now()` and the second
    /// follows its return.
    clock_nanos: Mutex<Vec<(u64, u64)>>,
}

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Counted {
    pub fn over(inner: Arc<dyn RecordStore>, cost: Arc<Mutex<Cost>>) -> Self {
        Counted {
            inner,
            cost,
            hooks: Mutex::default(),
            made: Instant::now(),
            clock_nanos: Mutex::default(),
        }
    }

    pub fn nanos(&self) -> u64 {
        u64::try_from(self.made.elapsed().as_nanos()).unwrap_or(u64::MAX)
    }

    pub fn clock_nanos(&self) -> Vec<(u64, u64)> {
        locked(&self.clock_nanos).clone()
    }

    pub fn hooks(&self) -> MutexGuard<'_, Hooks> {
        locked(&self.hooks)
    }

    fn count(&self, add: impl FnOnce(&mut Tally)) {
        add(locked(&self.cost).at());
    }

    fn timed<T>(&self, add: impl FnOnce(&mut Span, u64), act: impl FnOnce() -> T) -> T {
        let started = Instant::now();
        let done = act();
        let took = u64::try_from(started.elapsed().as_nanos()).unwrap_or(u64::MAX);
        add(locked(&self.cost).span(), took);
        done
    }

    fn run_at_get(&self, key: &RowKey) {
        let taken = self.hooks().at_get.take_if(|hook| hook.0 == *key);
        if let Some((key, mut hook)) = taken {
            hook();
            self.hooks().at_get = Some((key, hook));
        }
    }

    fn run_after_get(&self, key: &RowKey) {
        let taken = self.hooks().after_get.take_if(|hook| hook.0 == *key);
        if let Some((key, mut hook)) = taken {
            hook();
            self.hooks().after_get = Some((key, hook));
        }
    }
}

impl RecordStore for Counted {
    fn max_version(&self) -> u64 {
        self.inner.max_version()
    }

    fn now(&self) -> Result<Timestamp, PortError> {
        let started = self.nanos();
        let read = self.inner.now();
        let ended = self.nanos();
        locked(&self.clock_nanos).push((started, ended));
        read
    }

    fn get(&self, key: &RowKey) -> Result<Option<Versioned>, PortError> {
        self.count(|tally| tally.gets += 1);
        self.run_at_get(key);
        if self.hooks().failing_get.as_ref() == Some(key) {
            return Err(PortError::new(PortErrorKind::Unavailable, "a laid fault"));
        }
        let read = self.timed(|span, took| span.gets += took, || self.inner.get(key));
        self.run_after_get(key);
        read
    }

    fn scan(&self, kind: RecordKind) -> Result<Vec<Versioned>, PortError> {
        self.count(|tally| tally.pages += 1);
        self.inner.scan(kind)
    }

    fn event_by_delivery(&self, delivery: &DeliveryId) -> Result<Option<Versioned>, PortError> {
        self.inner.event_by_delivery(delivery)
    }

    fn pending_event_summary(&self, source: &SourceId) -> Result<PendingSummary, PortError> {
        self.inner.pending_event_summary(source)
    }

    fn pending_events_by_correlation(
        &self,
        correlation: CorrelationId,
        after: Option<EventId>,
        limit: PageLimit,
    ) -> Result<Vec<Versioned>, PortError> {
        self.inner
            .pending_events_by_correlation(correlation, after, limit)
    }

    fn open_waits_of_task(
        &self,
        task: TaskId,
        after: Option<CorrelationId>,
        limit: PageLimit,
    ) -> Result<Vec<Versioned>, PortError> {
        self.inner.open_waits_of_task(task, after, limit)
    }

    fn records_with(
        &self,
        entry: &IndexEntry,
        after: Option<&RowKey>,
        limit: PageLimit,
    ) -> Result<Vec<Versioned>, PortError> {
        self.count(|tally| tally.pages += 1);
        let page = || self.inner.records_with(entry, after, limit);
        self.timed(|span, took| span.pages += took, page)
    }

    fn records_due(
        &self,
        index: DueIndex,
        through: Timestamp,
        after: Option<&(Timestamp, RowKey)>,
        limit: PageLimit,
    ) -> Result<Vec<Versioned>, PortError> {
        self.inner.records_due(index, through, after, limit)
    }

    fn commit(&self, transaction: Transaction) -> Result<(), CommitError> {
        let hook = self.hooks().before_commit.take();
        if let Some(mut hook) = hook {
            hook(&transaction);
            self.hooks().before_commit = Some(hook);
        }
        let refused = {
            let hooks = self.hooks();
            hooks
                .refusing
                .as_ref()
                .and_then(|judge| judge(&transaction))
        };
        let kept = {
            let hooks = self.hooks();
            hooks.after_commit.is_some().then(|| transaction.clone())
        };
        let answer = match refused {
            Some(error) => Err(error),
            None => {
                let commit = || self.inner.commit(transaction);
                self.timed(|span, took| span.commits += took, commit)
            }
        };
        if let (Ok(()), Some(committed)) = (&answer, kept) {
            let hook = self.hooks().after_commit.take();
            if let Some(mut hook) = hook {
                hook(&committed);
                self.hooks().after_commit = Some(hook);
            }
        }
        self.count(|tally| match answer {
            Ok(()) => tally.commits += 1,
            Err(_) => tally.refused += 1,
        });
        self.hooks().commits.push(answer.clone());
        answer
    }
}
