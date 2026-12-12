# The reference kernel takes the invariants binary out of observe mode
Area: Invariant tests

This entry replaces the filter line that "The integrity binary starts in observe mode" gives, and with it the
sentence of "A new gate starts in observe mode" that `cargo nextest run --workspace` skips the `invariants`
binary. Both test tickets' changes stand on the reference kernel's branch, and the eighteen cases pass there, so
the reference kernel removes the `invariants` term as issue 11 orders. `.config/nextest.toml` reads
`default-filter = 'not binary_id(=tod-core::integrity_i7_i8)'`: the default run builds and enforces the
`invariants` binary, and it still skips the first integrity binary, whose four cases fail while `propose_change`
and the gate's refusals stay unbuilt. The cycle that makes invariants 7 and 8 pass removes that last term.
