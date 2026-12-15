# What the mutation runs of ticket 191 added
Area: Invariant tests

The mutation stage of this ticket ran cargo-mutants with `.cargo/mutants.toml` over the three files of `tod-core`
that the ticket's diff reaches, `predicates/path.rs`, `predicates/snapshot.rs` and `predicates/mod.rs`, each mutant
judged by the tests of its own package. The run figures stand in the pull request's text. This entry records the
test the runs added and the code that the tool's list leaves out.

**The test the runs added.** `the_read_of_trace_entries_yields_each_stored_entry_in_key_order`, a unit case of
`snapshot.rs`. It stores three trace entries out of key order beside three waits and a source's cursor and requires
that `Snapshot::trace_entries` yields the three in key order, each equal to the entry that `trace_entry` reads by its
id, and that the read yields none on a snapshot that holds no trace entry. Before this case no test of the workspace
called `trace_entries`: the walk reads one entry by its id, and `trace_path_i11.rs` collects its entries by a scan of
the store.

**The code that the tool's list leaves out.** cargo-mutants 27.1.0 generates no mutant inside the invocation of a
`macro_rules!` macro, so the row `TraceEntry: trace_entries, trace_entry(TraceId)` of the snapshot's `reads!` table
has none. The stage wrote the row's two reads out as functions in a scratch copy and replaced each body as the tool
replaces a function's. `trace_entry` answering `None` fails the walk's six unit cases and both controls of
`trace_path_i11.rs`. `trace_entries` yielding nothing passed every test of the package at `4d2ffa19` and fails the
case above. The tool's one replacement of the body of `causal_root`, `Ok(Default::default())`, does not build, since
`Root` holds no `Default`. Each of seven values of the return type in its place (a record root, a legacy root and the
five faults, each with the starting id) fails the walk's six unit cases and both controls.

**Equivalent mutants and timeouts.** None in the three files. Every mutant of the tool that builds there fails a test
of `tod-core` at the head, and no mutant runs to the time limit. The tool's list holds no change of the walk's set
of passed entries, since the insert and the membership test hold no operator that the tool replaces; the probe's
planted defects cover that set, and the pull request's text gives their results.

The file `.cargo/mutants.toml` keeps the test tool alone, and no skip attribute is written.
