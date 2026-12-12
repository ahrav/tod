# Role claims recheck runnable state on each attempt
Area: Simulation rig

This replaces the claim rule in `27-the-role-steps-share-one-set-of-rules-and-the-pump-is-the-fi.md`
and the claim's `Moved` classification in `27-the-role-core-s-error-classes-come-from-the-reference-kernel.md`.

The role selects a pending or running task from a snapshot. Another worker can park that task after selection,
including between a claim's read and its commit. The role calls `Kernel::claim_runnable`, which checks the
state on each attempt and commits against the version it read. A park that wins the race leaves the task
waiting with its original holder and token. The role classifies `IllegalTransition` as `Moved` if it then
observes a waiting, done or cancelled task. General callers retain `Kernel::claim` for takeover of parked work.
