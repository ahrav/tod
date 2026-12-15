//! Tod's deterministic simulation rig. Each simulated worker, a slot, runs the kernel's verbs over its own
//! `Ports` value. For each fallible port call of a live slot, the wrappers take a grant from one engine.
//! `ports` holds the wrappers, the engine trait and the lock helper `hold`; `report` holds the trace of a run's
//! decisions, its digest, the report line, the failure text, the case type, `run_case` and `sweep`; `seed` holds
//! `below`, a draw below a bound. `limbo` holds the LIMBO benchmark harness and `pm_week` the PM-Bench
//! baseline's harness; both read `score`, which holds the score line and the kernel fixture, and the `score`
//! case of each harness prints its line.

#![forbid(unsafe_code)]

pub mod cases;
pub mod cli;
pub mod engine;
pub mod eval;
pub mod faults;
pub mod limbo;
pub mod liveness;
pub mod plan;
pub mod plan_tasks;
pub mod plan_waits;
pub mod pm_week;
pub mod ports;
pub mod report;
#[cfg(test)]
mod role_faults;
pub mod roles;
pub mod scenarios;
pub mod score;
pub mod seed;
pub mod slot;
pub mod world;
