# `tod-intake-spool` joins the workspace; six crates
Area: Intake spool

This entry replaces "`rusqlite` with the engine compiled in; five crates" on the crate count alone: the workspace
holds six crates. `crates/tod-intake-spool` joins the table of "Four crates, each with its layer" with layer
`adapter`, `publish = false`, and the role "the intake spool: one SQLite file that producers append deliveries
to, read and acknowledged through the `Intake` port". Its directory name carries `intake`, so the measures'
path globs for `burst_intake` and `oldest_pending_age` take it. It depends on `tod-core` and the workspace's
`rusqlite` line alone, and its tests take `rusqlite`'s `hooks` feature as a dev-dependency to count and refuse
commits. The lock file gains the crate's own entry and no external crate. Its `src/` holds one port
implementation, `impl Intake for IntakeSpool`, reads no environment variable and installs no engine hook
outside its test module. Every other line of the replaced entry stands.
