# What the mutation runs of ticket 82 added
Area: Worker loop

cargo-mutants over `tod-kernel` whole left eleven mutants alive before this entry's tests: two on the lines of
ticket 82, two in `Kernel::plan_leased`, which the ticket changes, and seven in `trace/mod.rs` and
`tasks/finish.rs`, which it leaves as they were. Four tests hold the first four. Each mutant is told from the
code by a test, so none is listed as equivalent.

- `left - 1` read as `left / 1` in `Worker::take_in`: the scan keeps its count of pages left, so a scan whose
  every page comes back full reads on behind its cursor and the first page waits until a page is short. A leg of
  `take_in_scan_keeps_its_cursor_for_its_counted_pages` reads three counted pages of one event each under a
  paused store, lifts the pause, stores a fourth event, and requires the next take-in to bind the first event.
  This pins the rule of `82-the-take-in-binds-what-was-left-pending-and-retires-a-cancel.md`: a scan ends after
  its counted pages though each was full.
- The `Debug` of `Worker` emptied: `worker_debug_shows_its_limits_and_its_sources` compares the text with the
  limits and each source beside its scan. The text holds those two fields and names no port and no runner.
- `to == TaskState::Waiting && !put` read with `||` in `plan_leased`: a park that puts a wait born `Completed`,
  lists its completion, and meets an open wait of its task under the same id, which a peer stored between the
  plan's two reads, then holds a check and a put of one wait key. The store refuses that commit as invalid and
  the step answers `TooLarge`. The code leaves the check out, the `Absent` put conflicts, and the second plan
  answers from the stored wait. `a_park_that_lists_the_completion_of_a_witness_it_also_puts_conflicts_on_the_wait`
  in `tests/verbs.rs` requires that one conflict on the wait's key and the second plan's answer, `WrongTask`,
  since the listed completion is unbound.
- `transaction.len() > TRANSACTION_BOUND` read with `>=` in `plan_leased`: a finish of exactly 64 entries reads
  its scope rows a second time before it commits. In `tests/verbs.rs`,
  `a_finish_that_fills_the_transaction_bound_commits_after_one_read_of_its_scope` finishes a task that serves a
  finding with 60 and with 61 listed events, 63 and 64 entries, and requires one commit and one read of the
  scope's row in both.

The seven others went to the lead with a test named for each: four guards of `Kernel::read_part` (no case
rebuilds a manifest from an event part or names a part of another compartment) and three readings of the
short-walk rule in `Kernel::protected_check`. They are missed at the lane's base as well. The seven timeouts
(`visit_rows`, `intake`, `completion_of`) change the test that ends a paging loop, on lines this ticket leaves as
they were, and are the same at the base.

cargo-mutants makes no mutant of a match arm where the match has no wildcard arm, so the runs say nothing on the
relay's map from `KernelError` to an end or a refusal; the nine arms that no case judges stay as the pull
request states them.
