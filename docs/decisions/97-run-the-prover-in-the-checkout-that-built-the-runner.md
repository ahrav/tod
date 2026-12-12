# Run the prover in the checkout that built the runner
Area: Formal evidence

This replaces the checkout and child environment rules of `97-one-runner-cargo-xtask-formal.md`.
Cargo can reuse a runner built in another checkout when both use the same target directory. That binary's
build-time root names the other checkout. Before reading its arguments, the runner compares the invoking
`CARGO_MANIFEST_DIR`, when set, with the build-time value as text. A mismatch prints
`formal: built in "<dir>", run in "<dir>"` on standard error, with both paths debug-escaped, and exits 2.
Invoked directly with the variable unset, the binary judges the checkout that built it.

The probe and command start at the workspace root with `PWD` set to that root so a container wrapper enters
the same directory. The runner removes `CARGO`, `CARGO_MANIFEST_*`, `CARGO_PKG_*`, `RUSTUP_TOOLCHAIN*`,
`RUST_RECURSION_COUNT` and `CLICOLOR_FORCE`: the workspace selects its toolchain, and forced colour cannot
alter a verdict marker. Other variables, including the library path and `CARGO_TARGET_DIR`, pass through.

The caller keeps the checkout unchanged throughout the run and uses a target directory exclusive to that
checkout, with one prover run at a time, including bare commands. The runner checks the manifests before the
prover opens its inputs; it locks neither the sources nor the prover's build and model files.
