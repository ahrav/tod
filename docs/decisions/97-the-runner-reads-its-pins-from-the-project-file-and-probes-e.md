# The runner reads its pins from the project file and probes each lane's tools
Area: Formal evidence

The pins are the lines of `verification/project.yaml` behind the line `tools:` while each starts with two
spaces, a hyphen and a space; behind that prefix each splits at its first space into a name and a version. A
missing file or a line with no version gives no pin. A line scan reads them, and no YAML reader enters the
crate. Each lane names its pinned tools, `kani` and then `cbmc`, on its line, so a changed pin changes the
claim prefix of exactly the lanes that pin the tool.

Before a lane's command, its tools are probed once by `cargo kani --version` at the root. A tool's version
line is the first line of the probe's standard output that starts `Kani Rust Verifier ` for `kani` and `CBMC `
for `cbmc`. The probe passes where each line holds the pinned version as a whole token: the characters on both
sides of it, where there are any, are no digit, no letter, no dot, no `-` and no `+`, so `0.68.01`, `v0.68.0`,
`0.68.0-rc.1` and `0.68.0+local` fail against `0.68.0` (the `-` and `+` by the review of the pull request,
with the lead's request `97-review-stricter-rules`). A lane starts its command only where every probe passes.
Where one fails, the first applicable cause decides and the lane's line names it alone: the first tool with no
version line as `<tool> absent`, else the first tool off its pin with the line it printed and the pinned
version; a cause not named says nothing on the other tool. On the aarch64 worker the probe's first two lines are
`Kani Rust Verifier 0.68.0 (cargo plugin)` and `CBMC 6.11.0`.

A host that runs the Kani lanes holds the completed Kani 0.68.0 setup with CBMC 6.11.0 and its toolchain
`nightly-2026-08-21`, the workspace's Rust and a C compiler, with `cargo kani` found by cargo as a subcommand
from the workspace's root; "Tool pins and what a worker needs" holds the rest. A host without the prover gets
`UNRUN kani absent` on each lane and status 2.
