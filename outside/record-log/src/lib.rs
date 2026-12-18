//! The adapter stores commits in one append-only file.

mod broken;
pub mod clock;
pub mod frame;
pub mod mutant;
pub mod scratch;
mod state;
mod store;

pub use store::{Durability, LogStore, OpenError};
