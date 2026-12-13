# The integrity binary leaves observe mode
Area: Invariant tests

This entry follows "The integrity binary starts in observe mode", whose last term this change removes. With the
staged finish (#58) and the gate's rules of decisions 13 to 16 of the specification of packages 3, 4 and 6 (#52)
on one head, the four cases of `crates/tod-core/tests/integrity_i7_i8.rs` pass for each `TOD_SEED` from 0 to 63,
so `.config/nextest.toml` holds no filter term and `cargo nextest run --workspace` runs that binary with every
other. The file keeps `[profile.default]` with no filter line, and the sealed file keeps its bytes.
