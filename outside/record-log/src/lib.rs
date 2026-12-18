//! The adapter stores commits in one append-only file.

mod broken;
pub mod clock;
#[cfg(feature = "mutants")]
pub mod compare;
pub mod concurrent;
pub mod frame;
pub mod further;
pub mod mutant;
pub mod scratch;
pub mod sequence;
mod state;
mod store;

pub use store::{Durability, LogStore, OpenError};
