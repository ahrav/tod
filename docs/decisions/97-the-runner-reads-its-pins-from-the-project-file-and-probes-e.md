# The runner reads its pins from the project file and probes each lane's tools
Area: Formal evidence

The pins are the lines of `verification/project.yaml` behind the line `tools:` while each starts with two
spaces, a hyphen and a space; behind that prefix each splits at its first space into a name and a version. A
missing file, a line with no version or a version that holds a byte 0 gives no pin, so the lane's line names
the tool `<tool> unpinned` and holds no NUL (from round 2's C27 of the review, toward `UNRUN` alone). A line scan reads them, and no YAML reader enters the
crate. Each lane names its pinned tools, `kani` and then `cbmc`, on its line, so a changed pin changes the
claim prefix of exactly the lanes that pin the tool.

Before a lane's command, its tools are probed once by `cargo kani --version` at the root. A tool's version
line is the first line of the probe's standard output that starts `Kani Rust Verifier ` for `kani` and `CBMC `
for `cbmc`. The probe passes where each line's version field, the first word behind that start and an
optional `version `, equals the pin, so `0.68.01`, `v0.68.0`, `0.68.0-rc.1`, `0.68.0+local` and
`CBMC 6.12.0 (expected 6.11.0)` fail against their pins (by the review of the pull request, with the lead's
requests `97-review-stricter-rules` and `97-review-round-2`; issue 97's whole-token rule took the first four,
and the field rule takes a pin that the line names after another version). A pin that is a word of the
banner, such as `Verifier`, never equals the field. A lane starts its command only where every probe passes.
Where one fails, the first applicable cause decides and the lane's line names it alone: the first tool with no
version line as `<tool> absent`, else the first tool off its pin with the line it printed and the pinned
version; a cause not named says nothing on the other tool. On the aarch64 worker the probe's first two lines are
`Kani Rust Verifier 0.68.0 (cargo plugin)` and `CBMC 6.11.0`.

The lane's run is read the same way after its verdict: by the pinned tool's source, Kani prints the probe's two lines first in
the standard output of every `cargo kani` run without `--quiet` (measured on the aarch64 worker for each bare
command), and a `pass` or `FAIL` stands only where that output passes the probe's rules too; else the lane's
line names the run's cause, `UNRUN <tool> absent` or `UNRUN <tool> <the line>, pinned <version>`, and status
2. On the aarch64 worker, where `cargo-kani` is a wrapper that runs the tool in a container, the two lines
stand first in every call's output, the probe's and each lane's run alike. A host with the tool installed
natively was not measured; on such a host a run that prints no version line reads `UNRUN <tool> absent`. This clause is stricter than issue 97's rules, toward `UNRUN` alone, from round 1's C42 of the review, and
it is with the decision panel as the fourth round of `ask:c9-runner-stricter-rules`. Both lines of the run
are Kani's own report: its `CBMC` line names the solver that Kani runs, and the solver's own banner later in
the run (`CBMC version 6.11.0 (cbmc-6.11.0) 64-bit arm64 linux` on the worker) stands outside what rules 3
and 4 read.

A host that runs the Kani lanes holds the completed Kani 0.68.0 setup with CBMC 6.11.0 and its toolchain
`nightly-2026-08-21`, the workspace's Rust and a C compiler, with `cargo kani` found by cargo as a subcommand
from the workspace's root; "Tool pins and what a worker needs" holds the rest. A host without the prover gets
`UNRUN kani absent` on each lane and status 2. The probe `cargo kani --version` can start the tool's own setup on a host that
lacks a completed one; the pinned setup is the host's precondition, and rules 3 and 4 judge the version that
then answers.
