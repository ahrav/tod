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

The exact test name `engine::tests::nested_panic_fixture` selects the same diagnostic case in the unit test
and the binary. The test reads `TOD_SEED`; the binary reads `--seed`. Both use the case runner's report line,
digest and failure text, and both exit unsuccessfully when the nested role panics. The diagnostic stays out
of the graded case list so ordinary sweeps do not run it.
