# The crate's test modules stand under roles
Area: Simulation rig

`25-the-crate-s-rules.md` lays the library's module list down once, with every module public. Ticket 27 added a
private test-only module, `role_faults`, to that list. This ticket moves it under the role core as
`roles::faults`, beside `roles::fixture`, so every line of the library's list in `lib.rs` is a public module again
and both test modules stand under an existing module. The engine's unit tests stand in `engine/tests.rs`, a test
module of `engine`. The crate doc of `lib.rs` names each module with what it holds.
