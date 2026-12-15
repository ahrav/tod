//! `Counted` wraps a worker's blob store so tests can observe `get` and `put` attempts.
//! `BlobLog` records each `put` and `get` before forwarding the call.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::ports::blob_store::BlobStore;
use tod_core::ports::wiring::Ports;
use tod_core::records::{CompartmentId, ContentHash};

use super::rig::{Hook, Rig, locked};

/// A blob store that counts its `get` calls and keeps the compartment of each `put` in order. Each queued
/// fault makes one `get` return early, leaving hooks pending. After `inner.get` returns `Ok` or `Err`,
/// `get` runs the most recently queued hook, if any.
pub struct Counted {
    inner: Arc<dyn BlobStore>,
    pub gets: AtomicUsize,
    pub puts: Mutex<Vec<CompartmentId>>,
    pub faults: Mutex<Vec<PortErrorKind>>,
    hooks: Mutex<Vec<Hook>>,
    pub hooks_ran: AtomicUsize,
}

impl Counted {
    /// The returned `Arc` shares the counters, faults, and hooks used by `ports.blob_store`.
    pub fn under(ports: &mut Ports) -> Arc<Self> {
        let blobs = Arc::new(Self {
            inner: ports.blob_store.clone(),
            gets: AtomicUsize::new(0),
            puts: Mutex::default(),
            faults: Mutex::default(),
            hooks: Mutex::default(),
            hooks_ran: AtomicUsize::new(0),
        });
        ports.blob_store = blobs.clone();
        blobs
    }

    pub fn puts_since(&self, from: usize) -> Vec<CompartmentId> {
        locked(&self.puts)[from..].to_vec()
    }

    pub fn on_get(&self, hook: impl FnOnce() + Send + 'static) {
        locked(&self.hooks).push(Box::new(hook));
    }
}

impl BlobStore for Counted {
    fn put(&self, compartment: CompartmentId, bytes: &[u8]) -> Result<ContentHash, PortError> {
        locked(&self.puts).push(compartment);
        self.inner.put(compartment, bytes)
    }

    fn get(
        &self,
        compartment: CompartmentId,
        hash: &ContentHash,
    ) -> Result<Option<Vec<u8>>, PortError> {
        self.gets.fetch_add(1, Ordering::SeqCst);
        if let Some(kind) = locked(&self.faults).pop() {
            return Err(PortError::new(kind, "a queued read failure"));
        }
        let bytes = self.inner.get(compartment, hash);
        let hook = locked(&self.hooks).pop();
        if let Some(hook) = hook {
            hook();
            self.hooks_ran.fetch_add(1, Ordering::SeqCst);
        }
        bytes
    }
}

pub struct BlobLog {
    inner: Arc<dyn BlobStore>,
    pub gets: Mutex<Vec<(CompartmentId, ContentHash)>>,
    pub puts: Mutex<Vec<(CompartmentId, Vec<u8>)>>,
}

impl BlobLog {
    /// Each `over` call creates a separate log for the rig's shared blob store.
    pub fn over(rig: &Rig) -> Arc<Self> {
        Self::wrapping(rig.ports.ports().blob_store)
    }

    pub fn wrapping(inner: Arc<dyn BlobStore>) -> Arc<Self> {
        Arc::new(Self {
            inner,
            gets: Mutex::default(),
            puts: Mutex::default(),
        })
    }

    /// `stored` returns a snapshot of `put` attempts in log insertion order, including attempts that fail.
    pub fn stored(&self) -> Vec<(CompartmentId, Vec<u8>)> {
        locked(&self.puts).clone()
    }
}

impl BlobStore for BlobLog {
    fn put(&self, compartment: CompartmentId, bytes: &[u8]) -> Result<ContentHash, PortError> {
        locked(&self.puts).push((compartment, bytes.to_vec()));
        self.inner.put(compartment, bytes)
    }

    fn get(
        &self,
        compartment: CompartmentId,
        hash: &ContentHash,
    ) -> Result<Option<Vec<u8>>, PortError> {
        locked(&self.gets).push((compartment, *hash));
        self.inner.get(compartment, hash)
    }
}
