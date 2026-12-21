//! `Watched` runs each inner `Retrieval` call on a separate thread and limits the wait to the time remaining before
//! the deadline on the host's clock reading, plus a margin.

use std::sync::{Arc, mpsc};
use std::time::Duration;

use tod_core::ports::retrieval::{
    BindAnswer, BindRequest, Call, FindAnswer, FindRequest, ReadAnswer, ReadRequest, Refusal,
    Reply, Retrieval, VERSION,
};

use crate::link::Reading;

pub struct Watched {
    inner: Arc<dyn Retrieval>,
    clock: Reading,
    margin: Duration,
}

impl Watched {
    pub fn new(inner: Arc<dyn Retrieval>, clock: Reading, margin: Duration) -> Self {
        Self {
            inner,
            clock,
            margin,
        }
    }

    /// `within` returns `None` when the inner call is still running after the wait; the call's thread ends when
    /// the inner adapter returns.
    fn within<T: Send + 'static>(
        &self,
        call: &Call,
        run: impl FnOnce(&dyn Retrieval) -> T + Send + 'static,
    ) -> Option<T> {
        let now = (self.clock)().as_millis();
        let left = Duration::from_millis(call.deadline.as_millis().saturating_sub(now));
        let (sent, received) = mpsc::channel();
        let inner = Arc::clone(&self.inner);
        std::thread::spawn(move || {
            let _ = sent.send(run(inner.as_ref()));
        });
        received.recv_timeout(left + self.margin).ok()
    }
}

/// `Watched` returns an unavailable reply if the wait expires or the worker disconnects before sending its reply.
impl Retrieval for Watched {
    fn bind(&self, request: &BindRequest) -> Reply<BindAnswer> {
        let asked = request.clone();
        let reply = self.within(&request.call, move |inner| inner.bind(&asked));
        let unavailable = BindAnswer::Refused(Refusal::Unavailable);
        reply.unwrap_or_else(|| Reply::bind(request.call.id, unavailable))
    }

    fn find(&self, request: &FindRequest) -> Reply<FindAnswer> {
        let asked = request.clone();
        let reply = self.within(&request.call, move |inner| inner.find(&asked));
        let (id, binding) = (request.call.id, request.binding.clone());
        reply.unwrap_or_else(|| Reply::served(id, binding, VERSION, FindAnswer::Unavailable))
    }

    fn read(&self, request: &ReadRequest) -> Reply<ReadAnswer> {
        let asked = request.clone();
        let reply = self.within(&request.call, move |inner| inner.read(&asked));
        let (id, binding) = (request.call.id, request.binding.clone());
        reply.unwrap_or_else(|| Reply::served(id, binding, VERSION, ReadAnswer::Unavailable))
    }
}
