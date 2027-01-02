//! The kernel's shared test support: the seed reader, the base fixture, the scripted destination, the hooked
//! store with its commit record, the store wrapper whose `scan` panics, and the refusal helper. Each hook and
//! each scripted fault records that it ran.
#![allow(
    dead_code,
    unused_imports,
    reason = "each test binary compiles the support on its own and uses a part of it"
)]

mod blobs;
mod destination;
mod refusal;
mod rig;
mod seed;
mod store;

pub use blobs::{BlobLog, Counted};
pub use destination::{Call, Scripted};
pub use refusal::{
    Handoff, assert_refused, assert_refused_after_hook, begun, derived, gained, snapshot,
};
pub use rig::{
    Hook, Rig, STALE_AFTER_MS, START, arrival, entry_set, kernel_of, kernel_on, kernel_with,
    locked, peer_put, tracker, wait_on,
};
pub use seed::{Stream, parse_seed, tod_seed};
pub use store::{Hooked, Misorder, NoScan, Ran};
