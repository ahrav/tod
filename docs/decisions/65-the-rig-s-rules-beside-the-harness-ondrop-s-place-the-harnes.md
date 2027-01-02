# The rig's rules beside the harness: OnDrop's place, the harness's draws and its doc tests
Area: Benchmarks

This entry replaces sentences of `25-the-crate-s-rules.md` and of
`64-tod-sim-holds-the-rig-and-the-benchmark-harness-and-runs-the.md`, explains how the harness keeps a rule of
`64-limbo-runs-twelve-fault-modes-over-one-keyed-destination-dec.md`, and changes no text of those files.

**OnDrop's place.** The entry "The crate's rules" (`25-the-crate-s-rules.md`) says that the one `impl Drop` in
`crates/tod-sim/src` is `OnDrop`, in the `cfg(test)` module of `ports.rs`. `OnDrop` now stands in
`crates/tod-sim/tests/support/on_drop.rs`, which the `cfg(test)` module of `src/ports.rs` includes by its path;
cargo builds no test target from `tests/support/`. So `crates/tod-sim/src` holds no `impl Drop`, and the rule
that the rig's library has no `Drop` impl holds for every file of that directory. The move keeps the text
search of `crates/tod-sim/src` free of `impl Drop` without an exception.

**The harness's two values for each draw.** The entry "LIMBO runs twelve fault modes over one keyed destination
(decision 17)" (`64-limbo-runs-twelve-fault-modes-over-one-keyed-destination-dec.md`) has each episode take two
values from each 128-bit draw, high half first. The LIMBO harness keeps that split beside `seed::below`, which
takes one stream value for each decision: moving the harness to `below` would change every seed's plan and the
known answers that its unit tests pin. A later harness, such as `pm_week`, takes each decision through `below`.

**The rules of "The crate's rules" that the harness departs from, by name.**

- *Dependencies.* That entry has `tod-sim` depend on `tod-kernel` from the world and slot unit on. The harness
  needs the kernel's verbs, so `tod-kernel` enters the crate's dependencies with the harness, ahead of that unit.
- *Visibility.* That entry makes every item that another module reads `pub`. `score::Fixture` is `pub(crate)`,
  as issue 64 orders: the fixture is a test fixture of the crate's harnesses, and no caller outside the crate
  builds one.

**What the doc tests show and when they run.** The entry "`tod-sim` holds the rig and the benchmark harness,
and runs the harness's doc tests" (`64-tod-sim-holds-the-rig-and-the-benchmark-harness-and-runs-the.md`) names
the two `compile_fail` blocks of `limbo`. The first takes `&mut run.modes`, which fails because `modes` is a
private field of `Run` (E0616); the second takes `&mut arm.sends`, which fails because `sends` is a public
method of `Arm` and no field, so a caller cannot assign an arm's send count (E0615). The passing `no_run` block
binds the same mutable `run`, builds the same owned, mutable `Arm` and reads `Arm::sends`, so each `compile_fail`
block differs from code that compiles by its member access alone. The error numbers are the diagnostics each block expects: on the pinned
stable toolchain rustdoc checks that each block fails to compile and leaves the number unchecked. A default
`cargo test -p tod-sim` runs them, and so does `cargo test --doc --workspace`.
