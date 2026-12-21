use std::sync::{Mutex, PoisonError};

use tod_core::ports::retrieval::{
    BindAnswer, BindRequest, FindAnswer, FindRequest, ReadAnswer, ReadRequest, Reply, Retrieval,
};

/// Each `Turns` instance serializes `bind`, `find`, and `read` calls to its port.
pub struct Turns<P> {
    port: P,
    turn: Mutex<()>,
}

impl<P> Turns<P> {
    pub fn new(port: P) -> Self {
        Self {
            port,
            turn: Mutex::new(()),
        }
    }
}

impl<P: Retrieval> Retrieval for Turns<P> {
    fn bind(&self, request: &BindRequest) -> Reply<BindAnswer> {
        let _held = self.turn.lock().unwrap_or_else(PoisonError::into_inner);
        self.port.bind(request)
    }

    fn find(&self, request: &FindRequest) -> Reply<FindAnswer> {
        let _held = self.turn.lock().unwrap_or_else(PoisonError::into_inner);
        self.port.find(request)
    }

    fn read(&self, request: &ReadRequest) -> Reply<ReadAnswer> {
        let _held = self.turn.lock().unwrap_or_else(PoisonError::into_inner);
        self.port.read(request)
    }
}
