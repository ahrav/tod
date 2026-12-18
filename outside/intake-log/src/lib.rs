//! The adapter stores pushes and acknowledgements in one append-only file.

#[cfg(feature = "mutants")]
pub mod compare;
pub mod frame;
pub mod further;
mod log;
pub mod mutant;
pub mod open;
pub mod reopening;
pub mod scratch;
pub mod sequence;
mod state;
pub mod turns;

pub use log::{Durability, IntakeLog, MAX_PAYLOAD, MAX_SUBJECTS, OpenError};
