//! Tod's deterministic simulation rig. Each simulated worker, a slot, runs the kernel's verbs over its own
//! `Ports` value, whose wrappers ask one engine what happens at every fallible port call. `ports` holds the
//! wrappers and the engine trait; `report` holds the trace of a run's decisions, its digest, the report line,
//! the failure text and the case type. The other modules are filled by the rig's later work units.

#![forbid(unsafe_code)]

pub mod cases;
pub mod cli;
pub mod engine;
pub mod faults;
pub mod liveness;
pub mod plan;
pub mod plan_tasks;
pub mod plan_waits;
pub mod ports;
pub mod report;
pub mod roles;
pub mod scenarios;
pub mod seed;
pub mod slot;
pub mod world;
