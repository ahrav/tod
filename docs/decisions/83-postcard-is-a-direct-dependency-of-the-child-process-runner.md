# `postcard` is a direct dependency of the child-process runner
Area: Workspace

`tod-runner-child` names `postcard` 1.2 (resolved 1.2.0, default features off, feature `alloc`) with the core's
own line, since a frame's body is the core's `postcard` form of one `RunRequest` or one `RunReply`, and the
adapter encodes a frame with `postcard::serialize_with_flavor` into a buffer of its own that refuses a body
byte past the frame bound, and decodes a body with `postcard::take_from_bytes`; the test peer's report travels
in a `postcard` tuple as well.
The run's values carry their `serde` derives in the core, so no source file of the crate names `serde` and the
manifest holds no `serde` line.

`cargo tree -p tod-runner-child -e normal,build` on the aarch64 host counts 10 crates under `postcard` (`cobs`,
`thiserror`, `thiserror-impl`, `serde`, `serde_core`, `serde_derive`, `proc-macro2`, `quote`, `syn`,
`unicode-ident`) and 19 crates beyond the workspace's own in the crate's whole graph. Each of them stands in the
core's graph already, so the direct dependency adds no crate to the graph and none to `Cargo.lock`. Each of the
eleven is licensed `MIT OR Apache-2.0`, and `unicode-ident` adds `Unicode-3.0`. `cargo deny check` under the
campaign's policy reports advisories ok, bans ok, licenses ok and sources ok at this change.
