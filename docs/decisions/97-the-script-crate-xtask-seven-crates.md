# The script crate `xtask`; seven crates
Area: Formal evidence

This entry replaces "`tod-blob-fs`; six crates" for its crate count alone: the workspace holds seven crates.
`crates/xtask` joins the table of "Four crates, each with its layer" with layer `tool`, `publish = false` and
the role "the script crate: `cargo xtask formal` runs the formal lanes". It is a binary crate with no
dependency, since `cargo machete` fails a declared dependency that no source file uses; its first one, the
core's content hash, comes with the digest record of PR1b's records ticket. `Cargo.lock` gains the crate's own
entry of four lines and no registry package, and no production crate gains a dependency.

`.cargo/config.toml` holds the one alias `xtask = "run --quiet --locked --package xtask --"`, so `cargo xtask`
runs the crate from any directory of the workspace. `--locked` makes a stale lock file an error where a plain
run would rewrite it, and `--quiet` keeps cargo's own progress lines out of the runner's output. No `impl` of
the crate names a trait by a port's name, a local trait included, since the judge matches `impl <Name> for` by
the bare name in every crate outside the core, the kernel and the simulator. Every other line of the replaced
entry stands.
