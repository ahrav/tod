# The sentences that the pause and the bound in claim end
Area: Kernel verbs

`215-claim-refuses-under-the-store-s-pause.md` and `215-claim-refuses-a-task-at-the-restart-bound.md` make these
published sentences false. Each is quoted and ends here; the landed files keep their bytes.

- #53's "A paused store still claims tasks and commits steps": a paused store claims no task. It still commits
  steps, and a lease granted before the pause renews.
- #53's property "A pause changes no other verb", where it names claims: the store's pause changes `claim`, which
  answers `Paused`. It still changes no other verb that the property names.
- #72's answer "no and nothing" to its question "Should a pause stop a worker's claims and a run's model and tool
  calls ..., and what bounds a task's restarts?": the store's pause stops a worker's claims, and `RESTART_BOUND`,
  8 grants with no committed step between them, bounds a task's restarts. A run's model and tool calls under a
  pause return with the first run that makes one.
- #82's "`claim` does not refuse under a pause": `claim` refuses under the store's pause.
- "No other verb reads a pause" of `70-bind-and-the-dispatch-mark-honor-the-store-s-pause.md`, which
  `186-the-denial-read-names-a-pause.md` narrowed once, and, of the same file, "intake, claims, steps, waits,
  effect requests, receipts, `reconcile`, `cancel_task` and `read` run as before", where it names claims: `claim`
  reads the store's pause. It reads no pause of the task's chain.
- "In this increment `claim` takes no pause into account" of `82-a-pause-stops-no-worker-in-this-increment.md`:
  `claim` takes the store's pause into account.
- "claims and the worker's relay continue as in the original decision" of
  `82-either-worker-entry-point-requires-pause-enforcement.md`: claims stop under the store's pause; the worker's
  relay continues as in the original decision.
- The sentence of `27-the-role-core-s-error-classes-come-from-the-reference-kernel.md` that "`claim`, `dispatch`
  and an `intake` of one chunk refuse before any commit of the call", where it names `claim`: the first claim of a
  stand at the restart bound that answers `RestartBound` commits the stand's note before it refuses. Every other
  refusal of `claim` still stands before any commit of the call, and the rig's `classify` sorts `RestartBound` as
  refused.

The rustdoc lines that list the verbs which read the store's row, in the kernel's gate module and its status
module, and the doc of the rig's class of refused answers name `claim` in the same change.
