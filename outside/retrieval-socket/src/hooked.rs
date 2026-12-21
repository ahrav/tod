//! `Hooked` runs a caller's hook ahead of a numbered Read and passes every call to the inner adapter.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use tod_core::ports::retrieval::{
    BindAnswer, BindRequest, FindAnswer, FindRequest, ReadAnswer, ReadRequest, Reply, Retrieval,
};

type Hook = Box<dyn FnOnce() + Send>;

pub struct Hooked {
    inner: Arc<dyn Retrieval>,
    reads: AtomicUsize,
    hooks: Mutex<BTreeMap<usize, Hook>>,
}

impl Hooked {
    pub fn new(inner: Arc<dyn Retrieval>) -> Self {
        Self {
            inner,
            reads: AtomicUsize::new(0),
            hooks: Mutex::default(),
        }
    }

    pub fn reads(&self) -> usize {
        self.reads.load(Ordering::SeqCst)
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
        self.inner.bind(request)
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
        self.inner.read(request)
    }
}
