# `tod-sim` holds the rig and the benchmark harness, and runs the harness's doc tests
Area: Benchmarks

`tod-sim` holds the simulation rig of the entries under "Simulation rig" and the LIMBO benchmark harness of
the entry above, with its modules `limbo` and `score` in the rig's one module list. This entry replaces the
sentence "The library sets `doctest = false`" of the entry "The crate's rules": the library runs its doc
tests, because the two `compile_fail` blocks of `limbo` are checks that a caller edits neither a `Run`'s
private modes nor an arm's send count, and a check runs in every `cargo test` of the crate as it does in the
landing gate's `cargo test --doc --workspace`. The rest of that entry stands. The crate's dev-dependency
`serde_json` stands outside that entry's rule on dependencies, as dev-dependencies stand outside the layer
check: the rule names what the library depends on.
