# The spool's last close syncs behind every completed truncation
Area: Intake spool

This entry builds ticket 470, an addition under the specification of durable intake (issue 53, package 2) behind
issue 456, by the ruling that the lead gave on 22 December: the last close of a sole owner's spool syncs the log that
its truncating checkpoint emptied behind every statement that answered complete, whatever the restore of the busy
timeout answered, through a function that the handle keeps. It narrows
`456-a-sole-owner-s-last-close-empties-the-spool-s-log.md`, which keeps its bytes; the sentences that this change
makes false stand below, each quoted whole with what holds now. No public item, port, record type, stored form, error
value, error text or statement changes.

## The form

All of it stands in `crates/tod-intake-spool/src/lib.rs`.

- `checkpoint` keeps its signature and every answer. Its body is two private functions called in turn.
  `run_checkpoint` reads the busy timeout, runs the statement under its busy handler, restores the timeout and
  returns the statement's answer beside the restore's result. `checkpoint_answer` is the landed match of the two.
- The drop of `IntakeSpool` calls `run_checkpoint` with `truncate_sql`, not patient. Where the statement answered
  `Checkpoint::Complete`, the drop opens `spool.db-wal` by its path and calls the handle's sync on it inside the
  gate; an error of that open or sync sets the mark where the entry's `lowered` is set. It then gives the answer of
  `checkpoint_answer` to the entry as before, so the restore's error reaches `Indexed::meets` behind the sync.
- The handle's sync is the private field `log_sync` of `IntakeSpool`, a plain function pointer. `admit_as`, which
  builds every handle, sets it to `File::sync_all`, and a case of the crate sets a function of its own, as the cases
  set `truncate_sql`.

## Every end of the last close's statement, and the sync behind it

| End | The log | Before | Now |
|---|---|---|---|
| No statement runs: the read of the busy timeout fails or the busy handler is not installed | as it stood | no sync | no sync |
| `Held`: a row other than 0, or the engine's busy or interrupt code | its bytes | no sync | no sync |
| `Failed`: another error | its bytes | no sync | no sync |
| The row 0, and the restore passes | 0 bytes | the sync | the sync |
| The row 0, and the restore fails | 0 bytes | no sync | the sync, then the restore's error to the entry |

One place of `run_checkpoint` answers complete, and the drop's open and sync follow both of its ends. The three other
callers of `checkpoint` (`run` at a full log, `copy` at the threshold, the first open's `empty_log`) run the same
statements and get the same answer for every pair of the statement's answer and the restore's result; no line of
their call sites changes.

The table is for a spool in the write-ahead mode, which `create` sets. The last of the stated limits gives the end of
a file that an outside client has put in the rollback journal mode.

## What a caller sees

The arm of a completed statement beside a failed restore is all that changes for a caller:

- Where the open and the sync pass, the entry gets the restore's error through `meets`, which marks the file only
  where a lowered commit stands on it and the error is the engine's I/O error, as before.
- Where the open or the sync fails, the mark is set where `lowered` is set, and `meets` then reads the restore's
  error by the same rule. Before, this arm opened and synced nothing. With the mark set, a handle that joined through
  the entry inside the close answers `Unavailable` with the closed handle's text at its next call, and an open
  answers `Failed` at "find the spool's log clear of a failed sync" until the entry leaves.

## The cases

In `crates/tod-intake-spool/src/tests/unsynced.rs` a function of the test module stands in `log_sync` in the first
three cases and in the fifth. It keeps the log's length at each call, so the list of lengths is also the count of calls, and then syncs
the log or answers an error.

- `a_sole_owner_s_last_close_syncs_the_emptied_log_once_and_a_failed_sync_marks_a_lowered_file` reads the count, the
  length and the mark in three rows: a lowered acknowledgement with a passing sync, a lowered acknowledgement with a
  failing sync, and no acknowledgement with a failing sync. The mark stands in the second row alone.
- `a_sole_owner_s_last_close_syncs_the_emptied_log_where_the_restore_of_the_busy_timeout_fails` has an authorizer
  deny the restore's read of the busy timeout and reads one call of the sync, on the log at 0 bytes.
- `a_sole_owner_s_last_close_syncs_the_emptied_log_inside_the_gate_that_it_took` reads the entry's gate at the sync's
  call and finds the dropping thread there. A peer that joins between the truncation and the sync is what that order
  guards.
- `the_sync_that_a_built_handle_keeps_passes_on_the_log_and_answers_the_system_s_error_on_the_null_device` calls the
  function that `admit_as` set, on Linux: it passes on the log and answers `EINVAL` on `/dev/null`, which has no sync.
- `a_sole_owner_s_last_close_leaves_a_lowered_file_unmarked_where_the_restore_fails_and_the_sync_passes` has an
  authorizer deny the restore's read of the busy timeout behind a lowered acknowledgement and joins a handle inside
  the close, so that the entry outlives the drop. It reads one call of the sync, on the log at 0 bytes, and the mark
  unset. The probe of this ticket added it.

With the sync left out and the open of the log kept, the first three and the fifth are red. With the sync made only
where the restore passed, the second and the fifth are red. With the gate released ahead of the sync, the third alone
is red. With a function in `admit_as` that syncs nothing, the fourth alone is red. With a mark set on a lowered file
wherever the close's checkpoint answers an error, the fifth alone is red.

## What the form and the seam were weighed against

- *A drop that reads the log's length behind an error of `checkpoint`.* A log of 0 bytes there cannot tell a completed
  truncation from a log that stood empty ahead of the statement. The statement's own answer can, and
  `run_checkpoint` hands it out beside the restore's result.
- *A callback argument of `checkpoint`.* It would change the signature and each of the three other call sites for an
  argument that only the drop fills.
- *The `sync` argument that the opens borrow.* It lives for the call of one open, and it also syncs the spool's
  directory and the log that the open empties. A handle that kept it would need a lifetime or a boxed closure, and a
  count of its calls would mix the open's syncs with the close's. A field of function pointer type holds no borrow,
  needs no allocation, and leaves the opens as they are.

## The sentences of entry 456 that this entry changes

Each stands in `456-a-sole-owner-s-last-close-empties-the-spool-s-log.md` at the lines named.

Lines 13 to 14, in its opening:

> Behind a checkpoint that answers complete it syncs the emptied log inside the gate.

Now it syncs the emptied log inside the gate behind every truncating statement that answered complete, also where
`checkpoint` would answer the restore's error.

Lines 32 to 39, under "The form":

> The last handle runs `checkpoint(connection, self.truncate_sql, false)` inside the gate: the statement
> `PRAGMA main.wal_checkpoint(TRUNCATE)`, not patient, which syncs the log, copies every frame above the index's
> copied count, syncs the main file and truncates the log to 0 bytes. Behind `Checkpoint::Complete` the drop then
> opens `spool.db-wal` by its path and calls `sync_all`, still inside the gate; an error of that open or sync sets
> the mark where the entry's `lowered` is set, the condition under which `Indexed::meets` marks the file for the
> engine's I/O error. `Checkpoint::Failed` and every `Err` of
> `checkpoint` go to `Indexed::meets`, as `run` gives them; `Held` is dropped, and no sync of the log follows
> `Held`, `Failed` or an `Err`.

Now the last handle runs the same statement, not patient and inside the gate, through `run_checkpoint`, and joins its
answer with the restore's result through `checkpoint_answer`. Behind a statement that answered
`Checkpoint::Complete`, beside either result of the restore, the drop opens `spool.db-wal` by its path and calls
`log_sync`, which is `File::sync_all` outside the cases, and an error sets the mark under the same condition.
`Checkpoint::Failed` and every `Err` of `run_checkpoint` or `checkpoint_answer` go to `Indexed::meets`, and the
restore's error behind a completed statement goes there behind the sync. No sync follows `Held`, `Failed` or a failed
read of the busy timeout ahead of the statement.

Line 86, the first row of the table under "Every close path, and what it leaves":

> | The drop of the last live handle of a sole entry, its checkpoint complete | an empty log, synced behind its truncation, the index, every page in the main file; where the open or the sync of the log fails beside a lowered commit on the file, also the mark, while the entry lives |

Now the row also holds where the restore of the busy timeout fails behind the completed statement. There the mark also
stands where the restore's error is the engine's I/O error beside a lowered commit on the file.

Lines 118 to 122, under "The close syncs the emptied log":

> Behind a truncating checkpoint that answers complete, the drop opens `spool.db-wal` by its path and calls `sync_all`
> on that descriptor inside the gate, as "The form" states. No seam of the crate reaches that sync: the sync function
> that the opens take is an argument of each open, and the handle keeps none. No case of the repository refuses that
> sync; the case `a_sole_owner_s_last_close_opens_the_log_by_its_name_behind_a_complete_truncation_alone` takes the
> log's name away inside the close, so that the open by its path fails, and reads the mark.

Now the drop does so behind every truncating statement that answered complete, and the function it calls is the
handle's `log_sync`. That field is the seam: the handle keeps the function, and the opens keep their argument. The
first case above refuses the sync and reads the mark; the case named in the quote keeps its bytes and still reads the
failed open.

Lines 417 to 418, under "Resolved":

> *A sync of the truncated log.* Behind a truncating checkpoint that answers complete, the drop syncs the emptied
> log, by the lead's ruling of 21 December that the section "The close syncs the emptied log" states.

Now the drop syncs the emptied log behind every truncating statement that answered complete, whatever the restore of
the busy timeout answered, by that ruling and the lead's ruling of 22 December.

## The start on an older main file beside a log that holds frames

The five assertions that entry 456 took out of its turned case L4 stand again, over a log that a kill leaves with
frames, in the case `an_older_spool_main_file_laid_beside_the_log_of_a_killed_newer_life_and_then_a_start` of
`crates/tod/tests/serve.rs`.

## The outside rows

An outside measurement ran these rows, and no step of ticket 470 ran one. On 22 December it read three builds:

- the default branch at `e50ddda5`;
- this change: the default branch with the production code of commit `9778f9f9`. The fixes of the review panel's two
  rounds stand behind that commit and change comments alone in that code;
- this change with an `admit_as` that sets a function that answers `Ok` and syncs nothing.

Each run appends 35 deliveries, acknowledges 10 positions with the synchronous level lowered, appends 5 more and
closes. The measurement then counts which of the 40 appends its image of a power loss lacks. The live files lacked
none in any row. This entry holds no record of how the measurement loses a write or makes that image, so no row is
stated here as a power cut on a device.

Appends absent on the image behind a clean close, in 5 runs a cell that read the same:

| Restore of the busy timeout | The acknowledgement's write | Default branch | This change | This change, its sync syncs nothing |
|---|---|---|---|---|
| refused | lost with no error | 40 | 0 | 40 |
| refused | whole | 0 | 0 | 0 |
| sound | lost with no error | 0 | 0 | 40 |
| sound | whole | 0 | 0 | 0 |

Appends absent on the image of a stop ahead of each of the close's events, with the restore refused and the write lost:

| Stop | Default branch | This change |
|---|---|---|
| ahead of each of 20 events: the log's sync, its copy into the main file, the main file's truncation and its sync | the 5 behind the acknowledgement | the 5 behind the acknowledgement |
| ahead of the log's truncation | 40 | 40 |
| ahead of the close's sync of the emptied log | 40; the close has ended | 40 |
| none | 40 | 0 |

Ticket 470 asks the stops as a pattern and not as counts: the 5 absent at each stop up to the main file's sync, all 40
at each stop between that sync and the close's sync, and none with no stop. A scratch form of this change that stands
in no commit had read the same counts.

The third build stands for a close with its sync left out. The default branch syncs only when the restore passes,
the rule of P2. Its column measures the default branch. The unit tests caught P2 on this change; the outside
measurement has no power-loss image for this change with P2 planted.

The text of ticket 470 gives the time of the close at 1,002 frames as the same: 9.5 to 17.9 ms against 12.3 to
19.2 ms. It names no form, no arm of the restore, no count of runs and no volume for either range, so the ranges
establish no equal time and no cost of the added sync. By the form, the close gains one open and one sync where the
statement completed and the restore failed, and its work at every other end stays as it was.

## Stated limits

- A statement that answers an error is read as not complete, since the truncation is the statement's last act.
- The busy handler alone holds the connection's interrupt handle and interrupts only as it gives up, so an interrupt
  from another place is no path of the spool.
- Behind every end that leaves a log, the next first open syncs it. The close's sync guards the time between a clean
  close and that open. A power cut between the truncation and the close's sync stays the limit that entry 456 states.
- No case and no outside row joins a refused restore with a failed open or sync of the log. The first case reads the
  mark with the restore sound, and one place of the drop sets it in both arms. With the mark set only where the
  restore passed, every case of the crate passes. The fifth case reads the mark unset behind a refused restore and a
  passing sync.
- No case tells whether the restore's error reaches `meets` behind a completed statement. The restore fails only
  where the engine refuses a pragma, by an authorizer or for memory, and `meets` marks on the engine's I/O error
  alone. With the drop handing the entry the statement's answer alone, every case of the crate passes.
- The case of the function that `admit_as` sets reads two answers on Linux: success on the log and `EINVAL` on the null
  device. It tells a function that syncs nothing from one that calls the system's sync, and it shows no durability.
  The outside rows of a lost write tell a function that syncs nothing from the built one by the appends absent on their
  image. No case and no outside row that this entry names plants `File::sync_data`, so none tells it from
  `File::sync_all`.
- No case judges that no sync follows `Failed`, a failed first read of the busy timeout, or `Held` beside a refused
  restore. With a sync behind those three ends, every case of the crate passes. Such an extra open and sync would
  cost time. If either failed on a file with a lowered commit, the close would mark the file and a joined handle's
  next operation would return `Unavailable`. The landed row `held` of the case that takes the log's name away judges
  that no sync follows `Held` beside a sound restore.
- The outside rows refuse the restore by a switch of their own build. The restore refused by an authorizer under
  those rows, and the service's stop on this form, are unrun.
- The case of the start reads the laying's quiet end: its three small deliveries keep every page that differs in the
  log. Where the log lacks one, an outside row read status 1 and the spool's line that emptying the log failed with
  the engine's code 11. No case holds that end.
- A kill inside the close's own checkpoint has no case. The spool's enrollment in a formal lane is recorded as later,
  behind the first milestone's gate.
- A spool file that an outside client has put in the rollback journal mode has no log, and the opens admit it. The
  engine answers the truncating statement there with the row 0, -1, -1 and truncates nothing. `run_checkpoint` reads
  the first column alone, so the drop takes the statement as completed, fails to open the log and sets the mark where
  `lowered` is set, though no sync failed. The mark leaves with the entry, and the next open passes. Until then
  `replacement` on a closed handle of that file answers `Failed` at "find the spool's log clear of a failed sync". The
  close of entry 456 reads the same where the restore passes; this change adds the arm of a failed restore. No code of
  the workspace puts a spool in that mode, and no case holds this end.
