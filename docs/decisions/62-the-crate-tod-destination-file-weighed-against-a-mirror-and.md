# The crate tod-destination-file, weighed against a mirror and a test directory
Area: File destination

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
`[lints.cargo]`, with a comment that names the test. The lock file gains the crate's own block and no package
from outside the workspace.
