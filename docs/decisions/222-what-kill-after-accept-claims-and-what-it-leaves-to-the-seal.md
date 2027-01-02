# What kill-after-accept claims and what it leaves to the sealed cases
Area: Drills and loads

`kill-after-accept` is the third drill of `tod drill NAME --destination test --json` (invariant 2, faults `crash`
and `duplicate`). Its line holds `"invariants":["I2"]` and `"faults":["crash","duplicate"]`, its named predicates
are `i2_a` and `end_operations`, and its end condition is `end_operations` with no planned task rows. It plays in
the world of `221-a-drill-s-directory-and-its-world.md`, whose kernel sends through the hooked form of
`222-the-file-destination-s-hooked-form-what-it-records-and-where.md`.

Its schedule, drawn from the seed before the first step, holds `held_ms`, 0 to 30,000 ms, and `past_ms`, 1 to
30,000 ms. The script: one arrival is appended, taken in and bound, which makes one task. The drill writes the
marker file and starts the holder of `222-the-holder-the-hidden-word-its-three-arguments-and-the-marke.md` with the
store clock's reading. The holder claims the task, requests one effect to `test` and dispatches it; the hook's
closure reports the accepted and synced write on the holder's standard output and blocks. The drill reads that
line, kills the holder with `SIGKILL` and waits for it. The next snapshot must hold one operation, `Dispatched`
with no receipt, and the sink's line under its id. The drill then moves the store's clock to `held_ms` past the
holder's claim, at most the lease's expiry, where the successor's `claim`, the world's kernel with another worker
id, must answer `LeaseHeld`, and the script ends there otherwise; then to `past_ms` past the expiry, where its `claim` takes the lease and its `dispatch`
must answer `Confirmed`, and the hook's record from that claim through the dispatch must hold one lookup or more
of that operation's id and nothing else. The lost answer follows under the successor's lease: a second effect is requested, the hook is armed,
and the first `dispatch` must answer `Unknown`, the second the error `OutcomeUnknown`, and `reconcile` must answer
`Confirmed`; the hook's record from the arming must be one `deliver`, its `Synced` and one `lookup`, the first
`dispatch` must leave the `deliver` and its `Synced` and the retry must add no call. The last snapshot's sink must
hold one line of each of the two operations and its destination log one send of each, in that order. After each
step a snapshot goes to the judge, also after a step whose verb failed and before the script ends on it. The
take-in is the one function the drill shares with `cancel-wait`, `cancel_wait::taken_in`: this drill calls it
with `read_error` true, which reads that snapshot behind a take-in that failed, and `cancel_wait::taken` calls it
with `read_error` false, so an error of a `cancel-wait` take-in ends the script ahead of any snapshot and one
snapshot follows it, as on the branch of ticket 221. The case
`an_intake_error_in_a_cancel_wait_run_is_followed_by_one_snapshot_as_on_ticket_221s_branch` holds that order by
its tally. The
snapshot after the kill is the first that holds the holder's operation, and its
destination log already holds the holder's reported send. The drill derives that send's id from the one task
that the snapshot ahead of the kill holds, so one snapshot behind the kill judges the cut whatever id `bind`
returned, and it keeps that task's id beside the derived send. The snapshot's destination log takes its sends from the
holder's reported write and the hook's `deliver` calls, in that order. Before dispatch the stored task must name
the successor, with the returned expiry and fencing token. That token must exceed the dead holder's token. The
retry of the second effect must preserve the entire versioned `Unknown` row, including its absent receipt.
The case `recovery_rejects_a_retry_that_changes_the_unknown_record_or_its_version` holds the comparison behind the
retry: it leaves both scans of the snapshot behind the first `dispatch` alone, changes the row's state or its
version alike in both scans of the snapshot behind the retry, and reads the retry's answer `OutcomeUnknown`, a
missed answer and no `reconcile`.

The facts as the script reads them: *unseen* stands until the holder reported its write, signal 9 ended it, and
the snapshot after the kill held one operation, `Dispatched` with no receipt, with one line under its id in the
sink (`drill::kill::unseen`, whose table the case
`the_fault_is_seen_only_for_a_reported_write_ended_by_signal_9_and_held_unanswered` holds); a holder that returned
from its dispatch exits 0 with no report, which leaves the fault unseen and prints `invalid`, and so does a holder
that could not start or reported nothing. An unseen fault ends the script after the snapshot that follows the
holder's end, before any step of the successor, and the drill runs no end condition, so the line reads `invalid`
unless a step check found a violation; the unit case
`a_holder_that_returned_from_its_dispatch_reads_invalid_and_plays_no_successor` holds it for a holder whose
dispatch confirmed its write, and
`a_holder_that_ended_after_its_sync_with_no_signal_9_reads_invalid_and_runs_no_end_check` for one that ended
inside its closure and left the operation `Dispatched` with its line held. The operation's `created_at` is the reading the drill gave the holder.
An id of `bind` that differs from the kept id of the one task stored ahead of the kill is refused behind the
witnessed cut and ahead of the choice whether the successor is played. The refusal ends the script with no error,
under the control as under the played recovery, so the end condition judges the snapshot behind the kill and the
line reads `fail` with `I2.m` and `I2.i`; it sets no fact, so *missed* stays clear. The cases
`a_bind_that_returns_another_id_than_the_stored_tasks_reads_fail_with_the_cut_witnessed`, for an id that has no
row, and `a_bind_that_returns_the_id_of_another_task_that_has_a_row_reads_fail_with_the_cut_witnessed`, for the id
of a second task under both recoveries, hold it.
*missed* holds where the snapshot after the kill holds no row of the stored task, where the successor's first
claim did not answer `LeaseHeld`, its dispatch did not answer
`Confirmed`, its record holds no lookup or anything other than a lookup of the operation (`drill::kill::resent`),
a sum of a reading and an offset passes `u64`, or an answer, a record or the last snapshot's lines and sends of
the lost write depart from the list above. `drill::kill::missed` judges the answers behind the kill together,
and the case `the_script_misses_where_one_answer_behind_the_kill_differs_from_the_expected_one` holds its table,
one row for each answer that departs alone. The following cases exercise the successor behind a holder that unwound
inside its closure in the case's own process, which leaves the stores and the sink as a killed holder does:
`the_successor_reads_lease_held_at_the_expiry_and_takes_the_lease_one_millisecond_past_it` at the schedule's two
edges, `a_successor_whose_early_claim_is_granted_reads_fail_and_takes_no_later_step`, and
`a_second_send_of_the_killed_write_reads_fail_by_the_call_log_alone`. The control, `Recovery::Left`, plays the
kill and leaves the successor and the lost answer out: the operation stays `Dispatched` and its line is held with
no confirmation, so the control reads `fail` with `I2.m` and `I2.i`. The case
`kill_after_accept_without_its_successor_reads_fail_with_i2_m_and_i2_i_at_four_seeds` holds it at the seeds 0 to 3.

What counts as a line of the sink: the snapshot holds a complete line as a held write only in the form the file
destination writes, with every field present, in the destination's order, with its delimiters and its lowercase
hexadecimal values, so that the line equals, byte for byte, the line the destination writes for the key, the
payload and the receipt it holds, as `221-a-drill-s-directory-and-its-world.md` states. Every other complete line
fails the snapshot and with it the drill's step. The one line under the killed operation's id and the two lines
of the last snapshot are therefore whole writes of the destination; a line that holds the right key and receipt
and lacks a field, or holds one uppercase digit, fails the snapshot. The case
`a_line_short_of_the_destinations_whole_form_fails_the_snapshot` rewrites the held line each way and reads a
failed snapshot for each. The reading stands in `drill::world::held_write`, which builds the destination's line
from the parsed fields and compares; the destination's crate offers no reading of one line, since that
comparison is the shorter form.

What it claims: over the record store, the blob store and the file on disk, a write that a destination accepted
and synced before a kill of its sender is confirmed by at least one lookup of that operation by the successor.
The successor takes the task only past the dead lease by the store's clock and never resends the write.
A write whose answer was lost reads `Unknown`, takes no
second send from a repeated `dispatch`, and is confirmed by a reconcile. Each accepted write stands as one line of
the sink and is sent once. The case `at_seeds_0_to_11_a_killed_holders_write_is_confirmed_by_lookup_and_sent_once`
holds it at the seeds 0 to 11.

What it leaves to the sealed cases of `crates/tod-core/tests/invariants.rs` and to other cases:

- The late receipt after a cancel of invariant 2. The drill cancels no task; the sealed case
  `late_receipt_settles_after_cancel` holds the receipt that lands after a cancel.
- A power cut. `SIGKILL` ends the holder and leaves the file and the stores in the kernel's page cache, so a line
  that was written and not synced still stands after the kill. The drill claims nothing for a power cut, under
  which such a line may be lost; the hook's record of each sync, which DR-9's cases read, is the observer that the
  closure runs after the sync.
- A kill while an effect that a run requested through the service's loop stands `Dispatched`. The holder requests
  its effect through the kernel's verbs directly; the loop's path returns with the first scope that is granted a
  destination.
- The implemented claims under the drill stay as they stand: a first send commits the operation `Dispatched`
  before the one `deliver` call, and a later `dispatch` looks the write up before any resend (the case
  `publisher::uncertain_write`, which kills no process); one held write is one line, synced before its receipt
  returns (the destination's suites and unit cases).
- An open after a kill. The successor is the drill's own kernel over the handles the world opened before the
  holder started, so no store or sink is opened after the kill; `crates/tod/tests/serve_kill.rs` holds the
  service's starts after a kill.
- A kill inside the append. The one cut stands after the line's sync, so a kill that leaves a partial last line,
  which the sink does not repair, is not played.
