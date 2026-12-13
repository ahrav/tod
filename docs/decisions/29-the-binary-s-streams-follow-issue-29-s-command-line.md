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

No case of `tests/replay.rs` runs a failing case while standard error refuses writes. Its case
`one_report_line_in_process_and_none_for_a_refused_command_line_with_standard_error_full` runs the
fixture in process through `cli::run`'s one writer, and on Linux starts the binary with standard error on
`/dev/full` for four command lines that the binary refuses before any run, each with status 2 and no report
line. The binary's run beside a standard error that refuses writes is the passing case
`binary::the_binary_keeps_a_run_s_verdict_where_standard_error_refuses_writes` of `tests/intake.rs`, which
first checks that the device refuses a write; a failed run of the binary beside such a standard error has no
case, since the binary lists no failing case.
