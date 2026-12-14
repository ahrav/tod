# What the mutation runs of ticket 79 added
Area: Invariant tests

The mutation stage of this ticket ran cargo-mutants with `.cargo/mutants.toml` over `tod-kernel`, over the
files of `tod-core` that the ticket changes and over `crates/tod/src/render.rs`, each mutant judged by the
tests of its own package. The run figures stand in the pull request's text. This entry records the test the
runs added, the mutants this ticket reads as equivalent, and the missed mutants that stand on lines of other
tickets.

**The test the runs added.** The full `Spend` of the record store's conformance fixture holds `settled` at
`u64::MAX - 1`, beside a hold of `u64::MAX`. An `f64` holds no whole number between 2^64 - 2048 and 2^64, so
`u64::MAX - 1` cast to `f64` and back reads `u64::MAX`, and `u64::MAX` cast to `f64` and back reads itself.
The wrong store `Fault::SettledHeldAsADouble` puts a spend row's `settled` through those two casts, as a store
with a floating-point column for the sum does, and the first suite refuses it where it reads the full row
back: "each Spend landed". With `settled` at `u64::MAX` the suite passes that store, so the fixture's value
stays one below the largest.

**Equivalent mutants.** Three more beside the ten of "What the mutation runs of ticket 63 added", which stand
as that entry gives them.

- `|` read as `^` in `InMemoryEntropy::next_u128`: the expression joins a `u64` shifted left by 64 bits with a
  `u64`, and the operands share no bit.
- `|` read as `^` in `DeliveryId::to_bytes`: the expression joins a value masked to its low 7 bits with
  `0x80`, and the operands share no bit.
- `BoundedSize::finalize` answering a default value: `Record::validate_body`, its one caller, drops the value
  and keeps the error alone, and the bound is judged in `try_push` and `try_extend`.

**Timeouts.** A mutant that only times out stands as a timeout, outside the missed count, as the lead ruled for
ticket 63. The timeouts are those of ticket 63's entry and one more: `>=` read as `<` in the length loop of
`DeliveryId::to_bytes`, which then shifts a length below `0x80` to 0 and pushes bytes without end.

**Missed mutants on lines of other tickets.** This ticket adds no test for them.

- `Kernel::mark`, the comparison of the mark's size with `TRANSACTION_BOUND`, and the `paused_at`,
  `pending_after_ms`, `pending_alert_at` and failure time of the full `Scope` and `SourceCursor` fixtures:
  ticket 70's lines, whose tests stand on that ticket's branch.
- `SourceState::as_str`: no test of `tod-kernel` reads the text, and the render test of the package `tod`
  catches both replacements. The suite code of the source index (`source_holds_its_rules`,
  `source_pages_are_slices` and the bound beside them): ticket 71's lines. Both went to the lead.
- The missed mutants in the code of the two record store suites that ticket 63's entry left with the lead
  stand as they were.

The file `.cargo/mutants.toml` keeps the test tool alone, and no skip attribute is written.
