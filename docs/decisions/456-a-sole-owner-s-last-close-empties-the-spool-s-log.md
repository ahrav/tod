# A sole owner's last close empties the spool's log
Area: Intake spool

This entry builds ticket 456, an addition under the specification of durable intake (issue 53, package 2) behind
issue 420, on the ruling that the decision panel gave on 21 December, two votes of three, and that point 4 of "What
the mode costs at rest, as measured" of `420-the-spool-s-acknowledgement-commits-with-no-sync-of-its-own.md` holds:
that pull request landed as built, and a ticket of its own builds a sole owner's clean last close that empties the
log. This entry narrows that file, which keeps its bytes; the sentences it narrows stand below, each quoted whole
with what holds now. The clean close of this entry is the clean close of the last live handle of a sole entry, as
the table of close paths below has it.

The last live handle of a sole entry, dropped with a live connection, runs the crate's own truncating checkpoint
once, taking the file's gate only if it is free, and gives its error to the file's mark. Behind a checkpoint that
answers complete it syncs the emptied log inside the gate. Its connection then closes
with `HOLD` set, so the engine's own close checkpoint runs on no path. No public item, port, error value, error text
or statement changes, and the lowered acknowledgement of issue 420 keeps its form.

## The form

All of it stands in `crates/tod-intake-spool/src/lib.rs`: one `impl Drop for IntakeSpool`, one count `closing` in
`Indexed`, and one flag, behind the key, in `Share`.

- The drop takes the handle's lock through `lock`, which empties the slot of a handle that a call left lowered or
  whose file is marked. With an empty slot the drop ends.
- Otherwise the connection's `Share` takes one step under one lock of the `INDEXES` mutex. In an entry that holds
  no sole owner's handle nothing moves. In a sole entry `closing` gains one; the handle is the last where `closing`
  then equals `shares`, the entry carries no mark and no thread holds the gate, and the step then takes the gate for
  the calling thread. Behind the step the share's flag records whether the step counted it.
- `Drop for Share` takes a flagged share off `closing` beside its count of `shares`. Its removal of the entry is as
  before, so the entry, its index descriptor and its directory lock stand until every connection of the file has
  closed.
- The last handle runs `checkpoint(connection, self.truncate_sql, false)` inside the gate: the statement
  `PRAGMA main.wal_checkpoint(TRUNCATE)`, not patient, which syncs the log, copies every frame above the index's
  copied count, syncs the main file and truncates the log to 0 bytes. Behind `Checkpoint::Complete` the drop then
  opens `spool.db-wal` by its path and calls `sync_all`, still inside the gate; an error of that open or sync sets
  the mark where the entry's `lowered` is set, the condition under which `Indexed::meets` marks the file for the
  engine's I/O error. `Checkpoint::Failed` and every `Err` of
  `checkpoint` go to `Indexed::meets`, as `run` gives them; `Held` is dropped, and no sync of the log follows
  `Held`, `Failed` or an `Err`. A `Gate` value, built
  only where the step took the gate, releases it at the end of the drop's body. Then the fields drop: the connection
  closes with `HOLD` set, and the
  `Share` behind it.
- The drop takes both locks through `PoisonError::into_inner`, takes the `INDEXES` mutex for single steps and the gate only where it is free, and holds the
  `INDEXES` mutex across no statement and no drop of a `Share`. `HOLD` stays set on every connection of a sole
  entry for its life, as issue 420 set it.

Against the base, `git diff --numstat` of `crates/tod-intake-spool/src/lib.rs` reads 51 lines added and 2 removed,
rustdoc and plain comments among them; the bound of the ticket is 80.

## What the close reads

The entry of issue 420 has "No close path reads the entry to decide a hold, and none sets one" and "The drop reads no
state". The first stands whole. This entry takes the second back for every drop: `lock` reads the handle's `lowered`
flag and, where it is clear and the slot holds a connection, the file's mark. The drop of a live handle then reads
the entry's `sole`, `faulted`, `gate`, `shares` and `closing` in the one step of the form, each safe beside a peer's
lowered acknowledgement:

- `sole`: set at the entry's first sole open and kept until the entry leaves.
- `faulted`: read in the step that takes the gate, as `begin` reads it. Only the gate's holder sets the mark, so it
  cannot move between that read and the checkpoint's end.
- `shares` against `closing`: each handle counts itself into `closing` in the step that compares the two, so the
  last handle is the one whose step finds every live share of the file counted, in any order, also where drops
  overlap or a handle joins behind the step. The count is not read in place as `shares == 1`: a share is released
  behind `fn drop`, so two drops that overlap would each read 2.
- `gate`: read in the same step, which takes it where it is free and leaves it where a thread holds it, the
  dropping thread among them.

The verifiers of issue 420's second review round bound a close that reads state: "A second mark read or a snapshot
of the current share count leaves another race", and "Drop must not wait on the file's gate, or it can stall behind
a holder for the busy timeout". The step reads each once, in the lock that takes the gate; the earlier read of the
mark in `lock` can only end the drop with no checkpoint. The step takes a free gate or none, and leaves a gate that
its own thread holds.

A handle that opens behind that step joins through the entry, which the dropping handle's share keeps. On another
thread, `begin` waits for the gate up to the busy timeout. On the thread that owns the gate, `begin` admits the
joined handle immediately: case A commits two appends and an acknowledgement inside the checkpoint callback.
A joined handle dropped while the gate is held skips its close checkpoint in either case.
A handle that joins inside the last handle's connection close counts the closing
handle's flagged share beside its own, so its drop is the last. Lock order, as in `run`: the handle's lock, the
`INDEXES` mutex for single steps, then the engine's locks inside the gate.

## Every close path, and what it leaves

| Close path | What it leaves |
|---|---|
| The drop of the last live handle of a sole entry, its checkpoint complete | an empty log, synced behind its truncation, the index, every page in the main file; where the open or the sync of the log fails beside a lowered commit on the file, also the mark, while the entry lives |
| The same where a reader holds the checkpoint back, a thread holds the gate, an open in flight holds a share, or the checkpoint fails | the log's bytes; with the engine's I/O error and a lowered commit on the file, also the mark, while the entry lives |
| The drop of a handle that is not the last | the log as it stands |
| The error arm of `run` (`settle`, a failed `copy`, an open transaction) and `lock` where it empties the slot | the connection closes held inside the call and the later drop finds an empty slot; a file's last connection so leaves the log's frames |
| An exit that starts no drop: a kill, `process::exit`, an abort, a leak | the log's frames, as before |
| A kill or another exit that cuts the last handle's checkpoint | ahead of the log's truncation, the log's frames, with some or all of their pages already in the main file; behind it, a log of 0 bytes beside a synced main file |

The fourth row is a third state beside a stop inside or ahead of the close. Behind each row that leaves frames the
next first open writes the log again and empties it by the step of issue 349. A held checkpoint can have copied every
frame and synced the main file; only the log's bytes are sure to stand.

## The wait

The drop skips an occupied file gate. It can still wait for the process-wide `INDEXES` mutex: `index_header`
holds that mutex while it checks, opens and reads an index file. A stalled read for one spool can therefore delay
the close of another spool before its checkpoint begins. The engine's busy timeout does not bound this wait.
The drop runs at most one checkpoint, which answers `Held` at the engine's first busy call. Its work includes
copying the frames above the index's copied count, one write for each distinct page they hold, with a
sync of the log ahead of the copy, one of the main file behind it and, behind the truncation, the drop's own sync of
the emptied log. That count has no bound short of
`MAX_FRAMES`: the log stands near the threshold of 1,000 frames while threshold checkpoints pass and grows while
one is held. A close that the service unit's kill cuts, by its manager's default of 90 s behind the stop signal, is
the table's last row: a cut ahead of the truncation leaves the log's frames for the next first open, and a cut
behind it leaves the log at 0 bytes beside a synced main file. By the engine's checkpoint order (the log synced
ahead of the copy, the main file synced ahead of the truncation) nothing is lost at either cut. No case of the
repository cuts inside the close; the outside rows, pending at this commit, take that cut. The time of the close at a
log of 1,000 frames and at one of 100,000, each frame above the index's copied count at the drop and the reader that
held the copy back closed ahead of it, is a row of the outside measurement on this change's head, pending at this
commit, which states beside each time the copied count, the distinct pages and the page size.

## The close syncs the emptied log

Behind a truncating checkpoint that answers complete, the drop opens `spool.db-wal` by its path and calls `sync_all`
on that descriptor inside the gate, as "The form" states. No seam of the crate reaches that sync: the sync function
that the opens take is an argument of each open, and the handle keeps none. No case of the repository refuses that
sync; the case `a_sole_owner_s_last_close_opens_the_log_by_its_name_behind_a_complete_truncation_alone` takes the
log's name away inside the close, so that the open by its path fails, and reads the mark.

The lead ruled on 21 December that the change does not land with no sync behind the truncation, on rows of an
outside measurement as the lead read them. Those rows ran on a scratch form of this change, 13 lines added and 3
removed in the same place, and not on this commit. They read one state outside what the stores rest on: a write
beneath a lowered acknowledgement that the kernel, the file system or the device lost with no error, a clean close,
and a power loss ahead of the next start's first sync of the log. With the write lost, on the change as it stood,
the image lacked 40 of 40 acknowledged appends behind a clean close in 5 of 5 runs: the device's log stood again
beside the newer main file and the next start copied older pages over it, where the default branch and a kill on
the change lose the 5 behind the lost write. With the sync, 0 of 40 where no stop falls. With a stop ahead of each
of the close's last 22 events, the image lacks the 5 behind the lost write at the 20 stops up to the main file's
sync, as the default branch does at every stop, and all 40 at 2 stops, ahead of the truncation and between the
truncation and the new sync; the live files lack none. With the write whole, none at any stop. That window of two
stops is a stated limit, and the state itself stays outside what the stores rest on: a volume that tells its owner
of a lost write.

A refused sync at the new place, by the same measurement: the close ends, the log holds 0 bytes live, the next
first open runs whole, and no append that answered `Ok` is absent on the image or the live files in 26 rows; on
the image the log stands at its old length with each of its frames already in the synced main file. The close at
1,002 frames took 14.8 to 17.4 ms as it stood and 16.2 to 17.9 ms with the sync, six runs each on one volume.
These figures are an outside measurement's rows as the lead read them; no step of this ticket ran them.

## What stands at rest

Behind a clean stop of the service, up to the power cut that "Stated limits" names, an empty `spool.db-wal` and
`spool.db-shm` stand beside `spool.db` and `spool.lock`, since `HOLD` stays set: the state that issue 420's head
leaves behind a sole open that wrote nothing.
The landed readers of those two names take it: the spool's first open reads the main file alone, syncs the empty log
and writes nothing again (`empty_log`); the service's set-up finds the index a regular file, and `drop_logs` of
`crates/tod/src/stores.rs` skips a log of 0 bytes. The two expectations "a closed spool" of
`crates/tod/tests/serve_parts.rs` and the three `remove_file` lines that issue 420 added there hold with no line
changed, since the index stands.

One wrong read by the engine, the log's header read wrong once at a start with the files as written, is a stated
limit, and on the default branch since issue 420 landed a log stands behind every sole owner's clean close, so
that limit is met at every start of the service and not only behind a kill; the outside store seat read its end
there as silent, a start that reads healthy while 10 of 10 arrivals that were answered `Ok` have no event. This
change closes that place and leaves the fault: a log with frames still stands behind a kill, behind a file that
holds the mark and behind a close whose handle had closed on an error, so the limit of one wrong read at a start
has those places. The seat read a second end of that wrong read on the default branch: where arrivals came through
the front and were handled, the start behind a clean stop leaves the stored cursor past the emptied spool, and
that start and every later one end unhealthy; with this change the log stands at zero bytes behind a clean stop, and the row
loses nothing, 0 of 90.

The emptying close is the drop of the spool's last handle, and the service reaches that drop where its loop
returns, at the host's wait that answers `Woke::Done`. No production code builds that answer today, and no handler
of a signal stands in the service's crate or in the host's, so a stop of the unit by its stop signal is a kill and
leaves the log as a kill does: the seat read status 143 and a log of 383,192 to 494,432 bytes on this change's
draft, as on the default branch. The deploying ticket gives the service a clean stop as a line of its own scope,
ahead of the first deployment, and that stop is what brings this change's gain to a deployment. The figures of
these two paragraphs are the seat's rows as the lead read them; no step of this ticket ran them.

## The landed cases that turn

Six landed places move, each to an exact equality. `EMPTY` is `(Some(Log(Vec::new())), Some(0))`, the reading of
`kept_log` for a log of 0 bytes and a copied count of 0 in the index.

- L1, `crates/tod-intake-spool/src/tests/unsynced.rs`, named
  `the_last_close_of_a_sole_handle_behind_a_lowered_ack_empties_the_log_and_the_next_first_open_writes_none_of_it`:
  behind the drop of a log that stood with frames `kept_log(&dir) == EMPTY`, where it held those bytes; the next first open's
  `(rewritten, emptied, arrivals)` reads `(Vec::new(), 0, [b, c])`, where it read the log's pieces once.
- L2, named `the_later_of_two_sole_drops_and_a_sole_owner_with_no_ack_each_empty_the_log`: `[stood, EMPTY]` in
  both orders of the drops, where it held `[stood, stood]`, and `EMPTY` behind an owner that made no
  acknowledgement, where it held the log's bytes.
- L3,
  `a_plain_open_beside_a_sole_entry_joins_in_the_sole_mode_and_a_sole_open_beside_a_shared_handle_is_refused`:
  `EMPTY` behind the joined handle's drop, the file's last.
- L4, `crates/tod/tests/serve.rs`, named
  `an_older_spool_main_file_laid_beside_the_empty_log_of_a_newer_life_refuses_the_start`: the newer life's log
  stands at 0 bytes, and the start ends with status 1 and the line "the stored cursor N stands past the last
  position M", M one below N, as before the sole mode. Its reads of a start that came up `healthy` leave; the case
  `an_older_spool_put_back_and_appended_past_the_cursor_ends_the_start_unhealthy_with_spool` holds the refusal's
  health word once L6 lands.
- L5, `crates/tod/tests/serve_failed_write.rs`,
  `a_spool_write_past_a_file_size_limit_ends_the_host_and_the_next_host_binds_each_delivery_once`: the twin's log
  and the limited host's cut are the lengths that each host prints while its handles live, on a line `@log N` of
  `first_host` that the readers of `@reads ` and `@settled` pass over; every expectation keeps its bytes.
- L6, the helper `put_back` of `serve.rs`: its removal of the `-wal` and `-shm` beside each file it writes back
  leaves, and it reads as before the sole mode, since behind a clean stop no frame stands up to the power cut that
  "Stated limits" names.

## The new cases

In `crates/tod-intake-spool/src/tests/unsynced.rs`:

- `a_join_and_its_first_lowered_ack_inside_a_last_close_whose_checkpoint_fails_mark_the_file_and_lose_nothing`.
  The last handle of a sole entry is dropped with a `truncate_sql` whose function records the entry's gate, opens
  the spool by `open`, appends twice and makes the file's first lowered acknowledgement through that joined handle,
  reads both files and answers the engine's I/O error in the place of a refused sync. It runs in two rows, and in
  each an authorizer counts the reads of the busy timeout on the owner's connection: in `restored` the restore of
  the busy timeout passes, and in `restore-refused` the authorizer denies the second read, the restore's, so the
  drop's `Err` arm meets the statement's error. In each row the gate is the dropping thread, the joined handle's
  three answers are `Ok`, the mark stands, both files keep the bytes the function read and keep them behind the
  joined handle's drop, the authorizer counts two reads, and the next first open then empties the log and reads the
  delivery and the acknowledged position.
- `a_last_close_whose_checkpoint_fails_with_no_lowered_ack_or_no_io_error_leaves_the_file_unmarked`. The same
  statement's function joins through `open` and appends twice, and answers an error in two rows: in `unlowered-io`
  the engine's I/O error with no lowered acknowledgement on the file, and in `lowered-full` the engine's full code
  behind the file's first lowered acknowledgement. In each row the file's mark stays clear behind the drop and the
  joined handle's next append passes.
- `a_join_inside_the_close_of_a_sole_owner_s_one_handle_closes_last_and_empties_the_log`. A function's destructor,
  the landed `AtClose`, runs inside the owner's connection close, behind its step and ahead of the release of its
  `Share`: a plain `open` joins, appends and is dropped. Behind the outer drop `kept_log(&dir) == EMPTY`, and the
  next first open reads the arrival.
  Ahead of its join the destructor reads `entry.gate` as `None`: inside the owner's close the gate that the
  owner's step took stands released.
- `a_last_close_whose_checkpoint_a_reader_holds_leaves_the_log_s_bytes_and_loses_nothing`. A connection of the test,
  its own close held, stands in a read transaction at the log's end, and the handle's busy timeout is 3,600 s. The
  log keeps its bytes and the index counts each of its frames copied; behind the reader's close the next first open,
  through `open_sole`, reads and writes the log's header and frames once, empties the log and reads every delivery
  and the acknowledged position.
  A destructor on the owner's connection, the landed `AtClose`, reads `entry.gate` as `None` and `entry.faulted` as
  `false`: inside the connection's close behind a held checkpoint the gate stands released and the file unmarked.
- `a_last_close_that_finds_the_gate_held_by_another_thread_or_its_own_runs_no_checkpoint`. In two rows the case
  writes into the entry's gate another thread's id or the dropping thread's own, through a share that it then
  drops, and drops the sole owner: the log keeps the bytes that stood with frames and the index its copied count,
  and the next first open empties the log and reads the delivery.
- `the_last_close_of_a_handle_that_a_call_left_lowered_runs_no_checkpoint_and_loses_nothing`. A sole owner appends,
  its `lowered` flag is set as the landed case `a_handle_that_a_call_left_lowered_closes_at_its_next_call` sets
  it, and it is dropped as the file's last handle: the log keeps the bytes that stood with frames and the index its
  copied count, and the next first open empties the log and reads the delivery.
- `the_last_close_of_a_shared_handle_prepares_no_checkpoint_statement`. A shared handle on a connection whose
  `Levels` records each statement of the synchronous level, of a transaction and of a checkpoint appends and is
  dropped as the file's last: the close records no statement, and the engine's close removes the log that stood
  with frames and its index.
- `the_arm_that_hands_a_wrapped_truncation_fault_to_the_mark_marks_the_file_under_a_hand_built_fault`, built on the
  helper `pair`: `run` meets the truncating checkpoint's I/O error wrapped in a failed set-back and marks the file by
  the arm that marks a wrapped commit. No production path builds that fault: the road through `ack` hands `run` a
  wrapped full log alone, since `run` runs its truncating checkpoint on an unwrapped full log, so the case hands
  `run` the wrapped fault by hand. The landed case
  `a_lowered_ack_whose_commit_meets_an_io_error_and_whose_set_back_fails_marks_the_file` keeps its bytes.
- `a_sole_owner_s_last_close_opens_the_log_by_its_name_behind_a_complete_truncation_alone`. A profile trace on the
  sole owner's connection acts at the end of the drop's checkpoint statement: it opens the spool by `open`, a join
  inside the close, reads the log's length and renames `spool.db-wal` away, so that the drop's open of the log by
  its path fails; behind the drop the case gives the log its name back. In `lowered`, behind a lowered
  acknowledgement, the log stands at 0 bytes at the statement's end, the failed open marks the file, and the joined
  handle's next append answers the closed handle's text. In `unlowered`, with no acknowledgement, the failed open
  leaves the file unmarked and the append passes. In `held`, a reader at the log's end holds the checkpoint back
  behind a lowered acknowledgement: the log keeps its length, the drop opens no log, the file stays unmarked and the
  append passes. In each row the next first open reads every append that answered `Ok` and the log stands at 0
  bytes.

## What a caller sees

- Behind the drop of the last live handle of a file opened through `open_sole`, with no reader holding the
  checkpoint back, no write, checkpoint or open of the file in flight, no mark and no failed checkpoint, `spool.db-wal` stands at 0 bytes
  beside `spool.db-shm`, and every page stands in `spool.db`. The next first open reads and writes no byte of the
  log. That state holds up to the power cut that "Stated limits" names.
- That drop can wait for another spool's index I/O before it runs its truncating checkpoint. The checkpoint copies
  the frames above the index's copied count, a count with no bound short of `MAX_FRAMES`.
- A drop whose checkpoint fails with the engine's I/O error beside a lowered commit on the file marks the file while
  its entry lives: a handle that joined through the entry answers the closed handle's text at its next call, and an
  open answers `Failed` at "find the spool's log clear of a failed sync" until the entry leaves.
- A handle of the shared mode, and every handle beside a live peer, closes as before.

## The sentences of entry 420 that this entry narrows

Each sentence below is quoted whole from `420-the-spool-s-acknowledgement-commits-with-no-sync-of-its-own.md`, by
its lines in that file, which keeps its bytes, with what holds now.

Lines 189 to 191, under "The eighth condition":

> *A drop.* A handle dropped while the mark stands, a peer that gets no further call, closes as every connection
> of the sole mode does, with no checkpoint of the engine. The drop reads no state, and the handle's share is
> released behind the close as before.

Now the first sentence stands, and such a handle runs no checkpoint of the crate either: `lock` empties its slot.
The second is withdrawn for every handle. For that handle `lock` reads the handle's `lowered` flag and, where it is
clear, the file's mark, and empties the slot. The drop of a live handle reads the entry's `sole`, `faulted`, `gate`,
`shares` and `closing` in its one step. Each handle's share is released behind the close as before.

Lines 320 to 322, point 5 of "The sole owner's mode":

> No close path reads the entry to decide a hold, and none sets one: `shut` and the drop of `IntakeSpool` that the
> eighth condition added are gone, and the four places that called `shut` empty the slot as the default branch
> does.

Now the first clause stands whole: the drop reads the entry to decide its checkpoint, and no close path reads it to
decide a hold or sets one. A drop of `IntakeSpool` stands again, this entry's; `shut` stays gone, and the four places
that called it still empty the slot.

Lines 324 to 326, the same point:

> The log and its index stand behind the last close of every sole owner, also one that made no acknowledgement, and
> the next first open, of either mode, writes the log again and empties it by the step of issue 349.

Now behind the clean close of the last live handle of a sole entry the log stands at 0 bytes beside its index, also
for an owner that made no acknowledgement, and the next first open writes no byte of the log, up to the power cut
that "Stated limits" names. A log with frames stands behind the other close paths of the table above and behind
that power cut, and the next first open writes it again and empties it by that step. The sentence ahead of it, "The
crate's own checkpoints, the threshold's and the truncating one, stay
inside the gate, where the crate reads their errors and sets the mark.", holds for the drop's checkpoint too.

Lines 359 to 361, the first of the mode's costs:

> Behind every stop of the service the spool's log and its index stand beside its main file, and each start writes
> the log again and empties it. A handle runs its threshold checkpoint once the log holds 1,000 frames, which bounds
> the frames a start writes again as far as that checkpoint completes.

Now behind a clean stop the log stands at 0 bytes beside its index, and the start writes no frame again. Behind a
kill that leaves frames, one that starts no drop or one that cuts the checkpoint ahead of the log's truncation, and
behind each other row of the table above that leaves frames, the two sentences hold as written. A power
cut inside the close, between the truncation and the drop's sync of the log, can
bring back frames that the checkpoint synced, beside a main file that holds their pages; the two sentences then
hold too, and the start copies those frames again with no accepted delivery lost.

Lines 364 to 371, the third of the mode's costs:

> A put-back lays the whole spool directory and never a main file beside a standing log. The engine judges a log's
> frames by the log's own header and checksums, so an older main file under a newer log reads as a mix of the two.
> The case `an_older_spool_main_file_laid_beside_the_log_of_a_newer_life_and_then_a_start` of
> `crates/tod/tests/serve.rs` lays that shape on a spool whose three changed pages all stand in the log: the start
> comes up `healthy`, the spool reads the newer life's positions and each delivery has one event. Here nothing is
> lost. No case builds a spool whose tables span more pages than the log's frames hold; there the start either
> refuses by its read of the positions or passes over a mix of two lives.

Now the first two sentences stand for a log that holds frames, which stands behind a kill ahead of the log's
truncation, behind the other rows of the table that leave frames, and behind a power cut that brings back the frames
of a truncation ahead of the drop's sync of the log. Behind a
clean stop the newer life's log stands at 0 bytes, so an older main file laid beside it is the older spool whole. The case, renamed
`an_older_spool_main_file_laid_beside_the_empty_log_of_a_newer_life_refuses_the_start`, lays the same main file:
the start ends with status 1 and the line "the stored cursor N stands past the last position M", M one below N.
The last sentence holds for a log with frames.

Lines 381, 382 and 384, rows of the table of landed cases under "The sole owner's mode":

> | Case | What it holds | Its red run |
> |---|---|---|
> | `the_last_close_of_a_sole_handle_behind_a_lowered_ack_leaves_the_log_to_the_next_first_open` | the last close leaves the log's bytes and the index's count of copied frames; the next first open, by `open` and by `open_sole`, reads and writes the log's header and frames once and empties the log, and reads the last position, the acknowledged position and the two deliveries above it | `admit_as` releases `HOLD` in the sole mode: the log and the index are gone behind the close |
> | `a_sole_handle_that_made_no_ack_closes_with_the_log_kept_in_either_order_of_the_drops` | of two sole handles the one that made no acknowledgement closes with the log kept, in both orders of the drops, with the peer's first lowered acknowledgement behind its last call; a sole owner that made none leaves its log | the close decides its hold from the entry's mark, as `shut` did: behind the second drop the log and the index are gone |
> | `a_plain_open_beside_a_sole_entry_joins_in_the_sole_mode_and_a_sole_open_beside_a_shared_handle_is_refused` | a handle that `open` returns beside a sole entry lowers its acknowledgement and its close, the file's last, leaves the log; the sole open's road with its retry declined answers the held live lock beside a shared handle of the process; on a spool without its lock file a second open of either mode answers it too | none shown |

Now the first case, renamed as L1 names it, reads `EMPTY` behind the last close, and the next first open, by either
road, reads and writes no byte of the log and reads the same positions and deliveries. The second, renamed as L2
names it, reads the log as it stood behind the first drop and `EMPTY` behind the second, in both orders, and
`EMPTY` behind a sole owner that made no acknowledgement. The third reads `EMPTY` behind the joined handle's close,
the file's last, and its other two reads stand. Read from the code, the red run of each of the first two rows stays
red at the head: a plant that lets the engine checkpoint at the close removes the log and the index, which `EMPTY`
does not read.

Lines 582 to 583, under "What no case observes":

> No case of this entry observes a sync call or its absence; a power loss behind an unsynced acknowledgement; a
> failed sync of the log that the kernel reports, since the eighth condition's cases have the engine answer its I/O
> error at the statement and leave no block off the device; the mark under the running service, which the outside
> store seat's row over the service measures; a lowering that fails with the engine's busy code, whose handle is
> kept; the set-back behind a refused commit, whose handle closes; a producer of a second process beside a shared
> handle under a refused sync, where no acknowledgement is lowered; a power loss behind a stop of the service whose
> kept log holds lowered frames; a spool whose tables span more pages than a log's frames hold, under an older main
> file laid beside that log; and the gain.

Now behind a clean stop the kept log holds no frame, so the power loss of lines 582 to 583 is one behind a stop of
another row of the table above, or one between the drop's truncation of the log and its sync. The older main file
of line 583 stands beside a log with frames behind those rows and
behind that power loss. No case of the repository cuts power; the outside rows, pending at this commit, take that
state. The rest of the sentence stands.

Lines 719 to 725, point 4 of "What the mode costs at rest, as measured":

> *The ruling.* This pull request lands as built with both costs stated. A ticket of its own builds a sole owner's
> clean last close that empties the log, with its own review rounds and the seat's rows on its head. In a scratch
> form of 19 lines that close read the default branch's cells: 0 of 1,188 rows under both faults, 0 of 10,655 rows
> of the crash judge, and the lay of point 3 as the default branch reads it. The first deployment waits on that
> ticket. Where that ticket fails its own review, or its rows hold a loss word with no fault, the service's three
> sole sites go back to the plain open by a change of their own ahead of the first deployment.

Now ticket 456 is that ticket, and this entry is its form; its review rounds and the seat's rows on its head follow
its pull request. The scratch form's figures stand as quoted. The first deployment waits on this ticket. The way
back stands as written: where this ticket reaches its third review round with a finding at critical open, or a row
of the seat on its head holds a lost accepted delivery with no fault, it is held, and the service's three sole
sites (the set-up's open, the producer's open, the burst measure's create) go back to the plain open by a change of
their own ahead of the first deployment.

## The rows and the trace

The rows that issue 420's entry reports for the scratch form of this close stand as point 4 above quotes them: 0 of
1,188 rows under both header faults, 0 of 10,655 rows of the crash judge, and the lay of point 3 as the default
branch reads it. That scratch form read `shares == 1` in place and lands in no file. The outside store seat runs the
rows again on this change's head: the scratch form's rows, with its crash judge and the lay of L4; the rows the
scratch form left unrun (a reader at the close; a refused sync of the main file, and of the log beside a joined
handle, inside the close; two sole handles dropped at once from two threads; a last connection closed on an error
arm; the service's stop; the time of the close at 1,000 and at 100,000 frames above the index's copied count, as
"The wait" defines that row); and its unrun cells (with no fault, a stop inside the close and then one inside the
next first open). Those rows on this change's head are pending at this commit: the outside seat runs them, and their
counts stand in the pull request's description, beside one system-call trace of the burst bench at
the base and at the commit that the description names, by the method of "The span's syncs at the base and at the
head" of issue 420's entry. The burst bench's `drive` reads the span's clock while
`on_disk` holds the handle that it made by `create_sole`, so the span holds no drop.

## Resolved

- *Where the choice to empty is taken.* A question that the decision panel's seats put to this ticket named
  `Drop for Share`; the ruling's text, as issue 420's entry holds it, names no place. That destructor runs behind
  the connection's close, with no connection left to run the statement, and under the `INDEXES` mutex. So the
  drop's step takes the choice.
- *A sync of the truncated log.* Behind a truncating checkpoint that answers complete, the drop syncs the emptied
  log, by the lead's ruling of 21 December that the section "The close syncs the emptied log" states.

## Stated limits

- The second row of the table of close paths: a reader at the log's end, a write or checkpoint of another thread,
  an open in flight whose share stands, or a failed checkpoint leaves the log's bytes to the next first open. The
  shares of an open in flight are those that an open, a join through the entry and a replacement take ahead of a
  handle. It is the state of issue 420's head, in which nothing is lost with no fault.
- The drop can wait for `INDEXES`, and its checkpoint copies frames above the index's copied count, unbounded short of `MAX_FRAMES`; a kill
  behind the stop signal leaves the frames for the next first open ahead of the truncation, and an empty log behind
  it.
- No case of the repository reads a drop under a poisoned lock or inside an unwind; the pre-PR gate reads those
  from the code. The spool's enrollment in a formal lane is recorded as later,
  behind the first milestone's gate.
- The log of 0 bytes behind a clean last close is the state at the close. The drop syncs the truncated log behind
  the truncation, so a power cut between the truncation and that sync can bring back frames that the checkpoint
  synced, beside a main file that holds their pages; the next first open then copies them again, and no accepted
  delivery is lost. Each sentence of this entry on an empty log behind a clean close or a clean stop holds behind
  that sync. A put-back still lays the whole spool directory.
- The failed checkpoints of the cases answer their error from a function that stands in the place of the drop's
  statement, so that statement runs no checkpoint I/O and copies no page, and the denied read of the busy timeout
  in `restore-refused` comes from an authorizer of the case. The joined handles' writes and the next first opens
  are the engine's own. The cases read the gate, the mark and both error arms of the drop; a checkpoint that fails
  behind its copy, with a main file that holds some of the pages, is a row of the outside measurement, pending at
  this commit.
- No case of the repository reads a mark that another thread sets between `lock`'s read of the mark and the
  step's read of `entry.faulted`. The two reads differ in that window alone, and a case of it needs two threads at
  a lock in real time.
  In that window the step's read alone keeps the truncating checkpoint off a marked file. A row of the outside
  measurement holds it, read on this change's production file in one process with two threads, where the other
  thread's call marks the file by a failed write of a frame; no round of it refuses a sync. With the step's read
  of the mark taken out, a last drop emptied the log of a marked file in 605 of 820 rounds where the gap between
  the two reads was held open 0.2 ms, in 621 of 820 where it was held open 2 ms, and in 0 of 20,500 where it was
  not held; the code as built did so in 0 of 23,780 rounds. Unheld, the gap measured 0.15 microseconds, where the
  other thread needed at least 20.8 microseconds. No append that answered `Ok` was absent in any judged row. Under
  a mark set by a refused sync beneath a lowered acknowledgement, with that read taken out, the close emptied the
  log and the image lacked 39 of 39 acknowledged appends in 20 of 20 runs; as built, 0, so the read guards a loss.
  These figures are an outside measurement's rows as the lead read them; no step of this ticket ran them.
