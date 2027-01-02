# The integrity binary starts in observe mode
Area: Invariant tests

This entry extends "A new gate starts in observe mode" and replaces its sentence that the reference kernel's
change removes the line: the reference kernel leaves `propose_change` refusing, so the integrity cases keep
failing until a later cycle, and the line keeps the integrity terms. `.config/nextest.toml` reads
`default-filter = 'not (binary_id(=tod-core::invariants) | binary_id(=tod-core::integrity_i7_i8))'`, as decision 8
of #23 gives it after its unit U2, so `cargo nextest run --workspace` skips both binaries and the local gate
passes while the verbs refuse. Cargo stops at the first test binary that fails, and both binaries fail by design
while the verbs refuse, so `cargo test -p tod-core --no-fail-fast` runs every case; `cargo test -p tod-core
--test integrity_i7_i8` runs this file's cases and `cargo test -p tod-core -- integrity::i7::` the cases of one
prefix. This replaces the older entry's sentence that `cargo test -p tod-core` runs every case. The reference
kernel removes only the `invariants` term, and the cycle that makes invariants 7 and 8 pass removes the
`integrity_i7_i8` term. The line landed with the first push of the file, ahead of its cases, and this entry
follows it in the commit that adds the cases.
