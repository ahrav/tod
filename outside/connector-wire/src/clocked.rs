use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

use tod_core::ports::connector::{Answer, Connector, Read};

pub struct Clocked {
    inner: Arc<dyn Connector>,
    longest: AtomicU64,
}

impl Clocked {
    #[must_use]
    pub fn new(inner: Arc<dyn Connector>) -> Self {
        Self {
            inner,
            longest: AtomicU64::new(0),
        }
    }

    /// `taken` returns the longest `read` in microseconds since the previous `taken` and resets it to 0.
    #[must_use]
    pub fn taken(&self) -> u64 {
        self.longest.swap(0, Ordering::SeqCst)
    }
}

impl Connector for Clocked {
    fn read(&self, read: &Read) -> Answer {
        let began = Instant::now();
        let answer = self.inner.read(read);
        let micros = began.elapsed().as_micros() as u64;
        self.longest.fetch_max(micros, Ordering::SeqCst);
        answer
    }
}
