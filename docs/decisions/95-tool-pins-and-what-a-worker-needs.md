# Tool pins and what a worker needs
Area: Formal evidence

The Kani rows are pinned to Kani 0.68.0 with CBMC 6.11.0, the Kani toolchain `nightly-2026-08-21` and the
workspace's Rust 1.100.1. The model's lane pins Quint 0.35.0 and Apalache 0.63.0, and the later link's lane pins
the Quint Rust evaluator v0.8.0 beside them. The `tools` lines of `verification/project.yaml` hold the five tool
pins (Kani, CBMC, Quint, Apalache and the evaluator); the sheets, the bounds of the ledger row `model-code-link`
and the project file's trusted base name them too, so a changed pin of the five tools is a change of contract
files. The sheet of the Kani rows names the Kani toolchain and the workspace's Rust, and no `tools` line holds
either, so a change of either Rust pin is a change of that sheet and enters as a contract change.
`rust-toolchain.toml` holds the workspace's Rust alone, stands outside the contract files and moves only with
the sheet.

Each bare Kani command compiles the whole core and its dependencies under the Kani toolchain, an older nightly
than the workspace's Rust, so a change anywhere in the core, in either manifest or in the lock file must also
build there. The
subject list decides which changes owe the formal stage; whether a change to another file of the core owes a
build under the prover is the campaign's lead's to rule.

By decision 12 of the enrollment specification (#75), a host that runs every lane holds these tools with a
completed Kani 0.68.0 setup and its toolchain `nightly-2026-08-21`, the workspace's Rust, a C compiler, node,
Java 21 and a Quint home directory that already holds that Apalache and, for the link's lane, that evaluator, so
no lane downloads a tool. The three bare Kani commands of this ticket need only the completed Kani setup, CBMC,
the workspace's Rust and a C compiler. Which host holds the tools is the campaign's driver's matter. The lanes run on a worker, outside the
repository's hosted checks, and their lines stand in each pull request.
