# The crate tod-destination-file, weighed against a mirror and a test directory
Area: File destination

This entry replaces the crate count in "`tod-blob-fs`; six crates". With the intake spool and file destination, the workspace holds eight crates.
`crates/tod-destination-file` joins the table of "Four crates, each with its layer" with layer `adapter`,
`publish = false`, and the role "the file destination for tests". It also replaces one statement of "A model
request is a trace entry whose payload is a manifest blob": that the two dev-dependencies `tod-core` and
`tod-kernel` serve `crates/tod/tests/acceptance.rs` alone. `crates/tod/tests/publisher.rs` uses both as well.
That entry's statement that no build of the `tod` binary outside its tests compiles them stands, since the file
destination is a dev-dependency beside them. Every other line of the replaced entries stands.

The workspace gains one crate, `crates/tod-destination-file`: layer `adapter`, `publish = false`,
`#![forbid(unsafe_code)]`, with `tod-core` as its one dependency. It was weighed against a mirror of the
in-memory destination that copies its writes to a file, and against a destination written inside a test
directory of the package `tod`. A grader reads the file that the destination itself appends to, so the lines must
be the destination's own record and not a copy; and an adapter outside a crate of its own owes no conformance
case, where this one passes the port's suites under its crate's `conformance::destination::`.

The package `tod` takes the crate as a dev-dependency, beside `tod-core`, `tod-kernel` and `serde_json`. The
wired test `crates/tod/tests/publisher.rs` is the one file that names it, so the test builds by default, as the
grader runs it (`cargo test -p tod -- publisher::uncertain_write`), and the binary's normal build compiles no
test adapter. `cargo machete` reads the package's `tests/` and reports nothing, so the dependency stands under
no ignored list. The lock file gains the crate's own block and no package from outside the workspace.

This differs from the issue's text, which has the package take an optional dependency behind a feature
`destination-file`, with `required-features` on a `[[test]]` table of the wired test. That form stood on this
ticket's branch first, with the feature on by default so that the grader's command built the test. Cargo's
`unused_dependencies` lint warns on an optional dependency that no target of `src/` names and has no allow for
one dependency, so the manifest set the lint to `allow` for the whole package, and the default feature put a
test adapter into the binary's normal build. The manifest now holds no `[features]` table, no `[[test]]` table
for `publisher` and no `[lints.cargo]` table. The feature and the normal dependency enter with the ticket that
first names the adapter from `src/`.
