# The spool's acknowledgement commits with no sync of its own
Area: Intake spool

This entry builds ruling 5 of the specification of the six measures against derived limits (issue 213), "The
spool's acknowledgement commits with no sync of its own", with its seven conditions, as ticket 420 gives it. An
advancing acknowledgement on a handle of the sole mode that has synced a commit of its own lowers its connection's
level to `NORMAL` for its one write transaction, inside the handle's lock, and sets `FULL` and reads it back before
any checkpoint statement and before the lock is released. A handle whose level does not read back as `FULL` is closed
inside the lock, and a handle that a call left lowered is closed at its next call or at `is_dead`. Every `append`
commits at `FULL` on every path, and so does the first advancing acknowledgement of a handle that has synced no
commit of its own, and every acknowledgement of a handle of the shared mode. The port, stored form, kernel and
SQL of the acknowledgement transaction are unchanged. `append` executes its `COMMIT` through `commit_sql` so
the tests can return an engine error at that statement. The decision panel
added an eighth condition, the remedy of review round 1's finding C1: a mark for the spool's log that every handle
of the process reads (section "The eighth condition"). On round 2's findings C1, C2 and C3 it ruled the lowered
acknowledgement a mode of a sole owner of the spool (section "The sole owner's mode").

## What it replaces and narrows

| Entry | Lines | Words | What this entry does |
|---|---|---|---|
| `67-the-spool-takes-six-file-rules.md` | 57 to 58 | "Durability rests on the engine's write-ahead log at `synchronous=FULL`, which `create` sets and no call of the crate changes" | Replaces it: an accepted delivery's durability rests on the log at `FULL`, which every connection sets and reads back at its open and which stands at every `append`'s commit and at every checkpoint statement; one call lowers the level for its own write transaction, an advancing acknowledgement of a handle of the sole mode that has synced. |
| the same | 14 to 15, rule 4 | "Every connection the crate opens sets a busy timeout of 5,000 ms and `synchronous=FULL` and reads the setting back" | Narrows it: the rule stands word for word and states the level at a connection's open. |
| `161-every-checkpoint-a-handle-runs-copies-every-frame-or-none.md` | 89 | "**What it rests on.** `synchronous=FULL`" | From here it reads as `FULL` at every checkpoint statement a handle runs, which condition 3 keeps. |
| the same | 58 to 60 | "At the threshold the call answers what its commit earned, the position or `Ok`, whatever the reading or the checkpoint answered, and the handle goes on; a failed sync of the main file therefore stays unseen until the log is full" | Narrows this one sentence, by condition 8: the call answers what its commit earned in every case, and the handle goes on in every case but one, where a lowered commit has run on the file and the checkpoint's error has the engine's I/O error as its primary code; there the file is marked and every handle of that file in the process closes. No line of that file changes. |
| the same | 64 to 66 | "So three engine errors keep a handle that the crate's rule for an engine error would close: an error of the frame reading, an error of the threshold checkpoint, and the interrupt of either checkpoint" | Narrows it by condition 8: an error of the threshold checkpoint whose primary code is the engine's I/O error, behind a lowered commit on the file, closes every handle of that file in the process. |
| the same | 110 to 111 | "its dropped answer at the threshold is the only report of it before the log is full" | Narrows it the same way: behind a lowered commit on the file, that I/O error marks the file. |
| `162-replace-a-spool-through-one-checked-call-on-its-handle.md` | 7 to 8 | "and otherwise runs `create(dir, now)` and returns its answer" | Narrows it: behind the two time checks, `replacement` answers `Failed` at the step `MARKED` while its own file's mark stands, ahead of `create`. |
| `306-a-dead-spool-handle-ends-the-host-as-a-store-s-fault-does.md` | 5 to 6 | "It reads the connection slot that the handle already keeps, under the handle's own lock, and changes nothing" | Narrows it: `is_dead` takes `lock`, which closes a connection whose file is marked or whose lowered section is open, so such a poll closes the connection. |
| `67-the-spool-takes-six-file-rules.md` | 18 to 19, rule 6 | "no other handle or process is stopped" | Narrows it: behind the mark every handle of that file in the process closes. The mark is set in the sole mode alone, where no other process holds a handle of the file. |
| `216-shadow-start-checks-producer-access-and-publish-grants.md` | 7 to 9 | "When the reader holds the spool directory exclusively, a separate descriptor cannot take a shared lock. The service checks once at startup and reports `unhealthy/spool` if it cannot obtain that lock." | Narrows it: the service's reader holds the spool directory exclusively by its sole open, and the start takes no shared lock on a separate descriptor. The producer's handle joins through the reader's entry where the spool's lock file stands; on a spool without that file its open is refused by the process's own lock behind the busy timeout, and the start reports `unhealthy` with `spool` as before. |
| `219-the-handlers-handles-are-fields-of-the-wired-value.md` | 12 to 14 | "The start takes and releases a shared lock on the spool's directory after `data` opens, as `216-shadow-start-checks-producer-access-and-publish-grants.md` states, and a refused lock ends the start `unhealthy` with the reason `spool` at once." | Narrows it the same way: the start takes no such lock, and the refusal it stood for comes from the producer's sole open, behind the wait of the busy timeout. |
| `367-a-refused-start-and-a-loop-s-fault-print-one-line-that-names.md` | 56 and 97 | "the spool's directory, its shared lock, the producer's handle, the spool's open" and "the open and the shared lock of the spool's directory and the producer's handle" | Narrows both: the start has no step of a shared lock; the other three steps keep their line. |
| `224-the-burst-pair-s-derived-limit-is-18-synced-commits.md` | 54 to 55 | "that step is ruled as ruling 5 of the specification #213, given there with seven conditions, and its ticket follows PR2 of the specification" | This entry's ticket builds that step. |
| `226-a-chunk-s-new-payloads-are-stored-by-one-batch-put.md` | 374 | "ruling 5, given with seven conditions; its ticket follows this one" | Term B4 reads removed, by the count of the trace below. |

It narrows these landed sentences as well:

- A busy lock or a full log keeps the handle, and a full log runs the truncating checkpoint, where the set-back
  passed; `OutcomeUnknown` gains the failed set-back behind a write that passed (`67-append-read-and-ack.md` lines
  7 to 9, `67-log-full-answers-unavailable-and-keeps-the-handle.md` line 9,
  `67-a-write-that-meets-a-full-log-truncates-it-by-a-checkpoint-a.md` lines 7 to 13).
- A lowered acknowledgement's frames stand behind no sync of their own until a checkpoint or a synced commit covers
  them (`67-the-frame-bound-stands-at-the-engine-s-unix-index-limit.md` lines 45 to 47,
  `295-the-first-open-writes-the-log-again-before-it-copies-a-frame.md` lines 54 to 55, and
  `349-the-first-open-compares-the-log-with-the-engine-s-index.md` lines 106 to 107, where a commit's writer syncs
  it).
- The traces of entries 224 and 226 stand as read at their commits, with 88 synced acknowledgements in the span.
- The drained reading of a replaced spool, `acked` equal to `last`, and the start's count of recovered deliveries
  rest on an acknowledgement that a power loss can now undo until a synced commit or a checkpoint of that file
  covers it (`162-replace-a-spool-through-one-checked-call-on-its-handle.md` lines 36 to 40, step 5, and
  `369-a-start-compares-the-stored-cursor-with-the-spool-whole-and.md` lines 64 to 66): a retired spool can read
  as undrained again behind a power loss, and a start on the active spool can count more than one commit's
  deliveries above `acked`, each of them at or below the stored cursor.

No landed entry changes a byte.

## The form

All of it stands in `crates/tod-intake-spool/src/lib.rs`. *The level* is the connection's `synchronous` setting.
The *lowering* is `PRAGMA synchronous = NORMAL`. The *set-back* is the crate's function `full`, which runs
`PRAGMA synchronous = FULL` and then the *read-back*, `PRAGMA synchronous`, and answers an error unless that reads
2. An acknowledgement *advances* where its position stands above the acknowledged one and at or below the source's
last; a *repeat* is one at or below the acknowledged position. The lowering, the set-back's statement and the
read-back are pragmas and stay compiled at each use, the first two through `execute_batch` and the third through
`query_row`, by the rule of `408-the-three-stores-keep-their-statements-compiled.md`; the default branch at
`9a3d1ce3` gave none of the three the kept form, so each keeps the form it had ahead of the merge.

- *Two marks.* `IntakeSpool` holds two `AtomicBool` fields, each `false` from `admit_as`, the one constructor, also for
  the handle that `create` returns. `synced` says that a commit of this handle at `FULL` has passed: `append` and
  `ack` set it behind their passed commit, and `ack` reads it. `lowered` says that a lowered section is open: `ack`
  sets it ahead of the lowering and clears it behind a read-back of `FULL`. Each read and write of either stands
  inside the handle's lock. The mark of a lowered section is a field of the handle beside its lock; the lock's
  poisoned state is not taken as the mark.
- *The lowering.* In `ack`'s body, between the return for a repeat and `begin`, a handle of the sole mode that has
  synced runs the lowering. Its failure is `Fault::Engine` at the step "lower the sync level". A handle that has not
  synced, and every handle of the shared mode, run no statement there, and their acknowledgements commit at `FULL`.
  A repeat runs no statement on the level.
- *The set-back.* The body that `ack` gives to `run` is a closure that calls the acknowledgement's body and then,
  where `lowered` stands, runs the set-back: behind every lowering that was tried (a commit, a refusal behind its
  rollback, a busy `BEGIN IMMEDIATE`, a full log, any engine error, the lowering's own error), behind the
  transaction's end (its commit, its rollback or the drop of its value) and before the answer leaves the body.
  Where it passes, `lowered` is cleared and the answer is the body's own. Where it fails, `lowered` stays and the
  answer is `Fault::Lowered`, which holds the body's fault, or none where the write had passed, and the set-back's
  error.
- *`Fault::Lowered` in `settle`.* With a write's fault it answers what that fault answers, kind and detail, and
  closes the connection whatever that fault would keep. With none it answers `OutcomeUnknown` with the set-back's
  text, "set synchronous to FULL failed with code N", and closes the connection. `settle` runs inside `run`'s
  lock, so the connection closes before the lock is released.
- *`run`* reads `lowered` through `lock` at its entry. Where `lock` finds the mark standing, an earlier call of the
  handle did not reach its set-back (it unwound inside its lowered section, and `lock` takes a poisoned lock as it
  is), so `lock` drops the connection, `is_dead` reads `true`, and `run` answers the closed handle's `Unavailable`:
  no call of the handle runs on a connection
  that was left at `NORMAL`. The set-back stands inside the body that `run` calls, so each checkpoint statement of
  `run` starts behind a set-back that read `FULL`: the truncating checkpoint, the second run behind it, which
  lowers again, and the threshold reading with its checkpoint. `run` matches `Fault::LogFull` alone, so a full-log
  answer whose set-back failed runs no checkpoint and no second run.

## The seven conditions of ruling 5

A, B, C and D are the cases of `crates/tod-intake-spool/src/tests/unsynced.rs`:
`an_ack_that_keeps_its_handle_leaves_the_level_at_full`,
`an_ack_whose_level_does_not_read_back_as_full_closes_its_handle`,
`an_advancing_ack_lowers_the_level_around_its_write_and_sets_full_before_a_checkpoint` and
`a_handle_that_a_call_left_lowered_closes_at_its_next_call`.
E, F, G and H are four more cases of that file, which the probe step added:
`an_ack_that_commits_nothing_leaves_its_handle_unsynced_and_a_repeat_runs_no_statement`,
`a_lowered_ack_at_a_full_log_sets_full_before_the_truncating_checkpoint`,
`an_ack_whose_lowering_is_denied_sets_full_back_and_closes_its_handle` and
`a_call_that_commits_nothing_leaves_its_handle_unsynced`.
I is a case of that file that the round step added:
`a_marked_handle_reads_as_closed_at_once_and_its_first_call_changes_nothing_stored`. Its rows hold that `is_dead`
reads a marked handle as closed with no call before it, and that an `append` or an acknowledgement as the first
call on a marked handle answers the closed handle's text and leaves `last` and `acked` as they stood.
Each row of B reads the handle's `connection` slot behind the answer of `ack` and ahead of `is_dead`; the
mutation step added that reading. `is_dead` calls `lock`, and `lock` drops the connection of a handle whose
`lowered` stands, so the slot's reading is the one that holds that `settle` closed the connection inside the call.
J and K are two cases of that file that the step of round 1's fixes added:
`a_call_that_unwinds_inside_its_lowered_section_closes_its_handle_at_the_next_call` and
`an_ack_found_old_under_the_write_lock_on_a_synced_handle_sets_full_back_or_closes_its_handle`. J plants a panic at
the log's metadata read inside the lowered section of a handle that has appended: behind the unwind `lowered`
stands, the lock is poisoned and the connection reads `NORMAL`, and the handle's next call answers the closed
handle's text. K has a peer acknowledge through the same position at the caller's `BEGIN`, so the caller's
acknowledgement is found old under the write lock behind its lowering: where the set-back passes, the answer is
`Ok` with `FULL` read back and the handle kept; where an authorizer denies it, the answer is `OutcomeUnknown`,
"set synchronous to FULL failed with code 23", and the handle closes. Each row of K reads the peer's position by
a new handle.

| Condition | Where the form meets it | Held by |
|---|---|---|
| 1. The level is lowered and set back inside the handle's one lock, and the lock is released only with `FULL` read back or the connection closed | the set-back on every return, `Fault::Lowered`, and the mark `lowered` that `lock` reads for `run` and `is_dead`: a call that unwinds inside its lowered section releases the lock with the mark standing, and the handle's next call closes it | B; C; D; G; I; J; K; the landed case of a full log whose rollback fails |
| 2. `append` commits at `FULL` on every path, with a unit test that reads `FULL` after an acknowledgement that passed, one that was refused, one that met a busy lock and one that failed | `append` gains no statement; a lowered acknowledgement returns at `FULL` or with its handle closed; a section that did not reach its set-back closes the handle at its next call | A; C, its third list; D |
| 3. `FULL` stands before any checkpoint statement behind the commit | `run`'s order | C, at a lowered threshold; F, at the truncating checkpoint |
| 4. `acked` and the delete stay one transaction | the transaction's statements keep their lines | landed: `ack_is_old_or_new_and_releases_nothing_early`, `append_and_ack_each_commit_once` |
| 5. The kernel still acknowledges after every committed chunk | no line of the kernel changes | landed: `second_chunk_with_a_peer_present` and `unregistered_source_and_empty_read_answer_as_today` of the kernel's crate; `kill_at_each_cut_of_the_hand_over` of the package `tod`, on a spool |
| 6. The trace reads one sync an `append` and none an advancing acknowledgement | the level at each commit | C, by the statements' order; the system-call trace below |
| 7. A handle's acknowledgement commits at `NORMAL` only after a commit of that handle has synced the log (an `append`'s, or an earlier acknowledgement's at `FULL`) | the mark `synced` | C, its first two lists; B, whose rows are reached only where an `append` marks the handle; E and H, behind calls that committed nothing |
| 8. A failed sync of the log behind a lowered commit marks the file for every handle of the process, and nothing clears the mark while one of them stands | the state in the file's `INDEXES` entry, the gate in `begin`, the mark at three places, the hold that stands from the open of a connection of the sole mode, `clear` (sections "The eighth condition" and "The sole owner's mode") | the eleven cases of that section |

## The eighth condition

The decision panel ruled it on the lead's question on review round 1's finding C1, with the three changes of its
holding seat that the lead took. C1: a lowered acknowledgement puts its frames into the log's index with no sync;
where the first sync over them fails, the kernel reports the write-back error once to one descriptor and leaves
the pages clean, so a later commit of any handle of the process can answer a position behind a gap in the
device's log, and a power loss then loses an accepted delivery.

- *The state.* The entry of `INDEXES` for a spool file, keyed by its device and inode and shared by every handle
  of that file in the process, holds three fields beside `shares` and `index`: `lowered`, which `ack` sets ahead
  of the commit of an acknowledgement whose level is lowered; `faulted`, the mark; and `gate`, the thread that
  holds the file's gate. The entry leaves when the file's last `Share` drops, and the three leave with it; while
  it stands nothing clears `lowered` or `faulted`. The handle's own field `lowered`, the mark of an open lowered
  section of condition 1, is another field. `ack` lowers only on a connection whose entry holds the sole owner's
  directory handle (section "The sole owner's mode"), so no handle of the shared mode sets either flag.
- *Why nothing clears it.* A sync that passes behind a failed one is no evidence that the blocks the failed one
  dropped reached the device: the kernel reported that failure once and left those pages clean. The one act that
  makes the log whole again is the open's step of issue 349 under no live connection, which writes the log again
  and syncs it ahead of any read (`349-the-first-open-compares-the-log-with-the-engine-s-index.md`); an open
  finds no live connection only once every share of the file has dropped, and the entry with its mark with them.
- *The gate.* Every section that can commit to the log or sync it runs inside the file's gate: `append` and `ack`
  take it in `begin`, behind the handle's lock, and `run` gives it back as the call ends, behind the truncating
  checkpoint of `run` and the threshold checkpoint of `copy`. At each try of the busy loop `begin` takes the gate
  for the calling thread, or finds it its own, and reads the mark, and only then runs `BEGIN IMMEDIATE`; a gate
  that another thread holds answers as the engine's busy lock does, so the loop tries again each `STEP` until the
  connection's busy timeout has passed and answers `Unavailable`, "begin the write failed with code 5", with the
  handle kept. The guard that gives the gate back is made at `run`'s entry where the calling thread did not hold
  the gate already: a nested call of the same thread, which only an authorizer hook of a test makes, neither waits
  for the gate nor gives it back. A call that only reads takes no gate. So no commit of another handle of the
  process falls between a failed sync and the set of the mark.
- *Where the mark is set.* Inside the gate, where `lowered` stands and one of three places answers an error whose
  primary code is `SQLITE_IOERR`: the threshold checkpoint of `copy` (`Checkpoint::Failed`), the truncating
  checkpoint of `run` (`Checkpoint::Failed`, step "truncate the log") and a commit (`Fault::Commit`). The call
  that met it keeps its answer: the committed value where `copy` failed, the engine's answer where the truncating
  checkpoint failed, `OutcomeUnknown` where the commit failed. Where a checkpoint's statement answers that error
  and restoring the busy timeout also fails, truncation reports the checkpoint's step and code; the threshold
  call returns the committed value and closes the handle. Both paths check the statement error for the mark.
  An error of another primary code keeps the road it
  had at each place. A lowered acknowledgement whose own commit answers that error and whose set-back fails too
  answers `Fault::Lowered`, which wraps the commit's fault: `run` reads the fault that `Fault::Lowered` wraps at
  the place where it reads its answer's own fault, so that commit's error marks the file as well, and a refusal
  or a full log that `Fault::Lowered` wraps sets no mark.
- *What a handle does that reads the mark.* `lock`, which every call and `is_dead` take, reads the mark at the
  call's entry, and a write reads it again inside the gate ahead of its transaction, where `begin` answers
  `Fault::Closed`. Either road empties the handle's slot. The connection is one of the sole mode, whose `HOLD` (the
  setting of step "hold the close checkpoint") stands from its open, so the engine runs no close checkpoint. The
  call answers `Unavailable`, "the spool handle closed after an engine error", as a closed
  handle does, and `is_dead` reads `true`. The handle that met the failure closes the same way, inside the
  gate, and so does `run`'s close of a connection that a failed rollback left inside its transaction.
- *A drop.* A handle dropped while the mark stands, a peer that gets no further call, closes as every connection
  of the sole mode does, with no checkpoint of the engine. The drop reads no state, and the handle's share is
  released behind the close as before.
- *An open.* `admit_as`, the road of `open`, of a join beside a live connection and of `create`, refuses the file at
  its share's `clear` while the mark stands: `Failed` at "find the spool's log clear of a failed sync" with code
  0, the step `MARKED` beside `LIVE`. `replacement` reads the mark of its own file by that file's path ahead of
  `create`. The refusal is the quick answer, and safety does not rest on it: a handle that joined ahead of the mark
  meets it at its next call or its drop. `create` makes a new file, whose entry holds no mark of another file.
- *A second process.* The state of this condition lives in one process. Round 2 of the review panel confirmed
  that a producer of a second process stood outside it, and the outside seat's rows lost an accepted arrival
  there under one refused sync in 5 of 665 rows of the form of this section and in none of the default branch's.
  The decision panel ruled the remedy on 21 December: the lowered acknowledgement, and with it the mark, is a mode
  of a sole owner, beside whom no other process opens the spool (section "The sole owner's mode"). The landed case
  `producers_in_several_processes_lose_nothing` of `crates/tod-intake-spool/tests/acceptance.rs` runs several
  producer processes on one spool in the shared mode, where no acknowledgement is lowered, and keeps its bytes.
- *The service.* Three files of `crates/tod` change, by point 6 of the sole owner's mode. The road behind the
  mark has two halves, each with its cases.
  The spool crate's cases `a_failed_threshold_checkpoint_behind_a_lowered_ack_closes_every_handle_of_the_file`
  and `handles_that_joined_ahead_of_the_mark_close_at_their_next_call` hold that a handle which reads the mark
  closes, answers `Unavailable` and reads `is_dead` as `true`. The service's loop reads `is_dead` of both handles
  through `Faults::any`
  behind every step and every wait (`crates/tod/src/serve/run.rs`), so the first read behind the mark ends the
  loop: the health file reads `unhealthy` with the reason `stores`, `serve` answers status 1 and names the part
  `spool` with "the spool's handle is dead" or "the producer's handle is dead". The landed cases
  `a_dead_spool_handle_ends_the_loop_unhealthy_with_stores_behind_its_first_step`,
  `a_dead_producer_handle_ends_the_loop_unhealthy_with_stores_as_a_dead_reader_handle_does`,
  `a_spool_handle_that_dies_inside_the_wait_ends_the_loop_before_another_step` and
  `the_first_faulted_handle_in_the_loop_s_order_is_named_with_its_part` of `crates/tod/tests/serve.rs` hold that
  road for a handle that damage closed; the loop reads `is_dead` alone, whatever closed the handle. An append of
  the producer's handle behind the mark answers `Unavailable`, which the intake endpoint answers as 503 with no
  body (`each_kind_of_the_spools_errors_answers_503_with_0_bytes` of `crates/tod/src/serve/endpoints/intake.rs`).
  No line of `crates/tod` calls `replacement`, so its refusal meets no road of the service. A start of the service
  is a new process, whose `open` finds no entry and runs the open's step. No case plants the mark under the
  running service; the lead ruled that a run closes that limit (answer to request `420-log-mark-service`): the
  outside store seat's rows on this pull request's built head include one over the service.
- *The seam.* The statements at the three places are fields of the handle, as `frames`, `budget` and `threshold`
  are: `threshold_sql`, `truncate_sql` and `commit_sql`, each its production statement from `admit_as`. A unit test
  sets one to `SELECT spool_fail()`, a function it registers on the handle's connection that answers
  `SQLITE_IOERR_FSYNC` (1034), so the engine answers that error at the named place. Each field costs one load on a
  path that already runs its statement; `append` runs its `COMMIT` through `execute_batch`, as
  `Transaction::commit` does. No changed line reads `cfg(test)`, no library is preloaded and no dependency is
  added. The authorizer recorder `levels` holds the cases of another code; the crate holds no helper of the name
  `denying`. By the rule of `408-the-three-stores-keep-their-statements-compiled.md` each of the three texts, a
  transaction statement and two pragmas, stays compiled at each use, as the default branch compiles it, and on
  the tree that holds the default branch at `9a3d1ce3` a spool handle keeps that entry's 6 texts (the range read
  of a source, the two inserts of an append, the batch read, and the update and the delete of an
  acknowledgement), which the landed cases
  `the_kept_statements_of_an_adopted_spool_run_with_no_compile_past_their_first_use` and
  `the_kept_statements_of_an_opened_spool_run_with_no_compile_past_their_first_use` each print as "the trace
  showed 6 data texts" there as on the default branch: the remedy adds none.
- *Entry 161.* `copy` goes on dropping the answer of a failed threshold checkpoint in every case but one:
  `lowered` stands and the error's primary code is the engine's I/O error. The table "What it replaces and
  narrows" names each landed sentence that this condition narrows; no line of their files changes.

The cases are eleven more of `crates/tod-intake-spool/src/tests/unsynced.rs`, which now holds twenty-two, each
red once with the line it holds taken out of the step's head and green with it:

| Case | What it holds | Its red run |
|---|---|---|
| `a_failed_threshold_checkpoint_behind_a_lowered_ack_closes_every_handle_of_the_file` | two handles; the threshold checkpoint behind a lowered acknowledgement answers the I/O error: `Ok` and the handle closed, the other handle's append and read `Unavailable`, the source's row unchanged, the files' bytes kept across the last close | `copy`'s test of the mark taken out: the first handle stays open |
| `a_failed_truncating_checkpoint_behind_a_lowered_ack_closes_every_handle_of_the_file` | the same at the truncating checkpoint: "truncate the log failed with code 1034" | the truncation's pattern taken out of `run`'s mark: the other handle appends |
| `a_failed_commit_behind_a_lowered_ack_closes_every_handle_of_the_file` | the same at an `append`'s commit: `OutcomeUnknown`, "commit the write failed with code 1034" | the commit's pattern taken out: the other handle appends |
| `a_commit_asked_while_another_handle_is_inside_its_failing_checkpoint_answers_behind_the_mark` | two threads and two barriers: an append asked while the other handle waits inside its failing section answers `Unavailable` behind the mark | the gate's line in `begin` taken out: the append answers a position |
| `another_code_at_each_place_keeps_todays_road_with_a_lowered_commit_standing` | an authorizer's denial, code 23, at each place with `lowered` standing: the threshold answer dropped and both handles going on; the truncation and the commit closing their own handle while the other appends | the code's test taken out of `meets`: each denial marks |
| `an_io_error_at_the_threshold_checkpoint_with_no_lowered_commit_on_the_file_is_dropped` | the I/O error at the threshold checkpoint with no lowered commit: dropped, both handles going on | the test of `lowered` taken out of `meets` |
| `a_peer_dropped_while_the_mark_stands_holds_its_close_checkpoint` | a peer dropped with no call behind the mark leaves the files' bytes; the control's last drop with no mark removes the log | the drop's `lock` taken out |
| `an_open_a_create_and_a_replacement_are_refused_while_the_mark_stands` | `open`, `replacement` and `create`'s road through `lay` refused at the step `MARKED`, `create`'s on a planted mark of a new file; behind every drop an open empties the log and the next append answers a position | `clear` taken out of `admit`: the open passes; in a second run, out of `replacement`: the replacement passes |
| `handles_that_joined_ahead_of_the_mark_close_at_their_next_call` | a read, an append and `is_dead`, each a joined handle's first call behind the mark, and the files' bytes kept | the mark's read taken out of `lock`: the read answers its batch |
| `an_image_that_lacks_the_lowered_acks_frames_keeps_every_accepted_arrival` | a copy of the file and its log whose lowered acknowledgement's frames hold what the log held there before them (zeros) opens with each arrival whose append answered `Ok`, and the acknowledged position under the lost one | the set of `faulted` taken out of `meets`: the other handle's append answers a position that the image lacks |
| `a_writer_that_finds_the_gate_held_past_its_busy_timeout_answers_busy_and_keeps_its_handle` | a gate that another thread's id holds, on a handle with the 20 ms busy timeout of `short`: "begin the write failed with code 5" and the handle kept; behind the release an append passes | the gate's busy code replaced by code 1: the handle closes |

No case of the repository leaves a block off the device. The measurement of the lost arrival is the outside
seat's crash images on the head `602632df`: the head loses an accepted arrival in 85 and 95 of 672 rows and in 200
of 497 with a reader that holds the checkpoint back; a form where only the handle that met the failure closes
loses in 55, 45 and 200; a mark that every handle reads loses in none of 4,676; the default branch loses in none.
Each count is of the seat's runs on the head `602632df` and on two scratch forms over it, each image a power cut
ahead of a repairing checkpoint behind a refused sync whose pages the kernel left clean; none is a reading of the
code of `76d4ff00` or later. The seat's rows on this step's head, at the three places, with a reader that holds the checkpoint back, with a
dropped peer and on two threads, are the lead's to add behind this step. That form changed 186 lines of
`crates/tod-intake-spool/src/lib.rs` against the default branch: 168 through `e89aebd4`, 108 of them this
condition's, under the stop of 170 that the decision panel set, and 18 of round 2's fixes, under the stop of 200
that the lead set for them on 20 December.

Round 2 of the review panel adds five cases, so the file holds twenty-seven, each red once with the line it holds
planted out:

| Case | What it holds | Its red run |
|---|---|---|
| `a_refused_write_whose_rollback_fails_beside_the_mark_closes_with_its_checkpoint_held` | a peer marks the file inside a refused write's `BEGIN`, and the write's rollback is denied: `Refused`, the slot empty, and the files' bytes kept across that last close | `run`'s `shut` replaced by `*slot = None`: the spool file changes and the log is gone |
| `a_failed_threshold_checkpoint_whose_busy_timeout_restore_fails_still_marks_the_file` | the threshold checkpoint's I/O error with the restore's read of the busy timeout denied: `Ok`, the handle closed, the other handle's append `Unavailable` | the head before `5552b6db`: the other handle appends |
| `a_failed_commit_of_a_handle_that_lowered_nothing_closes_the_handle_whose_acks_were_lowered` | a handle that only appends meets the failed commit behind the other handle's two lowered acknowledgements; the other handle's read answers `Unavailable` | `\|=` of the file's `lowered` replaced by `^=` |
| `the_file_s_lowered_is_set_by_a_lowered_commit_alone_and_kept_behind_a_passed_commit` | an acknowledgement at `FULL` leaves the file's `lowered` unset and the threshold's I/O error is dropped; a passed `append` behind a lowered one keeps it, and a failed commit marks | `lowered` set on every acknowledgement; in a second run, cleared by a passed `append` |
| `a_handle_that_meets_the_failure_as_the_file_s_one_connection_closes_with_its_checkpoint_held` | one handle alone at each place: the slot empty behind the call, the spool file's bytes as ahead of it and the log standing | `copy`'s `shut` replaced by a plain drop; in a second run, `settle`'s |

The cases of the three places also hold a third handle that joined ahead of the mark, whose first call, a read,
answers `Unavailable`; the image case cuts its copy while both handles stand; `mark` reads the slot behind its
acknowledgement; the denied threshold row and the case of an I/O error with no lowered commit show that their
checkpoint ran; the held-gate case reads the gate behind a timed-out write and a read.

The red runs of both tables are of the heads of their steps. The sole owner's mode took out `shut` and the drop's
`lock`, which four of those runs planted out, and the cases that held them now hold the mode's hold: the cases of
a dropped peer, of a refused write whose rollback fails and of a handle that meets the failure alone pass because
the connection's `HOLD` stands from its open. Each case of both tables opens its handles through the sole
constructors, with its assertions kept (section "The sole owner's mode").

## The sole owner's mode

The decision panel ruled it on 21 December in two askings (`ask:spool-lowered-ack-is-a-sole-owner-mode`, then
`ask:spool-sole-owner-the-hold-is-the-modes-second`), on three findings that round 2 of the review panel confirmed
at critical. C1: the state of the eighth condition lives in one process, so a producer of another process stood
outside it. C2: the last close of a handle that had read no mark ran the engine's close checkpoint over lowered
frames, and the engine discards that checkpoint's error. C3: a close read the mark and closed in a later step. The
lowered acknowledgement is a mode of a sole owner of the spool, in six points.

1. *Two modes of an open.* `IntakeSpool::open` and `IntakeSpool::create` keep their signatures and are the shared
   mode. Two added constructors of the adapter, `open_sole` and `create_sole`, enter the sole mode. No port changes.
2. *The sole owner's lock.* The first sole open of a process takes the spool directory's lock exclusively, by
   `try_lock` alone, and `admit_as` gives the locked directory handle to the file's `INDEXES` entry, in its field
   `sole`. The entry keeps it until its last `Share` drops. A sole open beside a live shared handle of any process,
   and an open of either mode by another process beside a sole owner, find the lock held, try again until the busy
   timeout and answer `Failed` at "hold the live spool" with code 0, the landed answer of a held live lock.
3. *The mode is the entry's.* While the entry holds that handle and the spool's lock file stands, every open of
   the file in the process, by `open` or by `open_sole`, joins through the entry. It takes no directory lock of
   its own, opens its connection as a join beside a live log does, and is a handle of the sole mode: its
   acknowledgements lower, its commits and checkpoints run inside the gate, and its close holds.
4. *Lowering in the sole mode alone.* `ack` lowers only on a connection whose entry holds the sole owner's
   directory handle. A handle of the shared mode commits every acknowledgement at `FULL`, as on the default
   branch, so its entry's `lowered` and `faulted` stay unset and its closes are the landed ones.
5. *The hold is the mode's.* `admit_as` sets `HOLD` ahead of the connection's first read and releases it at its
   end only where the entry holds no sole owner's handle. Every connection of the sole mode therefore closes with
   no checkpoint of the engine, on every close path: the drop, the error arm of `run`, the settlement of a fault
   and the read of the mark in `lock`. No close path reads the entry to decide a hold, and none sets one: `shut`
   and the drop of `IntakeSpool` that the eighth condition added are gone, and the four places that called `shut`
   empty the slot as the default branch does. `admit_as` keeps one more release of the hold, on a failed directory
   sync beside an empty log, which covers no frame. The crate's own checkpoints, the threshold's and the
   truncating one, stay inside the gate, where the crate reads their errors and sets the mark. The log and its
   index stand behind the last close of every sole owner, also one that made no acknowledgement, and the next
   first open, of either mode, writes the log again and empties it by the step of issue 349.
6. *The service's three sites.* The set-up's open (`crates/tod/src/serve/setup.rs`), the producer's open
   (`crates/tod/src/serve/wire.rs`) and the burst measure's create (`crates/tod/src/burst.rs`) call the sole
   constructors. The set-up's create of the staged spool stays `create`: that handle makes no acknowledgement and
   closes with the engine's checkpoint, so the staged directory holds no engine file at the set-up's check
   `unclosed`, and the open that follows the rename is the process's first sole open.

`create_sole` runs `create`, drops that handle and runs `open_sole`, as the set-up does with its staged spool.
Between the two calls the directory's lock is free, and an opener that takes it there makes `create_sole` answer
the held live lock with the new spool in place. `replacement` returns `create`'s handle, of the shared mode.

*What stays of the eighth condition.* The entry's `lowered`, `faulted` and gate, which leave only with the entry;
the mark set where `lowered` stands and a commit or one of the two checkpoints answers the engine's I/O error; a
handle that reads the mark answers `Unavailable`; `open`, `create` and `replacement` refused at the step `MARKED`;
the three statement texts as fields of the handle. The gate orders the writes of every handle that holds a share,
of either mode. In the shared mode no flag is set, so the gate there orders writes that the engine's write lock
orders too.

*The producer's probe.* Ahead of this mode the service's start took and released a shared lock on the spool's
directory on a new descriptor, ahead of the producer's open
(`216-shadow-start-checks-producer-access-and-publish-grants.md`). Beside the process's own exclusive lock that
probe would refuse itself, so it is gone, and each state it refused is refused by the producer's sole open. A
spool directory that cannot be opened answers `NoSpoolFile` or `Failed` at "open the spool directory". A spool
without its lock file, whose first handle holds the directory exclusively and admits no second one: the
producer's open joins through the entry only where the lock file stands, so there it tries the directory's lock
itself and answers `Failed` at "hold the live spool" behind the busy timeout, where the probe answered at once. A
lock call that fails with a system error answers `Failed` at "hold the live spool" with the error's number. The
landed case
`shadow_reopen_refuses_a_missing_producer_lock` of `crates/tod/tests/serve.rs` holds the second state and keeps
its bytes.

*The costs.*

- Behind every stop of the service the spool's log and its index stand beside its main file, and each start
  writes the log again and empties it. A handle runs its threshold checkpoint once the log holds 1,000 frames,
  which bounds the frames a start writes again as far as that checkpoint completes.
- While a service runs, no process but the service opens its spool, in either mode, the repository's own tests
  among them. A start beside a live handle of another process is refused.
- A put-back lays the whole spool directory and never a main file beside a standing log. The engine judges a
  log's frames by the log's own header and checksums, so an older main file under a newer log reads as a mix of
  the two. The case
  `an_older_spool_main_file_laid_beside_the_log_of_a_newer_life_and_then_a_start` of `crates/tod/tests/serve.rs`
  lays that shape on a spool whose three changed pages all stand in the log: the start comes up `healthy`, the
  spool reads the newer life's positions and each delivery has one event. Here nothing is lost. No case builds a
  spool whose tables span more pages than the log's frames hold; there the start either refuses by its read of
  the positions or passes over a mix of two lives.
- A deployment with a producer in a process of its own opens every handle in the shared mode and pays the sync
  of each acknowledgement. It gets a ticket of its own when it enters the design.

*The cases.* Five more of `crates/tod-intake-spool/src/tests/unsynced.rs`, which now holds thirty-two. Three were
shown red once by a plant that puts the earlier behaviour back.

| Case | What it holds | Its red run |
|---|---|---|
| `an_open_by_another_process_beside_a_sole_owner_is_refused_in_both_modes` | beside a sole owner's two handles a child process's `open` and its `open_sole` answer the held live lock; behind the drop of those handles the child opens in each mode. The test starts the child, writes its id and reads it back | `admit_as` turns the sole open's lock shared: the child's `open` answers `Ok` |
| `the_last_close_of_a_sole_handle_behind_a_lowered_ack_leaves_the_log_to_the_next_first_open` | the last close leaves the log's bytes and the index's count of copied frames; the next first open, by `open` and by `open_sole`, reads and writes the log's header and frames once and empties the log, and reads the last position, the acknowledged position and the two deliveries above it | `admit_as` releases `HOLD` in the sole mode: the log and the index are gone behind the close |
| `a_sole_handle_that_made_no_ack_closes_with_the_log_kept_in_either_order_of_the_drops` | of two sole handles the one that made no acknowledgement closes with the log kept, in both orders of the drops, with the peer's first lowered acknowledgement behind its last call; a sole owner that made none leaves its log | the close decides its hold from the entry's mark, as `shut` did: behind the second drop the log and the index are gone |
| `a_shared_handle_s_ack_commits_at_full_and_its_last_close_removes_the_log` | a shared handle's advancing acknowledgements run `BEGIN` and `COMMIT` and no statement on the level, leave the file's `lowered` unset, and its last close removes the log and its index | none shown |
| `a_plain_open_beside_a_sole_entry_joins_in_the_sole_mode_and_a_sole_open_beside_a_shared_handle_is_refused` | a handle that `open` returns beside a sole entry lowers its acknowledgement and its close, the file's last, leaves the log; the sole open's road with its retry declined answers the held live lock beside a shared handle of the process; on a spool without its lock file a second open of either mode answers it too | none shown |

Of the twenty-seven earlier cases, each that reads a lowered acknowledgement opens its handles through the sole
constructors, with every assertion kept: twenty turned red at the commit of point 4 and passed again with that
move. None asserted that the last close removes the log behind a lowered acknowledgement, so no expectation
moved.

*The second mutation step.* The mutation tool read the production lines changed since the lane's first mutation
run, and twelve defects were planted by hand, six of the mark and the gate and six of the sole mode. Two more
cases of `unsynced.rs`, which now holds thirty-four, each shown red once by its plant:

| Case | What it holds | Its red run |
|---|---|---|
| `a_commit_that_passes_behind_the_mark_leaves_the_mark_standing` | a write reads the mark unset ahead of its `BEGIN`; inside that `BEGIN`, on the same thread, a peer's lowered acknowledgement meets the failing threshold checkpoint and marks the file; the write's commit passes, and behind it the file's `faulted` reads `true`, the append is stored, and a third handle's next read and the writer's next call meet the mark | a passed commit of `append` or of `ack` clears `faulted`: behind the commit the file's `faulted` reads `false` |
| `another_process_stays_refused_while_a_joined_handle_outlives_the_handle_that_took_the_lock` | beside a sole owner's handle and a handle that `open` joined through the entry, a child process's plain open and its sole open, each on the open's road with its retry declined, answer the held live lock; behind the drop of the owner's handle they answer it again, and behind the drop of the joined handle each passes. The test starts the child, writes its id and reads it back | the connection of the first sole open keeps the locked directory handle and the entry an unlocked one: behind the owner's drop the child's two opens answer `Ok(())` |

The first case reaches its order of events through the test's authorizer, which runs the peer's call inside the
writer's `BEGIN`: the gate admits one thread to a file's write sections, so the crate's own calls put no commit
behind the mark. The two cases of the table above with no red run have one from this step. With `ack` lowering on
every connection that holds a share, `a_shared_handle_s_ack_commits_at_full_and_its_last_close_removes_the_log`
reads the two statements on the level around its `BEGIN` and `COMMIT` and the file's `lowered` set. With the hold
of a plain open's join released,
`a_plain_open_beside_a_sole_entry_joins_in_the_sole_mode_and_a_sole_open_beside_a_shared_handle_is_refused` reads
the log and the index gone behind the joined handle's close, and with the clause `sole ||` out of the lock's
match it reads the sole open's road answer `Ok(())` beside the shared handle.

*The third mutation step.* The mutation tool read the one production line of the second review's fix: the arm of
`checkpoint` that answers the failed checkpoint where a patient checkpoint's statement failed and the restore of
the busy timeout failed too. Of its two mutants that build, the one that takes the condition on `patient` out of
that arm passed every case. The threshold leg of the landed case makes a lowered acknowledgement, so the file is
marked and the handle closes by either answer of `checkpoint`. One more case of `unsynced.rs`, which now holds
thirty-five, shown red once by that plant:
`a_failed_threshold_checkpoint_whose_busy_timeout_restore_fails_closes_its_handle_where_no_lowered_commit_marked_the_file`.
With no lowered commit on the file, an append's threshold checkpoint fails and the restore's read of the busy
timeout is denied: the append answers its position, the handle reads closed, the busy timeout was read three
times, and the second handle appends. Under the plant the handle stays open.

*The hosted reviewer's thread.* The hosted reviewer of pull request 422 found that a commit's I/O error which
`Fault::Lowered` wraps set no mark: that handle closed, and every other handle of the file went on writing. The
lead ruled the finding right, and `run` now reads the wrapped fault where it sets the mark. One more case of
`unsynced.rs`, which now holds thirty-six, red once on the head before the change:
`a_lowered_ack_whose_commit_meets_an_io_error_and_whose_set_back_fails_marks_the_file`. A sole owner's handle
acknowledges beside a joined handle, with the set-back denied by the authorizer. In its first row the
acknowledgement's `COMMIT` answers `SQLITE_IOERR_DELETE_NOENT` (5898): the acknowledgement also writes a database
that the test attached in the rollback journal mode, whose journal the test's commit hook removes. The
acknowledgement answers `OutcomeUnknown`, its handle is closed, the file's `faulted` reads `true`, and the joined
handle's next append answers `Unavailable` and stores nothing. In two more rows `Fault::Lowered` wraps a refusal
and a full log: the file stays unmarked and the joined handle appends. Before the change the first row read the
file unmarked, and the joined handle's append answered its position. With the mark set for every wrapped fault
the second row is red, and with it set for a wrapped full log alone the third.

*The landed cases of the package `tod`.* With the service's three sites in the sole mode, nineteen landed cases
turned red, each by point 2 or point 5. The lead ruled that they move, as a closed list, and said that the
panel's seats had not seen them by name. Seven cases of `endpoints.rs` read what they need through the health
document's count of accepted deliveries, open their handle behind the service's end, or open it inside the
service's process, where it joins the entry. The restart cases also read `unread` through operator `status`
while the worker is parked: zero before the repeat POST and one at its `202`, before the next pass. Six cases of
`serve_parts.rs` expect the index kept behind a closed set-up and plant their directory, link or pipe in its
place. Five cases of `serve.rs` put a spool back through a helper that removes the log and the index beside the
files it writes. The case of a spool write past a file size limit held a handle of a second process beside the
host; it now takes its limit from a first run on a twin root, and the limit bites at the acknowledgement's
commit. The description lists each case with its old and its new lines.

*The rustdoc.* The comment check refused three wordings of `open_sole`'s rustdoc and three of a comment on the
enum `Lock`, so both are left out. Their sentences: where the file's entry holds no directory handle, `open_sole`
takes the directory's lock exclusively and tries a held lock again until the busy timeout; the entry keeps the
locked handle until its last `Share` drops; while it does and the lock file stands, `open` and `open_sole` of the
file in the process join through the entry; each connection of such an entry keeps `HOLD` set, and `ack` on it
lowers behind a synced commit of its handle. `Lock` says what `admit_as` does with the directory handle it is
given: `Shared` turns its lock shared and the connection keeps it, `Kept` leaves the lock as taken with the
connection, and `Sole` gives the handle to the entry. A third place where the source says less than the code
does: the rustdoc of `joined` keeps its base wording, which names the open under the shared lock alone, and the
function also opens the connection of a join through the sole owner's entry, as point 3 has it.

*A trace of three cases.* One run each of three cases of `unsynced.rs` on the builder's host, under `strace -f
-y -s 0 -e trace=fdatasync,fsync,pwrite64`, of the crate's unit-test binary with SHA-256
`eb9795ea8a957a69d545e25024e55020808d34e93bfc916e69b9bea60bc6f22a`. In the shared handle's case each of the two
advancing acknowledgements reads three frames written to the log and one sync of the log behind them, as each of
the three appends does, and the last close reads a sync of the log, three pages written to the main file and
that file's sync. In the case of the statements' order, on a handle of the sole mode, the first acknowledgement
reads three frames and one sync, the second three frames and no sync ahead of the append's frames and their sync,
and the third three frames and no sync ahead of the threshold checkpoint's sync of the log. In the case of a
kernel's handle beside a producer's, both of the sole mode, each of the producer's four appends and the kernel's
first acknowledgement read one sync, the kernel's next two acknowledgements read six frames and no sync, and the
close of both handles reads no sync and no write. The burst trace is reported below.

*Lines.* The mode changes 103 lines of `crates/tod-intake-spool/src/lib.rs` and 14 lines of the three files of
`crates/tod`, 117 under the stop of 220 that the lead set. Against the default branch at `9a3d1ce3` `lib.rs` reads
226 added and 25 removed.

## The answers of an advancing acknowledgement on a handle of the sole mode that has synced

"Kept" means usable with `FULL` read back; "closed" means the connection is dropped inside the lock, and every
later call answers `Unavailable`.

| Path | Answer | Handle |
|---|---|---|
| The lowering fails | `Unavailable`, "lower the sync level failed with code N" | closed; kept where the code is the engine's busy code |
| A busy lock at `BEGIN IMMEDIATE` | `Unavailable`, "begin the write failed with code 5" | kept |
| Refused past the last position, or found old under the write lock | `Refused`, or `Ok` | kept |
| No room in the log | the set-back, the truncating checkpoint at `FULL`, then one more run under a new lowering; `LOG_FULL` where that run finds no room or the checkpoint is held back | kept |
| A statement of the write fails, damage is found, or the log's metadata or header cannot be read | `Unavailable` with the detail it had before this entry | closed, behind the set-back |
| The commit fails | `OutcomeUnknown`, "commit the write failed with code N" | closed, behind the set-back |
| The write passes and the set-back passes | `Ok`; the threshold reading follows where the write found the log long | kept |
| The write passes, the set-back passes, and the threshold checkpoint answers the engine's I/O error | `Ok` | closed, with every handle of that file in the process, each with its close checkpoint held |
| Any call on a handle whose file is marked | `Unavailable`, "the spool handle closed after an engine error" | closed at the call's entry or inside the gate, with its close checkpoint held |
| The write passes and the set-back fails | `OutcomeUnknown`, "set synchronous to FULL failed with code N" | closed |
| The write fails in any way and the set-back fails | the write's own kind and detail | closed |
| Any call on a handle whose earlier call did not reach its set-back | `Unavailable`, "the spool handle closed after an engine error" | closed at that call's entry |

A rollback that fails leaves the transaction open, and the engine refuses the set-back inside it, so that course
is the row before the last: the call's answer stays the call's own. Behind a write that failed, the write's own
answer stands and the set-back's error is dropped, as the crate does for a rollback that fails
(`67-the-spool-takes-six-file-rules.md` lines 54 to 55); this keeps every landed answer. A write that passed
answers `OutcomeUnknown` where its set-back failed: `Ok` with the handle closed would hide the engine's code, and
`Unavailable` says by its kind that the call took no effect. An acknowledgement that finds its position old under
the write lock rolls back and answers as a write that passed: where its set-back fails, it answers
`OutcomeUnknown` too. A connection that closes at `NORMAL`, behind `Fault::Lowered` or at `run`'s entry, is a
connection of the sole mode: it closes with `HOLD` set from its open and runs no close checkpoint, and the next
first open writes the log again and empties it.

## Why the step is admitted

The build plan's "Every trigger is stored before it is acknowledged" orders the acknowledgement behind the durable
event and asks nothing of the acknowledgement's own durability, and issue 53 has "an acknowledgement lost to a
kill is made again". An advancing acknowledgement that answered `Ok` on a handle that has synced stands in the log
unsynced until the next synced commit or checkpoint of the file. A power loss before then can remove it whole, the
position and the delete together, since they are one commit. The spool then reads the earlier acknowledged
position with every delivery above it, and while a kernel still runs `intake` on that spool, its next committed
chunk of that source, an empty one included, acknowledges again; a spool that no kernel reads any more keeps the
earlier position. The kernel does not read those deliveries twice: its cursor is durable ahead of the
acknowledgement, and a read starts after the greater of the cursor and the acknowledged position. The lowered
level is `NORMAL`, which keeps a checkpoint's syncs; `OFF` drops them too.

## Where a failed sync of the log is told

A failed sync of the spool's log that an acknowledgement's own commit met before this entry is first told at the
next `append`'s commit (`OutcomeUnknown`, and that handle closes) or at the truncating checkpoint of a full log
("truncate the log" with the engine's code, and that handle closes). A threshold checkpoint that meets it fails,
and `run` drops its answer, as entry 161 has it: "At the threshold the call answers what its commit earned". Where
a lowered commit has run on the file and the failure's primary code is the engine's I/O error, each of the three
places also sets the file's mark, and every handle of that file in the process closes behind it (condition 8). No
acknowledgement answers `Ok` behind a commit the engine refused. A handle that never appends, as the kernel's own
in a deployment, makes one synced acknowledgement in its life: its first that commits.

## The window of entry 67 and condition 7

`67-the-spool-takes-six-file-rules.md` lines 62 to 66 name one power-loss window: a killed producer can leave a
commit in the log that was never synced, a kernel handle reads that delivery and stores its cursor, and a power
loss before the spool's next synced commit loses the commit. Condition 7 keeps that window no longer than it was:
one sync of the log covers every frame the file held, so behind a handle's first synced commit every delivery that
handle can read stands in a synced commit. Its cost is one synced acknowledgement in the life of a handle that
never appends. `synced` is `false` from the one constructor for every handle, also where `create`'s layout commit
ran on the same connection ahead of `admit_as`: one rule, at the cost of one sync in a created handle's life.

Its residual: two kills with no write between, the second inside a restarted log's index header write, let a
recovery index a producer's unsynced commit until the next synced commit or checkpoint; no row of the independent
measurement holds it. A log sync before a handle's first read, which closes that window whole and would make
condition 7 unnecessary, stays open: issue 53 names it under its OQ4, and entry 67 (line 66) places it on that
specification's Deferred list.

## The engine's rules

The form rests on these rules of the engine, SQLite 3.54.1 as `rusqlite` 0.43.0 (`libsqlite3-sys` 0.40.0)
compiles it in, each read from the engine's source and from its page on the setting
(https://www.sqlite.org/pragma.html#pragma_synchronous):

- At `NORMAL` in write-ahead-log mode a commit's frames are written to the log and not synced.
- A checkpoint syncs the log before it copies and the main file behind the copy, at `NORMAL` as at `FULL`, and a
  restarted log's header is synced at both.
- A commit at `FULL` syncs the log's file, so it covers every frame the file holds, and the engine adds a commit's
  frames to its index only behind that sync. Beside a live handle the engine recovers the log only behind a writer
  that died inside the index header's write, which is what condition 7 rests on.
- The level is the connection's own, and every handle opens a connection with a private cache.
- The engine changes the level only outside a transaction; inside one the statement fails with code 1 and the level
  stays.
- The two statements on the level take effect as the engine prepares them, run no transaction and expire no
  compiled statement.

A change of the engine's version lands only with the thirty-six cases passing and the trace below repeated.

## A call that did not reach its set-back

A call that unwinds inside its lowered section leaves `lowered` standing and the lock released, poisoned or not.
The handle's next call, or `is_dead`, reads the mark in `lock`, drops the connection inside the lock, and the call
answers `Unavailable`, "the spool handle closed after an engine error"; so does every later call. The mark and no
catch holds this: an argument that no call of the section can panic would leave condition 2 unchecked, and a
set-back in a drop guard cannot report its own failure. J holds this for a panic planted at the log's metadata
read inside the section.

## What no case observes

No case of this entry observes a sync call or its absence; a power loss behind an unsynced acknowledgement; a
failed sync of the log that the kernel reports, since the eighth condition's cases have the engine answer its I/O
error at the statement and leave no block off the device; the mark under the running service, which the outside
store seat's row over the service measures; a lowering that fails with the engine's busy code, whose
handle is kept; the set-back
behind a refused commit, whose handle closes; a producer of a second process beside a shared handle under a
refused sync, where no acknowledgement is lowered; a power loss behind a stop of the service whose kept log holds
lowered frames; a spool whose tables span more pages than a log's frames hold, under an older main file laid
beside that log; and the gain. The trace below, the
independent measurement and the measure gate carry the first three and the last. Of the three, the trace ran this
change's code; the independent measurement's rows ran on the scratch form that its section names, and its rows
over this branch, like the gate's readings, are pending. No measure times a producer's `append` beside a running
take-in: the gain is read in the bench's wiring, where one handle appends every delivery ahead of the span and
then acknowledges, while in the service a lowered acknowledgement's frames are written back by the next synced
commit or checkpoint of the file, a producer's `append` or the kernel's own threshold checkpoint, and the
direction of that cost is unmeasured. No measure waits at the file's gate either: every measure drives one handle
on one thread, so the stand step's reading holds the cost of the gate and of `INDEXES` with no contention, and
the gate's wait between two handles of the service is unmeasured. An ordinary call on a live handle takes the
process-wide `INDEXES` mutex three times for a read, four for an `append`, five for an advancing
acknowledgement and six where its handle has synced and `ack` reads the mode, and once more for each further try
of `begin`; the cost of those takes is unmeasured. The
planted commit of the eighth condition's cases runs in the place of `COMMIT` and writes no frame; a real failed
sync at commit leaves the append's frames in the held log, where the next first open recovers them, so an append
that answered `OutcomeUnknown` can then read as stored. `commit_sql` reaches `append` alone, so one case fails an
acknowledgement's own commit with an I/O error, through a database that it attaches, and holds the failed
set-back behind it (`Fault::Lowered`, the mark set); that commit's frames stand in the spool's log. No case
holds the mark behind such a commit where the set-back passes, nor an acknowledgement at `FULL` beside a peer's
lowered commit. E holds that a repeat runs no
statement on the level and that a repeat or a refusal leaves a handle unsynced, F that the set-back stands ahead
of the truncating checkpoint, G the answer of a lowering that an authorizer denies, with the set-back behind it
and the handle closed, and H that a reading of the acknowledged position, a read, an append refused for its
payload's length, an append that finds no room and an acknowledgement that finds no room leave a handle unsynced.
J holds the unwind inside a lowered section, and K the set-back behind an acknowledgement found old under the
write lock, with the handle closed where that set-back is denied.

## The span's syncs at the base and at the head

A system-call trace of one run of the burst bench at the merge base `9a3d1ce3` and one at `f465667c`, with
the writer gate, mark and sole-owner spool in the head binary, by the method of
"The span's syncs at the base and at the head" in `226-a-chunk-s-new-payloads-are-stored-by-one-batch-put.md`:
the binary that `cargo bench -p tod --bench burst_intake --no-run` names, built with cargo started at the root of
each commit's tree under the workspace's `.cargo/config.toml`, which sets `LIBSQLITE3_FLAGS` to
`-DHAVE_FDATASYNC=1`. The count includes successful `fsync` and `fdatasync` calls, including directory syncs.
The trace ran as `strace -f -y -s 0 -e
trace=pwrite64,write,fsync,fdatasync,openat,close,unlinkat,unlink,ftruncate -o <file> <binary>`. The span starts
behind the sync of the commit that stores the cursors and ends ahead of the stores' close; a commit is a sync of a
log directly behind a write of frames to that log. A sync of the log that a write to the log's main file and that
file's sync follow, with no write to the log between, is a checkpoint's, also where it stands directly behind an
unsynced acknowledgement's frames, and a sync behind a write of 32 bytes at offset 0 of the log is a restarted
log's header's. The base's executable has SHA-256
`a50f745accb97fe1dcda78471b26cd5511cce9002077c272824ea71fddb2cc7f` and the head's
`bf34427fd15835b0cb0b1f9d45cdb7e79af8151c6942dc2a915bf59e813adcc2`.

| In the span, each a sync call | Base | Head |
|---|---|---|
| Spool: acknowledgements; other log syncs (a checkpoint's, a restarted log's header's); file syncs | 88; 2 (1, 1); 1 | 0; 2 (1, 1); 1 |
| Blob logs of the four compartment files: payload commits | 88 | 88 |
| Blob logs: first use, log restarts and checkpoints | 8 | 8 |
| Blob compartment files: checkpoints | 0 | 0 |
| The four files being built: the file, its journal, its log's layout commit, its log's other syncs | 12, 8, 4, 8 | 12, 8, 4, 8 |
| The blob store's root directory | 16 | 16 |
| Record store: log commits; other log syncs; file syncs | 96; 2; 1 | 96; 2; 1 |
| Sum of sync calls | 334 | 246 |

The cursor commit is sync 2,611 at the base and 2,616 at the head. Each trace includes 2,561 spool-log commit
syncs through that point: one for the layout and one per append for 2,560 deliveries. The last in-span sync is
a record-log commit, number 2,945 at the base and 2,862 at the head. Twelve close syncs follow at the base and
ten at the head, where the sole owner keeps the spool log. The whole-process counts are 2,957 and 2,872. Within
the span only the 88 acknowledgement syncs differ. At `f465667c`, `ack` sets `NORMAL` at `src/lib.rs:1321`
and calls `full` at line 1365; `full` sets `FULL` at line 1749 and reads the level at line 1752.

## The burst pair's readings and the terms that remain

The derived limits are those of "The burst pair's derived limit is 18 synced commits": 240,484 events/s for
`burst_intake` and 0.008 s for `oldest_pending_age`. The measure gate measures the base and the head on the
hardware class at the lane's stand step. The worker-host rehearsal used `500e5e9d`; the bench host's readings
of the landing head belong in the pull request description so recording them does not change the measured head.
The rehearsal establishes no outcome or distance from the limits. Six interleaved runs of each bench on the
builder's host read `burst_intake` at a mean of 2,920.8 events/s at the base
and 3,489.0 events/s at the head, and `oldest_pending_age` at 0.638 s and 0.536 s.

Behind this change the span holds 184 synced commits, the stair that entry 224 names behind the acknowledgement's
ticket, where the derived limit counts 18. Term B4 reads removed: the trace counts no synced acknowledgement in
the span. Every other term reads as the table of entry 226 has it, B2, B3, B5, B6 and B7 `owed` and B8
`infeasible`, so the pair reads `owed`.

## The independent measurement

An independent measurement on the default branch at `491a99b0` ran the burst pair on the default branch's build
and on a scratch form of this change (every advancing acknowledgement at `NORMAL`, nothing read back),
interleaved, twelve rounds a set, on one host:

| | Default branch | The acknowledgement's commit unsynced |
|---|---|---|
| `burst_intake`, events a second | 2,940.2 | 3,516.7 (19.6 percent more, 72.9 standard errors of the difference; a second set read 2,947.6 and 3,506.8) |
| microseconds a stored event | 340.1 | 284.4 |
| `oldest_pending_age` | 0.6349 s | 0.5292 s |
| sync calls in the burst's span | 334, 88 of them the spool's acknowledgements | 88 fewer, every other count the same |

The same measurement judged crashes of that scratch form. It ended the service's process ahead of each numbered
write or sync of its loop, took ten images of each cut (each store at its synced or at its written bytes), started a
service on each image and read every store against a record of what each append and each step had answered:
35,720 rows, none with a loss (an accepted arrival with no event, a payload absent, a key with two events, an
acknowledged delivery with no event). In 8,760 of them the service started with the acknowledged position under
the recorded one, and the worker's passes made the acknowledgement again. With one sync call of the spool's log
failed, at each such call of a run in turn: 8,400 rows, none with a loss, and the fault first told at the next
append or checkpoint. Its controls lose as they should: with a chunk's batch put or its record commit unsynced,
rows read a payload absent or a delivery lost. Its conditions: one host; a library under the process that models
the page cache; no power cut on a device; a second process on the spool and a device that stays failed are
untested. Its judge stands on the branch `tod/tod-1/outside/explore-store-sync-faults/bet-32` at `2f35069f`, and
none of it lands. That scratch form met no condition beyond the level itself and failed the landed case
`a_full_log_write_whose_rollback_fails_answers_log_full_and_closes_the_handle`, row `rollback-ack`; conditions 1, 2
and 7 are what this entry's form adds to it. A row of a deployment's chaos stage that ends the service inside the
acknowledgement's sync names no call behind this change; such a row moves to the next synced commit of the spool.
No file of this repository holds such a row.

## What the mode costs at rest, as measured

The outside store seat, which builds nothing that lands, ran its rows on the built head of the sole owner's mode,
and the decision panel ruled on them on 21 December: two seats of three pass the form of point 4 below, and the
holding seat would withdraw the mode over the rows of point 2. The figures are the seat's rows as the lead read
them; no step of this ticket ran them. The log that stands behind every close is the one that point 5 of "The sole
owner's mode" states: "The log and its index stand behind the last close of every sole owner, also one that made
no acknowledgement, and the next first open, of either mode, writes the log again and empties it by the step of
issue 349." The first item of that section's costs states the same log behind every stop of the service.

1. *With no fault the mode loses nothing on the built head.* 0 of 13,568 rows of the crash judge hold a loss
   word, where the head before the mode read 1,560. 16 opens by a second process beside a sole owner are each
   refused, in both modes. 0 of 630 rows behind an owner ended ahead of each of 315 events hold a loss word. The
   running service with four feeders reads 81 rows, every arrival one event. 0 of 396 rows behind a clean close
   with a stop ahead of each event of the next first open hold a loss word.
2. *The first cost: the landed first-use step runs over frames at every first open.* On the default branch a log
   stands only behind a kill. The step's two header faults are one read of the log's header that answers one
   byte changed, or a cached page that keeps it changed, and then a stop inside the pass. Under them the sole
   head reads 358 and 365 of 463 rows with a loss word; the default branch reads 0 of 201 behind the same clean
   close, and 49 and 50 of 64 behind a kill. The header's own checksum is a separate asking of the decision panel.
3. *The second cost: an older main file of the spool laid by hand beside the standing log.* Where the log holds
   frames of a later round than the laid file, the step's comparison passes, its checkpoint writes those pages
   into the older file, and the spool answers `Ok` to appends that no read returns (125 of 125, then 130 of 130)
   or refuses every open with the engine's code 11. Under the service the root comes up, answers `202` to 5
   posts and ends `unhealthy` with `stores`, and those 5 arrivals have no event. On the default branch the same
   lay gives a whole older spool or a start refused by its cursor. The runbook excludes the lay: a copy is laid
   whole into the place the data directory left, and a store's main file is never laid beside a log.
4. *The ruling.* This pull request lands as built with both costs stated. A ticket of its own builds a sole
   owner's clean last close that empties the log, with its own review rounds and the seat's rows on its head. In
   a scratch form of 19 lines that close read the default branch's cells: 0 of 1,188 rows under both faults,
   0 of 10,655 rows of the crash judge, and the lay of point 3 as the default branch reads it. The first
   deployment waits on that ticket. Where that ticket fails its own review, or its rows hold a loss word with no
   fault, the service's three sole sites go back to the plain open by a change of their own ahead of the first
   deployment.
