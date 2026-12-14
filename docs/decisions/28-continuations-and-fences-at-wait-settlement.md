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
creation, the reference kernel takes one further look for a stored completion, and its commit carries the
lease's fence (`170-the-further-look-settles-under-its-verb-s-fence.md`): behind another worker's claim the
store refuses that commit and the wait stays `Open`, and a host's `settle_wait` settles it later in a commit
with no fence. The oracle distinguishes a settlement with no fence that the creating verb makes from the first
commit of the verb (`Flight::opened`, `Rules::opened`, `settles_opened_wait`). Since decision 170 this
exemption fires for no commit of the reference kernel, and while it stands the oracle passes a kernel that
drops the look's fence. It stays until the ticket that removes it. Omitting a fence from a creation commit
does not exempt it from the stale-lease check.

When an intake-health answer disagrees with the oracle, the failure identifies the source and the returned
answer alongside the cursor and store time used to judge it. The push and acknowledgment log alone does not
explain a staleness verdict.
