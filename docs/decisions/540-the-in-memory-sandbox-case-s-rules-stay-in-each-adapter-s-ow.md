# The in-memory sandbox case's rules stay in each adapter's own file
Area: Ports

This entry amends `77-the-sandbox-runs-jobs-on-compute-instances-and-declares-reco.md` in one sentence. That entry
lists five groups of rules that the sandbox trait alone can set up and that stand only in
`conformance::sandbox::in_memory`, and says of them: "They move into the shared suite with the first real sandbox
adapter, beside the rules that need the in-memory controls." `tod-sandbox-unit` is that adapter, and the rules
stay where they are. Its own case, `conformance::sandbox::unit_directory`, asserts each of the five groups over
its own value.

The move would change `crates/tod-core/src/ports/sandbox.rs` and the case `conformance::sandbox::in_memory`, which
stands under a judged prefix. Such a change takes a ruling on a built form of its own. The guarantee of the
amended entry is kept: a build of the adapter that breaks a group fails the adapter's own case, as one wrong build
for each group showed.

The cost is one more copy of the rules, and a further adapter that omits a group passes the shared suites. The
move comes back with a second real adapter of the sandbox port, or with a fault of `tod-sandbox-unit` that the
in-memory case's rules would have caught and its own file did not. Every other sentence of the amended entry
stands.
