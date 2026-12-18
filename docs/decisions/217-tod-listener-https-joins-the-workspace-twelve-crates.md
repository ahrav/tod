# tod-listener-https joins the workspace; twelve crates
Area: Workspace

This entry replaces the crate count of `216-tod-host-os-joins-the-workspace-eleven-crates.md`, "the workspace
holds eleven crates", on the count alone: the workspace holds twelve crates, `tod`, `tod-blob-fs`, `tod-core`,
`tod-destination-file`, `tod-host-os`, `tod-intake-spool`, `tod-kernel`, `tod-listener-https`,
`tod-runner-child`, `tod-sim`, `tod-store-sqlite` and `xtask`, as the layer check counts them.
`crates/tod-listener-https` joins the table of "Four crates, each with its layer" with layer `adapter`,
`publish = false`, and the role "the TLS listener and its gate: eight worker threads that accept on one socket
bound to loopback or a private address, one bounded request a connection under total deadlines, and a gate that
selects an action by an exact pair of method and target and, while it holds no trust anchor, refuses every
request with one answer". It forbids
unsafe code and depends on no workspace crate. The workspace's member pattern `crates/*` takes it in, and `tod`
takes it as an optional dependency behind the new default feature `listener-https`. The lock file gains the
crate's own entry, the packages of `rustls`, `httparse` and the dev-dependency `rcgen` that
`217-the-listener-is-std-net-rustls-and-httparse-over-eight-worke.md` lists, and the dependency lists of the
crates that name them. Every other line of the replaced entry stands.
