# The binary's streams follow issue 29's command line
Area: Simulation rig

This corrects `28-the-engine-preserves-role-evidence-across-a-panic.md` for the streams of the binary `tod-sim`,
and that entry keeps its bytes. Issue 29 owns the binary: its command line, its seed list, its statuses and its
one writer, as `29-the-tod-sim-binary-its-command-line-and-the-seed-list.md` states. `cli::run` takes one writer,
and the binary passes standard output. A refused command line writes its reason and the usage line there, and a
failed run writes its failure text there behind its report line. So a refusal leaves no report line on standard
output, and a failed replay's standard output starts with the report line and holds the failure text behind it.

The command line writes nothing to standard error. The engine writes its banner there, and outside unit tests
that write drops its error, so a standard error that refuses writes changes neither a run's verdict nor the
binary's exit status: ticket 28's banner rule stands. The diagnostic case `engine::tests::nested_panic_fixture`
stays outside `cases::all`, so the binary refuses its name with status 2; `tests/replay.rs` runs the case through
`cli::run` in process with a case list of its own, and its assertions on the streams read the contract above.
