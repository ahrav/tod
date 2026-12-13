# The crate tod-destination-file, weighed against a mirror and a test directory
Area: File destination

This entry replaces the crate count in "`tod-blob-fs`; six crates". With the intake spool and file destination, the workspace holds eight crates.
`crates/tod-destination-file` joins the table of "Four crates, each with its layer" with layer `adapter`,
`publish = false`, and the role "the file destination for tests". It also replaces one statement of "A model
request is a trace entry whose payload is a manifest blob", that no build of the `tod` binary outside its tests
compiles `tod-core` and `tod-kernel`: the default feature `destination-file` brings `tod-destination-file`, and
through it `tod-core`, into the package's normal build, while `tod-kernel` stays a dev-dependency. It replaces
that entry's statement that the two dev-dependencies `tod-core` and `tod-kernel` serve
`crates/tod/tests/acceptance.rs` alone: `crates/tod/tests/publisher.rs` uses both as well. Every other line of the
replaced entries stands.

The workspace gains one crate, `crates/tod-destination-file`: layer `adapter`, `publish = false`,
`#![forbid(unsafe_code)]`, with `tod-core` as its one dependency. It was weighed against a mirror of the
in-memory destination that copies its writes to a file, and against a destination written inside a test
directory of the package `tod`. A grader reads the file that the destination itself appends to, so the lines must
be the destination's own record and not a copy; and an adapter outside a crate of its own owes no conformance
case, where this one passes the port's suites under its crate's `conformance::destination::`.

The package `tod` takes it as an optional dependency behind the feature `destination-file`, on by default, and
the wired test `publisher` carries `required-features = ["destination-file"]`, since it names the optional
crate. Only that test names the dependency. `cargo machete` reads the package's `tests/` and reports nothing, so
the dependency stands under no ignored list. Cargo's own `unused_dependencies` lint warns on an optional
dependency that no target of `src/` names, so the package's manifest sets that lint to `allow` under
`[lints.cargo]`, with a comment that names the test. The lint has no allow for one dependency, so the allow
covers every dependency of the package. The allow goes when a target of `src/` names `tod-destination-file` or
when that crate leaves the package's normal dependencies. The lock file gains the crate's own block and no package
from outside the workspace.
