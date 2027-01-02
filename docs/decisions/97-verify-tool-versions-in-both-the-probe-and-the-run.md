# Verify tool versions in both the probe and the run
Area: Formal evidence

This replaces rules 3 and 4 of `97-one-runner-cargo-xtask-formal.md` and the version comparison and
reporting rules of `97-the-runner-reads-its-pins-from-the-project-file-and-probes-e.md`. The probe shows
which tools answered before execution. A completed run must identify its own tools before the runner can
attribute a `pass` or `FAIL` to the pins on the lane's line.

For Kani, use the first stdout line starting with `Kani Rust Verifier `; for CBMC, use the first starting
with `CBMC `. Remove that prefix and an optional `version `, then compare the first word exactly
with the pin. This rejects release suffixes and a different version followed by the pin in explanatory text.
Report the first tool missing its line as `UNRUN <tool> absent`; if all lines are present, report the first
mismatch as `UNRUN <tool> <the line>, pinned <version>`. Only the first cause is reported, in lane tool order.

The runner applies this comparison first to the successful probe, then to the command's own standard output
for an otherwise decided result. An out-of-memory or incomplete run keeps its own `UNRUN` cause. The version
lines are Kani's report; the comparison does not independently attest the solver binary. A completed Kani
setup is a host precondition because even `cargo kani --version` can initiate setup.
