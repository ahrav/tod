# tod-model-cli joins the workspace; fourteen crates
Area: Workspace

This entry replaces the crate count of `218-tod-reference-reader-joins-the-workspace-thirteen-crates.md`, "the
workspace holds thirteen crates", on the count alone: the workspace holds fourteen crates, `tod`, `tod-blob-fs`,
`tod-core`, `tod-destination-file`, `tod-host-os`, `tod-intake-spool`, `tod-kernel`, `tod-listener-https`,
`tod-model-cli`, `tod-reference-reader`, `tod-runner-child`, `tod-sim`, `tod-store-sqlite` and `xtask`, as the layer
check counts them. `crates/tod-model-cli` joins the table of "Four crates, each with its layer" with layer `adapter`,
`publish = false`, and the role of the model access port's adapter over the platform's command-line client. The client
stands behind the crate's own trait `Client`. The crate starts no process and reads no environment variable, no file
and no credential. It forbids unsafe code.

The workspace's member pattern `crates/*` takes it in. No manifest but its own names it: the feature of the package
`tod` that takes it in comes with the ticket that constructs the adapter.

Its direct dependencies are `tod-core`, and `serde` and `serde_json` with default features off, as `tod-core` declares
them: `serde` with `derive` and `alloc`, `serde_json` with `alloc`. `serde` gives the visitor that sees each key of an
object, a second one of the same name among them. `serde_json` reads and writes JSON. The lock file gains the crate's
own entry and no other line. Every other line of the replaced entry stands as
`381-a-command-on-a-held-root-goes-through-the-named-front.md` narrowed it.
