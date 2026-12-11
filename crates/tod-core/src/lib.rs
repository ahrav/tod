//! Tod's core: the record types and their supporting values, and the record store port with its in-memory
//! adapter and conformance suite. Pure constructors build every record and supporting value from values the
//! caller passes in.

#![forbid(unsafe_code)]

pub mod port_error;
pub mod ports;
pub mod records;
pub mod trace;
pub mod verbs;
