#![forbid(unsafe_code)]

pub mod gate;
pub mod http;
pub mod server;

pub use gate::{Action, Admission, Cause, Connection, Framing, Gate, Refused, framing, refusal};
pub use http::{Head, HeadError, read_head};
pub use server::{
    ANSWER, Answer, BODY, Bound, Closed, Code, HEAD, Handler, Listener, ListenerError, Outcome,
    Serving, Transport, WORKERS,
};
