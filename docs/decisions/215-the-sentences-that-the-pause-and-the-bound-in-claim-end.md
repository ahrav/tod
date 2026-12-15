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
- "`alert kind=stale|pending|pause subject=.. onset_ms=.. recorded=yes|no`" and "An alert's kind is `stale` for
  `StaleIntake`, `pending` for `OldWork` and `pause` for `Pause`, and its subject is the source's name or `store`"
  of `71-the-command-line-its-exit-statuses-and-its-lines.md`: `tod status` also prints `alert kind=restarts` for
  `RestartBound`, whose subject is the task id's 32 lowercase hexadecimal digits and whose `onset_ms` is the task's
  creation time. The other kinds keep their words and subjects.
- "`alerts` holds the pause's alert first, then each source's stale-intake and old-work alerts in name order" of
  `71-the-operator-s-value-types-stand-in-the-kernel.md`, with the read order of the same paragraph: behind the
  sources the read walks every page of `DueIndex::ClaimableFrom` through `at`, `alerts` ends with one restart alert
  for each due task at the bound in the index's order, and the read then looks up the note of each alert. The read
  still commits nothing and calls no `scan`.
- "The level 1 form of `Task` is the form that landed with ticket 174" of
  `190-each-record-kind-has-its-own-stored-form-level.md`: the level 1 form of `Task` is ticket 174's with
  `grants_since_step` behind `woken` and ahead of the four common fields, as
  `215-task-s-count-of-grants-joins-its-level-1-shape.md` has it.
- "among the kernel's verbs none writes a row that `claim` refuses for good" of
  `82-a-seeking-pass-reads-behind-a-full-page-of-refused-claims.md`: the eighth grant of a task with no committed
  step between writes a row that `claim` refuses until an operator's cancel or a committed step under the last
  grant's token. The seek's cursor reads behind such rows. `Kernel::next_work` reads one page of the claimable index
  with no cursor, so a caller of `next_work` alone reads nothing behind a full page of them.
- "another worker's claim returns `LeaseHeld` then and is granted once the clock passes it" and "The holder's own
  claim is granted again with a new token" of `11-the-reference-kernel-s-verb-bodies.md`, with "while the holder's
  own claim is granted at once" of the same bullet, and "is granted one millisecond past it" of
  `57-lease-renewal-the-work-queue-the-wake-context-and-a-cancel-t.md` with its repeat under "Renewal keeps the
  grant": the expiry ends the `LeaseHeld` answer alone. The store's pause answers `Paused` ahead of it, and a count
  at the bound answers `RestartBound` to the holder's own claim and to another worker's past the expiry.
- "which reads the task again and commits under the task's version alone" of
  `27-the-role-steps-share-one-set-of-rules-and-the-pump-is-the-fi.md`: a grant's commit also checks the store's
  scope row, beside the task put's expected version.
- "the kernel's verbs also put notes (`raise_alerts` and a budget refusal's alert)" of
  `79-what-a-verb-puts-notes-trace-entries-and-the-spend-row-and-n.md`: `claim` also puts a note, the restart
  alert's, beside those writers.
- "the alert kinds' 1 to 4" of `81-sandbox-and-compute-join-the-wiring-and-a-call-note-s-id-is.md`: the alert kinds'
  codes run 1 to 5, and they still stand apart from the call codes 16 and 17.
- "every other field as read, its holder, expiry and token among them" of
  `174-one-stored-bit-on-the-task-turns-a-park-behind-a-settlement.md`, of a park's put behind a set bit: the
  park, a committed step, stores `grants_since_step` as 0 and every other field as read. A settlement still carries
  the count it read.

The rustdoc lines that list the verbs which read the store's row, in the kernel's gate module and its status
module, the doc of the rig's class of refused answers, and the first paragraph of `claim`'s doc, which states that
the expiry ends `LeaseHeld` alone, name `claim` in the same change.
