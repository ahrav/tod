//! `Bounded` runs each inner read on its own thread. By default, a call returns `Unavailable` when its bound
//! expires on the host's clock or on the process's monotonic timer.

use std::collections::BTreeSet;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use tod_core::ports::connector::{Answer, Connector, Freshness, Read};
use tod_core::records::Timestamp;
use tod_core::retention::Content;

/// A clock reading in milliseconds.
pub type Reading = Arc<dyn Fn() -> u64 + Send + Sync>;

const SLICE: Duration = Duration::from_millis(10);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Form {
    /// `AThreadARead` allows inner reads from different calls to run concurrently.
    AThreadARead,
    /// `InTurn` runs one inner read at a time.
    InTurn,
    /// `InTurnAResource` runs one inner read at a time for each resource.
    InTurnAResource,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Slip {
    HandsOnALateAnswer,
    BoundReadsAsEmpty,
    BoundReadsAsDenied,
}

#[derive(Default)]
struct Slot {
    answer: Option<Answer>,
    abandoned: bool,
}

#[derive(Default)]
struct Tally {
    started: AtomicU64,
    standing: AtomicU64,
    late: AtomicU64,
    busy: Mutex<BTreeSet<String>>,
    freed: Condvar,
    stash: Mutex<Vec<Answer>>,
}

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

pub struct Bounded {
    inner: Arc<dyn Connector>,
    host: Reading,
    observes: Reading,
    bound: Duration,
    form: Form,
    slip: Option<Slip>,
    cap: usize,
    tally: Arc<Tally>,
    past: Mutex<Vec<u64>>,
}

struct Until {
    host: u64,
    timer: Instant,
}

impl Bounded {
    #[must_use]
    pub fn new(
        inner: Arc<dyn Connector>,
        host: Reading,
        observes: Reading,
        bound: Duration,
        form: Form,
    ) -> Self {
        Self {
            inner,
            host,
            observes,
            bound,
            form,
            slip: None,
            cap: usize::MAX,
            tally: Arc::default(),
            past: Mutex::default(),
        }
    }

    #[must_use]
    pub fn capped(mut self, cap: usize) -> Self {
        self.cap = cap;
        self
    }

    #[must_use]
    pub fn slipping(mut self, slip: Slip) -> Self {
        self.slip = Some(slip);
        self
    }

    /// `threads` returns the count of threads started, of inner reads still running, and of answers that arrived
    /// after their call returned at its bound.
    #[must_use]
    pub fn threads(&self) -> (u64, u64, u64) {
        let read = |count: &AtomicU64| count.load(Ordering::SeqCst);
        let tally = &self.tally;
        (
            read(&tally.started),
            read(&tally.standing),
            read(&tally.late),
        )
    }

    /// `past` drains the recorded overruns in microseconds.
    #[must_use]
    pub fn past(&self) -> Vec<u64> {
        std::mem::take(&mut *locked(&self.past))
    }

    fn left(&self, until: &Until) -> Option<Duration> {
        let host = Duration::from_millis(until.host.saturating_sub((self.host)()));
        let timer = until.timer.saturating_duration_since(Instant::now());
        let left = host.min(timer);
        (!left.is_zero()).then_some(left.min(SLICE))
    }

    fn key(&self, read: &Read) -> Option<String> {
        match self.form {
            Form::AThreadARead => None,
            Form::InTurn => Some(String::new()),
            Form::InTurnAResource => Some(read.resource.as_str().to_owned()),
        }
    }

    fn turn(&self, key: Option<&String>, until: &Until) -> bool {
        let Some(key) = key else {
            return true;
        };
        let mut busy = locked(&self.tally.busy);
        while busy.contains(key) || busy.len() >= self.cap {
            let Some(left) = self.left(until) else {
                return false;
            };
            let waited = self.tally.freed.wait_timeout(busy, left);
            busy = waited.unwrap_or_else(PoisonError::into_inner).0;
        }
        busy.insert(key.clone());
        true
    }

    fn start(&self, read: &Read, key: Option<String>) -> Arc<(Mutex<Slot>, Condvar)> {
        let slot = Arc::new((Mutex::new(Slot::default()), Condvar::new()));
        let (inner, tally, read) = (self.inner.clone(), self.tally.clone(), read.clone());
        let filled = slot.clone();
        let keeps = self.slip == Some(Slip::HandsOnALateAnswer);
        tally.started.fetch_add(1, Ordering::SeqCst);
        tally.standing.fetch_add(1, Ordering::SeqCst);
        std::thread::spawn(move || {
            let answer = inner.read(&read);
            let mut slot = locked(&filled.0);
            if slot.abandoned {
                tally.late.fetch_add(1, Ordering::SeqCst);
                if keeps {
                    locked(&tally.stash).push(answer);
                }
            } else {
                slot.answer = Some(answer);
                filled.1.notify_all();
            }
            drop(slot);
            if let Some(key) = key {
                locked(&tally.busy).remove(&key);
                tally.freed.notify_all();
            }
            tally.standing.fetch_sub(1, Ordering::SeqCst);
        });
        slot
    }

    fn awaited(&self, slot: &(Mutex<Slot>, Condvar), until: &Until) -> Option<Answer> {
        let mut held = locked(&slot.0);
        loop {
            if let Some(answer) = held.answer.take() {
                return Some(answer);
            }
            let Some(left) = self.left(until) else {
                held.abandoned = true;
                return None;
            };
            let waited = slot.1.wait_timeout(held, left);
            held = waited.unwrap_or_else(PoisonError::into_inner).0;
        }
    }

    fn at_the_bound(&self, read: &Read, observed: Timestamp) -> Answer {
        let reference = read.resource.clone();
        match self.slip {
            Some(Slip::BoundReadsAsEmpty) => Answer::whole(
                reference,
                observed,
                Freshness::Unstated,
                read.window,
                None,
                Content::new(Vec::new()),
            ),
            Some(Slip::BoundReadsAsDenied) => Answer::denied(reference, observed),
            Some(Slip::HandsOnALateAnswer) | None => Answer::unavailable(reference, observed),
        }
    }
}

impl Connector for Bounded {
    fn read(&self, read: &Read) -> Answer {
        let began = Instant::now();
        let until = Until {
            host: (self.host)().saturating_add(self.bound.as_millis() as u64),
            timer: began + self.bound,
        };
        let observed = Timestamp::from_millis((self.observes)());
        if self.slip == Some(Slip::HandsOnALateAnswer)
            && let Some(late) = locked(&self.tally.stash).pop()
        {
            return late;
        }
        let key = self.key(read);
        let answer = self
            .turn(key.as_ref(), &until)
            .then(|| self.start(read, key))
            .and_then(|slot| self.awaited(&slot, &until));
        answer.unwrap_or_else(|| {
            let over = began.elapsed().saturating_sub(self.bound);
            locked(&self.past).push(over.as_micros() as u64);
            self.at_the_bound(read, observed)
        })
    }
}
