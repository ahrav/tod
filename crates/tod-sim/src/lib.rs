//! Tod's deterministic simulation rig. Each simulated worker, a slot, runs the kernel's verbs over its own
//! `Ports` value. For each call of a live slot that reaches `Gate::admit`, the wrappers take a grant from one engine.
//!
//! - `ports`: the wrappers, the engine trait and the lock helper `hold`.
//! - `report`: the trace of a run's decisions, its digest, the report line, the failure text, the case type,
//!   `run_case` and `sweep`.
//! - `seed`: the expansion of one case name and one seed into named streams, and `below`, a draw below a bound.
//! - `faults`: gate admission, between-step checks and slot fills consult the run's pure fault plan.
//! - `world`: the fixture, the observer's reads, the snapshot builder and the slot fill.
//! - `slot`: the slot context, the marks around each verb and the three call rules.
//! - `facts`: `fact_paths` derives receipt and error facts from snapshot operations; `run_paths` judges the causes
//!   of the entries of a run; `effect_entries` asks for an `effect` entry that names each stored operation of a task
//!   that the engine saw start.
//! - `roles`: the role core and the role steps.
//! - `engine`: the loop with its nested steps, the oracle after each change and the fault phase.
//! - `liveness`: the liveness phase, its bound and the verdict.
//! - `scenarios` and `cases`: the scenarios a case runs and the list of the rig's cases.
//! - `plan`: the workload plan of the `burst` scenario.
//! - `cli`: the command line of the `tod-sim` binary and the seed list's parser.
//! - `bundle`: `Bundle::new` constructs the filename and JSON text for a failed run.
//! - `limbo` holds the LIMBO benchmark harness and `pm_week` the PM-Bench baseline's harness; both read `score`,
//!   which holds the score line and the kernel fixture, and the `score` case of each harness prints its line.

#![forbid(unsafe_code)]

// The fixture files under `tests/support/` name this crate `tod_sim` in its unit tests too.
#[cfg(test)]
extern crate self as tod_sim;

#[cfg(test)]
#[path = "../tests/support/search.rs"]
mod search;

pub mod bundle;
pub mod cases;
pub mod cli;
pub mod comparison;
pub mod engine;
pub mod eval;
pub mod facts;
pub mod faults;
pub mod limbo;
pub mod liveness;
pub mod plan;
pub mod plan_tasks;
pub mod plan_waits;
pub mod pm_week;
pub mod ports;
pub mod replay_cases;
pub mod report;
pub mod roles;
pub mod scenarios;
pub mod score;
pub mod seed;
pub mod slot;
pub mod world;
