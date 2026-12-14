# `tod-runner-child` joins the workspace; ten crates
Area: Workspace

This entry replaces "The crate tod-destination-file, weighed against a mirror and a test directory"
(`62-the-crate-tod-destination-file-weighed-against-a-mirror-and.md`), the latest crate-count entry of this
change's base, on the crate count alone: the workspace holds ten crates, `tod`, `tod-blob-fs`, `tod-core`,
`tod-destination-file`, `tod-intake-spool`, `tod-kernel`, `tod-runner-child`, `tod-sim`, `tod-store-sqlite` and
`xtask`, as the layer check counts them. The replaced entry counts eight without `xtask`, the crate of "The
script crate `xtask`; seven crates" (`97-the-script-crate-xtask-seven-crates.md`), so this change's base holds
nine. `crates/tod-runner-child` joins the table of
"Four crates, each with its layer" with layer `adapter`, `publish = false`, and the role "the child-process runner: each run's peer is a child process that
exchanges frames with the host over two pipes, behind the `Runner` port". It depends on `tod-core`,
`postcard` and `libc`, with no feature and no dev-dependency. No crate depends on it, and the binary gains no feature
and no manifest line for it, so no command of the binary starts a run (C3 of issue #72). The lock file gains
the crate's own entry and no external crate. Its `src/` holds one port implementation, `impl Runner for
ChildRunner`, denies unsafe code with one module allowed, the status read (`src/status.rs`), uses std threads and
blocking pipes, holds no listener and reads no variable of its own environment. Every other line of the replaced
entry stands.
