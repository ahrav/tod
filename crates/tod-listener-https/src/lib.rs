#![forbid(unsafe_code)]

mod gate;
mod http;
mod server;

pub use gate::{
    ANCHOR_BYTES, Action, Admission, Cause, Connection, Framing, Gate, PRINCIPAL_BYTES,
    PRINCIPAL_HEADER, Refusals, Refused, framing, refusal,
};
pub use gate::{Cutoff, Query};
pub use http::{HEAD_BYTES, HEADERS, Head, HeadError, read_head};
pub use server::{
    ANSWER, Answer, BODY, Bound, CHAIN_BYTES, Closed, Code, HEAD, Handler, Listener, ListenerError,
    Outcome, PAUSE, Serving, Transport, WORKERS, WorkerClock,
};
