# Continuations and fences at wait settlement
Area: Simulation rig

This entry replaces the step-ending and fence-attribution rules of
`27-the-two-call-rules-judge-a-step-s-one-commit-and-a-registrat.md` and
`28-the-oracle-after-each-change.md`. The other rules in those entries still apply.

The step mark records the ending the caller requested. When a continuing step handles an event, the oracle
requires a wait or effect for that task. A finishing step can handle its last event without creating more
work. Reading the ending from the resulting task would let a faulty commit change both the state and the
answer the oracle expects.

Wait creation and completion use different authority. The worker needs its lease to create the wait. After
creation, the kernel can find a stored completion and settle the wait against the current record versions,
even if another worker has claimed the task. The oracle distinguishes that settlement from the first commit
of the verb; omitting a fence from a creation commit does not exempt it from the stale-lease check.

When an intake-health answer disagrees with the oracle, the failure identifies the source and the returned
answer alongside the cursor and store time used to judge it. The push and acknowledgment log alone does not
explain a staleness verdict.
