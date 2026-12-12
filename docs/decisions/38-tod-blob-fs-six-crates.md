# `tod-blob-fs`; six crates
Area: Local blob store

This entry replaces "`rusqlite` with the engine compiled in; five crates", whose crate count is five: the
workspace holds six. `crates/tod-blob-fs` joins the table of "Four crates, each with its layer" with layer
`adapter`, `publish = false`, and the role "the local blob store". It depends on `tod-core` and `rusqlite`
alone, takes `rusqlite` from the workspace's one declaration with no feature of its own, and adds no package
to `Cargo.lock` beyond itself; its tests take `rusqlite`'s `hooks` feature as a dev-dependency, so a test
installs the commit hook, the log hook, the progress handler and an authorizer on a connection it hands to
`adopt`, and its `limits` feature, so a test lowers the length limit on such a connection and an oversized
payload is `Refused`. The crate
root sets `#![forbid(unsafe_code)]`. Every other line of the replaced entry stands.
