//! `Timed` tracks two per-thread maxima: call duration and time spent in a call after its deadline.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::ThreadId;
use std::time::{SystemTime, UNIX_EPOCH};

use tod_core::ports::retrieval::{
    BindAnswer, BindRequest, Call, FindAnswer, FindRequest, ReadAnswer, ReadRequest, Reply,
    Retrieval,
};

pub struct Timed {
    inner: Arc<dyn Retrieval>,
    seen: Mutex<HashMap<ThreadId, (u64, u64)>>,
}

fn micros() -> u64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    since.map_or(0, |since| since.as_micros() as u64)
}

impl Timed {
    pub fn new(inner: Arc<dyn Retrieval>) -> Self {
        Self {
            inner,
            seen: Mutex::default(),
        }
    }

    fn noted<T>(&self, call: Call, reply: impl FnOnce() -> T) -> T {
        let began = micros();
        let reply = reply();
        let ended = micros();
        let from = began.max(call.deadline.as_millis().saturating_mul(1_000));
        let (took, past) = (ended.saturating_sub(began), ended.saturating_sub(from));
        let mut seen = self.seen.lock().unwrap_or_else(PoisonError::into_inner);
        let greatest = seen.entry(std::thread::current().id()).or_default();
        *greatest = (greatest.0.max(took), greatest.1.max(past));
        reply
    }

    /// `taken` removes the calling thread's entry and returns both maxima in microseconds.
    pub fn taken(&self) -> (u64, u64) {
        let mut seen = self.seen.lock().unwrap_or_else(PoisonError::into_inner);
        seen.remove(&std::thread::current().id())
            .unwrap_or_default()
    }
}

impl Retrieval for Timed {
    fn bind(&self, request: &BindRequest) -> Reply<BindAnswer> {
        self.noted(request.call, || self.inner.bind(request))
    }

    fn find(&self, request: &FindRequest) -> Reply<FindAnswer> {
        self.noted(request.call, || self.inner.find(request))
    }

    fn read(&self, request: &ReadRequest) -> Reply<ReadAnswer> {
        self.noted(request.call, || self.inner.read(request))
    }
}
