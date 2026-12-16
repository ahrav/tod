# The engine preserves role evidence across a panic
Area: Simulation rig

This replaces the panic and teardown rules in `28-the-engine-runs-one-stack-on-one-thread.md`.
The run and the slot share the slot's witness counts and reported words. A role records each outcome as it
happens. The top frame reads all slots' evidence, including that of a slot whose role was on the stack when
a panic unwound it. The first failure remains the verdict.

One catch covers the banner, the drive and normal teardown. Outside unit tests the banner's write drops its
error, and the binary writes its usage, unknown-case and failure texts the same way, so a refused standard
error changes neither a run's verdict nor the binary's exit status; under `cfg(test)` the banner goes through
`eprintln!`, which libtest captures. During normal execution each pushed arrival's
callbacks drop after its push, behind its push record and outside the engine's lock, so a failed report's
trace holds every delivery the intake holds. Normal teardown drops the roles and held arrivals. If any callback or its
destructor panics, the engine releases the contexts, kernels and wrapper references it owns, and deliberately
leaks any scenario callbacks whose destructors have not started. This includes their captures and any resources
those captures own. Running another user destructor after the catch could lose the first report; running it
during unwinding could abort the process. A double panic within user code, an aborting panic build and an
invalid scenario rejected before the catch are outside the report guarantee.

The exact test name `engine::tests::nested_panic_fixture` names a test fixture, the nested-panic diagnostic
case. The unit test of that name is the fixture's replay target: it is marked `#[ignore]`, so a run of the
suite leaves it unstarted, and started with `--ignored` it runs the fixture at the seed that `TOD_SEED` gives.
`crates/tod-sim/tests/replay.rs` runs the fixture in process through the library function `cli::run` with a
case list that holds it, at the seed that `--seed` gives. Both use the case runner's report line, digest and
failure text; `cli::run` returns status 1 when the nested role panics, and the replay target fails there with
the failure text. The failure text of a fixture prints one replay line, the line of cargo's test harness with
`--exact --ignored`, and no line of the binary: the binary resolves `--case` against `cases::all()` alone and
answers the fixture's name as an unknown case with status 2. The field `replay` of `report::Report` chooses
the form: its default, `Replay::TestAndBinary`, prints both lines, as every other case's failure text does,
and a fixture's `run` sets `Replay::IgnoredTest` on the report it returns. One field on the report is the
smallest form that reaches `cli::run` and `run_case`, which build the text from the report alone:
`report::Case` keeps its three fields, and the engine, the scenarios and the roles keep every signature. The
diagnostic stays out of the graded case list so ordinary sweeps do not run it.

For these two fixtures' reports alone, the one line narrows the sentence of
`25-a-run-is-named-by-commit-case-and-seed-and-its-digest-covers.md` and of
`28-what-a-failing-run-reports.md` that a failure text holds two replay commands; both files keep their bytes,
and the sentence holds for every report whose `replay` is the default. The engine's own report of each panic
is such a report: the report that `execute` returns for the nested panic and for the opaque-payload panic
holds the failure id `panic`, the seed and both commands, and `tests/replay.rs` holds both commands for the
nested panic's own report through `cli::run`.

The two panic fixtures read the seed of the whole test run, and a nested step panics at 31 of the seeds 0 to
63: the nested-panic fixture's at 28 of them and the opaque-payload fixture's at 27. Each fixture is therefore
two tests. The suite's case, `the_nested_panic_fixture_passes_or_panics_with_its_planned_detail` and its
opaque twin, runs in every run of the crate's tests, and its expectation follows the seed: the run passes, or
it fails with the id `panic` and the fixture's payload text, and any other failure fails the case. The replay
target keeps the fixture's name, the name that a failure text prints, and gives one verdict for one seed: it
fails with the failure text where the run at `TOD_SEED` fails and passes where that run passes. Each test's
verdict is a function of the seed alone, with the process arguments and nextest's variable `NEXTEST` unread:
the cases on the fixtures start their children with that variable set and with it removed and hold the same
results, and they hold that a run of more tests and a runner that names each test start no replay target.

The exact test name `engine::tests::opaque_panic_fixture` selects the opaque-payload panic, whose payload's own
destructor panics, in the unit tests alone: its payload type stands in the test build, so the binary refuses the
name as an unknown case, and the failure text's one line, with `--ignored`, reruns it. The engine's other
failure fixtures, a check that fails at step 5, a check that fails inside a nested step and the edited I1.b
value judged through `evaluate`, rest on test-only hooks or a direct call; their tests check the form of the
two replay lines and claim no replay.
