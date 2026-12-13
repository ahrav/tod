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
case. The unit test of that name runs it at the seed that `TOD_SEED` gives, and `crates/tod-sim/tests/replay.rs`
runs it in process through the library function `cli::run` with a case list that holds it, at the seed that
`--seed` gives. Both use the case runner's report line, digest and failure text; the unit test fails and
`cli::run` returns status 1 when the nested role panics. The failure text prints both replay lines, and the
test's line is the one that replays the fixture: the binary resolves `--case` against `cases::all()` alone and
answers the fixture's name as an unknown case. The diagnostic stays out of the graded case list so ordinary
sweeps do not run it.

The exact test name `engine::tests::opaque_panic_fixture` selects the opaque-payload panic, whose payload's own
destructor panics, in the unit tests alone: its payload type stands in the test build, so the binary refuses the
name as an unknown case, and only the failure text's libtest line reruns it. The engine's other failure
fixtures, a check that fails at step 5, a check that fails inside a nested step and the edited I1.b value
judged through `evaluate`, rest on test-only hooks or a direct call; their tests check the form of the two
replay lines and claim no replay.
