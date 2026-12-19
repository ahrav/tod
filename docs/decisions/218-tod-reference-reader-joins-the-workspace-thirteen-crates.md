# tod-reference-reader joins the workspace; thirteen crates
Area: Workspace

This entry replaces the crate count of `217-tod-listener-https-joins-the-workspace-twelve-crates.md`, "the
workspace holds twelve crates", on the count alone: the workspace holds thirteen crates, `tod`, `tod-blob-fs`,
`tod-core`, `tod-destination-file`, `tod-host-os`, `tod-intake-spool`, `tod-kernel`, `tod-listener-https`,
`tod-reference-reader`, `tod-runner-child`, `tod-sim`, `tod-store-sqlite` and `xtask`, as the layer check counts
them. `crates/tod-reference-reader` joins the table of "Four crates, each with its layer" with layer `adapter`,
`publish = false`, and the role of reading referenced values. It starts the platform's command-line client as a
child with a fixed environment and accepts an answer of at most 16 KiB. At that length, EOF ends the answer;
one more byte from the pipe establishes overflow and the reader refuses the answer. The buffer is zeroed on
release. The crate forbids unsafe code and depends on no workspace crate.
The workspace's member pattern `crates/*` takes it in, and `tod` takes it as an optional dependency behind the new
default feature `reference-reader`, which the feature `listener-https` takes in.

Its direct dependencies are `serde` and `serde_json` with default features off and `alloc` on, as the workspace
declares them, and `zeroize` with default features off and `alloc` on. The lock file gains the crate's own entry
and the dependency lists of the crates that name it; `serde`, `serde_json` and `zeroize` stand in it already. Every other line of the replaced entry stands.
