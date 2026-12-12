# Operations are compared whole at every observation point
Area: Invariant tests

This entry extends three bullets of "What the cases check beyond decision 11's rows": the kill-cut checks of
`handled_mark_shares_transaction` and `two_workers_kill_one_other_finishes`, the one-task cases of I2 with the
first-attempt read of `kill_around_accept_never_duplicates`, and the cuts of the Dispatched sweep of
`late_receipt_settles_after_cancel`, together with the kill runs of "The seed and the kill sweep". Each of those
bullets judged a stored operation by its destination, its task, its compartment or its hash, one field at a
time, so each review round found one more kernel that stores a wrong row and corrects it in a later commit.
One rule replaces the series for operations.

At each observation point, every stored operation that the case can see is compared, field by field, with what
the case already knows of it, and the set of stored operations is exactly the expected set. The fields are the
id, the task, the scope and the compartment, the destination, the payload hash of the wording requested there,
and the state and receipt where the case's script fixes them at that point. The id is the one a verb returned
for that request, or the one the observer first read for that task and destination in the same run; it is
never derived and never chosen by the kill index.

- The fixture holds the expected operations of the run, one for each task and destination that the case
  declares before its first request or step. The observer's reads of operations (`rows` of the operation kind
  and `row` of an operation key, so `operations`, `operations_of`, `operation_at`, `continued`,
  `operations_placed`, `stands` and the snapshots) judge every stored operation against them. A row matches the
  expected operation that holds its id, or the one of its task and destination that holds no id yet, which
  records the row's id at that first sight. A row that matches none, a second row for one expected operation, a
  field that differs, and the absence of a row seen earlier each fail at that read. Operation rows are never
  deleted, so a row seen once stands at every later read.
- After each `request_effect` of the I2 and I6 cases (`first_attempt`, the successor's requests in `succeed`,
  the requests and the repeat of `distinct_actions_keep_distinct_ids`, and both holders' requests in
  `stale_fence_refused`), the returned id is compared with the one held for that task and destination, and the
  store is judged at once. A new or `Intended` row takes the wording's hash and stands `Intended`; a marked row
  keeps its hash and state. The killable worker's request is judged where it returns `Ok`, since the call has
  then committed.
- After each `commit_step` whose effect the handled-mark and two-workers cases request, the row of that step
  stands from then on and the store is judged at once.
- The script fixes the state after each asserted `dispatch`, `reconcile` and `record_receipt`, at each
  `stands`, and where a case reads the state it chose its branch by. A dispatch of the killable worker, or one
  that meets a fault, leaves the state open until the observer reads it.
- `handled_mark_shares_transaction` asserts, at the bind, at the cut and during and after recovery, that every
  event it reads names first the fixture finding of its delivery key, and that the stored events are exactly
  one for each pushed delivery key, with no further row. These two checks are the ones that left the case when
  it moved from subjects to fixture delivery keys, restored.

The rule covers operations only. Waits, events and tasks keep the checks the bullets above name, with the two
event checks of the handled-mark case as the one addition. A verb that writes a wrong row and corrects it before
it returns is observed only at a kill cut between its two commits: the kill sweeps reach that cut for each verb
of the killable worker, and every other verb call is observed after it returns.
