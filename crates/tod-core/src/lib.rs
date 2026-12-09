//! Tod's core: the record types and their supporting values, and the ports through which the kernel reaches
//! time, randomness and storage. Pure constructors build every record and supporting value from values the
//! caller passes in.

pub mod port_error;
pub mod ports;
pub mod records;
