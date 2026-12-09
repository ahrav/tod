//! Tod's core: the record types and their supporting values, with time, randomness and storage reached only
//! through ports. Every value here is built by a pure constructor from values the caller passes in.

pub mod port_error;
pub mod ports;
pub mod records;
pub mod verbs;
