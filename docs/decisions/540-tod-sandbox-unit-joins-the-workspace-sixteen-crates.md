# tod-sandbox-unit joins the workspace; sixteen crates
Area: Workspace

This entry replaces the crate count of `548-tod-front-joins-the-workspace-fifteen-crates.md` on the count alone. Its
sentence, quoted whole:

> The workspace holds fifteen crates, those fourteen and `tod-front`, as the layer check counts them.

The workspace holds sixteen crates, those fifteen and `tod-sandbox-unit`, as the layer check counts them.
`crates/tod-sandbox-unit` joins the table of "Four crates, each with its layer" with layer `adapter`, `publish = false`,
and the role of the durable adapter of the sandbox and compute ports.

The two ports had in-memory adapters alone, which forget every job and every instance at a restart. The two
adapters that start a child process, `tod-reference-reader` and `tod-runner-child`, hold no directory of jobs, so
neither takes the role on.

The crate depends on `tod-core` alone and forbids unsafe code. The workspace's member pattern `crates/*` takes it
in, and the lock file gains the crate's own entry. The package `tod` takes it as an optional dependency at its
first use. Every other line of the replaced entry stands.
