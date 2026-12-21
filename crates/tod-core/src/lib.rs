//! Tod's core: the record types and their supporting values, the edges of the wait, operation and task state
//! machines, and the ports with their in-memory adapters and conformance suites. Pure constructors build every
//! record and supporting value from values the caller passes in.

#![forbid(unsafe_code)]

pub mod identity;
pub mod machines;
pub mod message;
pub mod port_error;
pub mod ports;
pub mod predicates;
pub mod records;
pub mod retention;
pub mod run;
pub mod trace;
pub mod verbs;

#[cfg(kani)]
mod proofs;
