//! `Hooked` runs a caller's hook ahead of a numbered Read and passes every call to the inner adapter.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use tod_core::ports::retrieval::{
    BindAnswer, BindRequest, Binding, FindAnswer, FindRequest, Freshness, ReadAnswer, ReadRequest,
    Reply, Retrieval,
};
use tod_core::records::Timestamp;

type Hook = Box<dyn FnOnce() + Send>;

pub struct Hooked {
    inner: Arc<dyn Retrieval>,
    reads: AtomicUsize,
    hooks: Mutex<BTreeMap<usize, Hook>>,
    bound: Mutex<Option<Binding>>,
    met: Mutex<Vec<&'static str>>,
    keys: Mutex<Vec<String>>,
}

fn outcome(request: &ReadRequest, answer: ReadAnswer) -> &'static str {
    match answer {
        ReadAnswer::Content(served) if served.revision != request.expected => "another revision",
        ReadAnswer::Content(served) => match served.freshness {
            Freshness::Behind(_) => "content behind",
            Freshness::Current(_) | Freshness::Unstated => "content",
        },
        ReadAnswer::Changed(_) => "changed",
        ReadAnswer::Missing => "missing",
        ReadAnswer::Denied => "denied",
        ReadAnswer::Unavailable => "unavailable",
        ReadAnswer::Ended => "ended",
        ReadAnswer::Rejected => "rejected",
    }
}

impl Hooked {
    pub fn new(inner: Arc<dyn Retrieval>) -> Self {
        Self {
            inner,
            reads: AtomicUsize::new(0),
            hooks: Mutex::default(),
            bound: Mutex::default(),
            met: Mutex::default(),
            keys: Mutex::default(),
        }
    }

    pub fn reads(&self) -> usize {
        self.reads.load(Ordering::SeqCst)
    }

    /// `met` drains Read outcomes recorded since the previous drain, in the order `Hooked` recorded them.
    pub fn met(&self) -> Vec<&'static str> {
        let mut met = self.met.lock().unwrap_or_else(PoisonError::into_inner);
        std::mem::take(&mut *met)
    }

    /// `keys` drains one `source:key=outcome` word for each Read recorded since the previous drain, in Read order.
    pub fn keys(&self) -> Vec<String> {
        let mut keys = self.keys.lock().unwrap_or_else(PoisonError::into_inner);
        std::mem::take(&mut *keys)
    }

    pub fn cancel(&self) {
        let mut hooks = self.hooks.lock().unwrap_or_else(PoisonError::into_inner);
        hooks.clear();
    }

    /// `ahead` measures `read` from the counter at registration. An offset of 0 targets the next call to
    /// increment the counter.
    pub fn ahead(&self, read: usize, hook: impl FnOnce() + Send + 'static) {
        let mut hooks = self.hooks.lock().unwrap_or_else(PoisonError::into_inner);
        hooks.insert(self.reads() + read, Box::new(hook));
    }
}

impl Retrieval for Hooked {
    fn bind(&self, request: &BindRequest) -> Reply<BindAnswer> {
        let reply = self.inner.bind(request);
        let seen = reply
            .clone()
            .accept(&request.call, Timestamp::from_millis(0));
        let bound = match seen {
            Ok(BindAnswer::Bound(offer)) => request.take(offer),
            Ok(BindAnswer::Refused(_)) | Err(_) => None,
        };
        *self.bound.lock().unwrap_or_else(PoisonError::into_inner) = bound;
        reply
    }

    fn find(&self, request: &FindRequest) -> Reply<FindAnswer> {
        self.inner.find(request)
    }

    fn read(&self, request: &ReadRequest) -> Reply<ReadAnswer> {
        let place = self.reads.fetch_add(1, Ordering::SeqCst);
        let hook = {
            let mut hooks = self.hooks.lock().unwrap_or_else(PoisonError::into_inner);
            hooks.remove(&place)
        };
        if let Some(hook) = hook {
            hook();
        }
        let reply = self.inner.read(request);
        let bound = self.bound.lock().unwrap_or_else(PoisonError::into_inner);
        let word = match bound.as_ref() {
            None => "no binding",
            Some(binding) => {
                let seen = reply.clone();
                match seen.accept(&request.call, Timestamp::from_millis(0), binding) {
                    Ok(answer) => outcome(request, answer),
                    Err(_) => "not this call's",
                }
            }
        };
        drop(bound);
        let mut met = self.met.lock().unwrap_or_else(PoisonError::into_inner);
        met.push(word);
        drop(met);
        let named = format!(
            "{}:{}={word}",
            request.source.as_str(),
            request.key.as_str()
        );
        let mut keys = self.keys.lock().unwrap_or_else(PoisonError::into_inner);
        keys.push(named);
        drop(keys);
        reply
    }
}
