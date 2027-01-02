# Read verdicts only from complete text results
Area: Formal evidence

This replaces the pin, stream and summary rules (2, 3, 6 and 7) and the row-id diagnostic of
`97-one-runner-cargo-xtask-formal.md`. It also replaces the pin-value rule of
`97-the-runner-reads-its-pins-from-the-project-file-and-probes-e.md`. The reader compares whole lines and
the shell launcher captures one verdict line. Lossy decoding can hide a warning; shell capture can drop a NUL.

A pin entry with a NUL in its version supplies no pin. The first tool without a pin gives
`UNRUN no pin for <tool>` and appears as `<tool> unpinned`. A successful probe's standard output and both
command streams must be valid UTF-8 and free of NUL. The reader checks command stdout before stderr and NUL
before decoding. Invalid input gives `UNRUN <stream> holds a NUL byte` or `UNRUN <stream> not UTF-8`.
If the command ran, its captured bytes are replayed on standard error. An unknown row id is debug-escaped
so its diagnostic stays on one line.

Summary counts must be unsigned canonical decimals that fit `u64`; successes plus failures must equal the
total without overflow. A positive failure count needs at least one `Failed Checks: ` line. Without it, a solver that stopped
without a result could be mistaken for a refuted property, so rule 6 returns `UNRUN no complete run, exit <n>`.
Of the `FAIL` verdicts, only rule 7 with the row's own failed assertion message refutes that assertion. Cover,
reachability, unwinding and harness-count failures leave the row's property undecided.
