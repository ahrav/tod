//! Tod's core: the record types and their supporting values, the edges of the wait, operation and task state
//! machines, and the ports with their in-memory adapters and conformance suites: at M0, the six called ports
//! (record store, blob store, clock, entropy, intake, destination) and the thirteen provisional ones. Pure
//! constructors build every record and supporting value from values the caller passes in.

#![forbid(unsafe_code)]

pub mod machines;
pub mod port_error;
pub mod ports;
pub mod records;
pub mod trace;
pub mod verbs;
