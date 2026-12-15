# Continuations and fences at wait settlement
Area: Simulation rig

This entry replaces the step-ending rules of
`27-the-two-call-rules-judge-a-step-s-one-commit-and-a-registrat.md` and
`28-the-oracle-after-each-change.md`. The other rules in those entries still apply, the fence rule among them:
the oracle judges `i6_c` with the verb's lease wherever the calling slot's verb in flight is fenced.

The step mark records the ending the caller requested. When a continuing step handles an event, the oracle
requires a wait or effect for that task. A finishing step can handle its last event without creating more
work. Reading the ending from the resulting task would let a faulty commit change both the state and the
answer the oracle expects.

Wait creation needs the worker's lease, and so does every commit the creating verb makes. After creation, the
reference kernel takes one further look for a stored completion and settles the wait under its verb's fence
(`170-the-further-look-settles-under-its-verb-s-fence.md`): behind another worker's claim the store refuses
that commit and the wait stays `Open`, and a host's `settle_wait` settles it later in a commit with no fence,
outside the creating verb. The engine exempts no settlement: every applied commit of a verb under a lease
reaches the oracle with that lease's fence, and I6.c judges it. A settlement with no fence that the creating
verb makes behind another worker's claim fails the run under I6.c at that commit.

When an intake-health answer disagrees with the oracle, the failure identifies the source and the returned
answer alongside the cursor and store time used to judge it. The push and acknowledgment log alone does not
explain a staleness verdict.
