# The integrity binary leaves observe mode
Area: Invariant tests

This entry replaces the sentence of "The integrity binary starts in observe mode" that keeps the `integrity_i7_i8`
term in `.config/nextest.toml` until the cycle that makes invariants 7 and 8 pass, and it removes the filter line
that "The reference kernel takes the invariants binary out of observe mode" left with that one term. With the
staged finish of the tasks, ledger and gate package and the gate's unit both on the branch, the four cases of
`crates/tod-core/tests/integrity_i7_i8.rs` pass for every `TOD_SEED` from 0 to 63, so the gate's unit, the second
of the two units to land, removes the term `binary_id(=tod-core::integrity_i7_i8)`. No term is left, so the filter
line goes, and `.config/nextest.toml` holds the profile's heading alone. `cargo nextest run --workspace` then runs
both sealed binaries, and the local gate fails on a red case of either. The sealed file keeps its bytes.
