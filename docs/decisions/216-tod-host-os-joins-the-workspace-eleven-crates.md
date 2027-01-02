# tod-host-os joins the workspace; eleven crates
Area: Workspace

This entry replaces the crate count of `83-tod-runner-child-joins-the-workspace-nine-crates.md`, "the workspace
holds ten crates", on the count alone: the workspace holds eleven crates, `tod`, `tod-blob-fs`, `tod-core`,
`tod-destination-file`, `tod-host-os`, `tod-intake-spool`, `tod-kernel`, `tod-runner-child`, `tod-sim`,
`tod-store-sqlite` and `xtask`, as the layer check counts them. `crates/tod-host-os` joins the table of "Four
crates, each with its layer" with layer `adapter`, `publish = false`, and the role "the host's clock and entropy:
readings of the system's time that never go back for one clock value, and draws of 16 bytes of the system's random device". The
workspace's member pattern `crates/*` takes it in. The lock file gains the crate's own entry and no crate from
outside the workspace. Every other line of the
replaced entry stands.
