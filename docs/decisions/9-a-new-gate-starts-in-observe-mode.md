# A new gate starts in observe mode
Area: Invariant tests

`.config/nextest.toml` sets `default-filter = 'not binary_id(=tod-core::invariants)'` under `[profile.default]`,
so `cargo nextest run --workspace` reports the `invariants` test binary as skipped ("1 binary skipped via
profile.default.default-filter") and the local gate passes at M0. `cargo test -p tod-core` builds and runs every
case, and the campaign's grader reads them that way; `cargo nextest run --workspace --ignore-default-filter` runs
them under nextest on demand. A new gate starts in observe mode and enforces later: the reference kernel's change removes the line, and
from then on the default run enforces the cases. The setting needs cargo-nextest 0.9.77 or later; the build host
runs 0.9.152.
