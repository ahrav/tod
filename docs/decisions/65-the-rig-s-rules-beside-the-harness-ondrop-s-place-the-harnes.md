# The rig's rules beside the harness: OnDrop's place, the harness's draws and its doc tests
Area: Benchmarks

This entry replaces sentences of two earlier entries and changes no text of either file.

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
and runs the harness's doc tests" names the two `compile_fail` blocks of `limbo`. The first takes
`&mut run.modes` and fails with E0616, so a `Run`'s modes are private; the second takes `&mut arm.sends` and
fails with E0615, so an `Arm` has no `sends` field that a caller could assign, and its send count is the
method `Arm::sends`. Each block takes a mutable borrow of the member and does nothing else, so each fails for
the member's privacy alone. A default `cargo test -p tod-sim` runs them, and so does
`cargo test --doc --workspace`.
