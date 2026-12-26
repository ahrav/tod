# The in-memory sandbox case's rules stay in each adapter's own file
Area: Ports

This entry amends `77-the-sandbox-runs-jobs-on-compute-instances-and-declares-reco.md` in one sentence. That entry
lists five groups of rules that the sandbox trait alone can set up and that stand only in
`conformance::sandbox::in_memory`, and says of them: "They move into the shared suite with the first real sandbox
adapter, beside the rules that need the in-memory controls." `tod-sandbox-unit` is that adapter, and the rules
stay where they are. Its own case, `conformance::sandbox::unit_directory`, asserts each group over its own value:

- a workspace and a cache are live with no job;
- a repeat answers `Duplicate` before its command is judged, across instances and after either instance ended;
- an ended or never-issued instance is refused, and so is a byte 0 of another version followed by a later version
  byte, each leaving the id free;
- a log read and a submit out of reach answer `Unavailable` where a reached authority would refuse;
- log reads at nonzero offsets return the known output.

The move would change `crates/tod-core/src/ports/sandbox.rs` and the case `conformance::sandbox::in_memory`, which
stands under a judged prefix. Such a change takes a ruling on a built form of its own. The guarantee of the
amended entry is kept: a rule that the adapter breaks fails the adapter's own case, as a run with each rule's
wrong build showed.

The cost is one more copy of the rules, and a further adapter that omits a group passes the shared suites. The
move comes back with a second real adapter of the sandbox port, or with a fault of `tod-sandbox-unit` that the
in-memory case's rules would have caught and its own file did not. Every other sentence of the amended entry
stands.
