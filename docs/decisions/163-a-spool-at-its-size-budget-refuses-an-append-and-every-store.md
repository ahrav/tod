# A spool at its size budget refuses an append, and every stored delivery drains
Area: Intake spool

This records decisions 9 to 11 of the stores' specification: the spool's size budget with its answer
`FILE_FULL`, the capped charge of an advancing acknowledgement, and `open` and `create` as they stand. Before it,
an append was accepted until the main file held 268,386,270 pages, and past that count it answered `LOG_FULL`
behind a truncating checkpoint and a second try that could not help; past 268,394,462 pages every advancing
acknowledgement answered `LOG_FULL` too while the stored deliveries stayed readable, so nothing drained.

**The budget counts used pages.** The used pages are the database's page count less its free-list count. An append
answers `Unavailable` with the public detail `FILE_FULL`, "the spool's file has reached its size budget", where (a)
the used pages stand at 4,194,304 or more, or (b) the page count with the append's reserve of 16,384 frames passes
the handle's frame bound of 268,402,654. The room check that `append` calls under its `BEGIN IMMEDIATE`, before its
first write statement, reads `PRAGMA page_count` through the log in the write's own transaction, and reads `PRAGMA
freelist_count` there only where the page count has reached the budget; no code of the crate holds a page count
against the budget or a cutoff outside a write's transaction. Both causes are decided before the log's length is
read, so a spool at its budget beside a full log answers `FILE_FULL` and runs no checkpoint statement in any mode,
the frame reading included. One private variant of the crate's fault, `FileFull`, carries the answer: it keeps the
connection and is no cause for the write path's truncating checkpoint and second try, which `LOG_FULL`'s variant
alone starts. Where the call's first write transaction finds the spool at its budget, the call issues no position,
writes nothing and runs no checkpoint statement and no second try. A call whose first try meets a full log runs the
truncating checkpoint, and its second try reads both counts again, so another handle's commit between the two can
make that try answer `FILE_FULL` behind the checkpoint. `append` alone answers it; `ack` reads no budget and never
answers it.

**The order of `append`'s answers** is: a closed handle; the two size refusals of an arrival; a write lock not
free within the busy timeout; damage; `EXHAUSTED`; `FILE_FULL`; a failed read of the log's metadata or header;
`LOG_FULL`.

**The value** is 2^22 pages, 16 GiB at the 4,096-byte pages that `create` lays. It is an unmeasured operating
figure that the deployment's measurements of workload and disk can change by a decision file. It is the private
constant `BUDGET`, copied into the handle's field `budget`, which unit tests lower, as the frame bound's
`MAX_FRAMES` is copied into `frames`. The room check's caller names its write, an append or an advancing
acknowledgement, in place of a frame count. The constant `GROWTH` keeps its name and its value of 8,192 frames.

**How long `FILE_FULL` lasts.** Cause (a) ends once acknowledgements have freed pages so that the used pages stand
under the budget: the next append passes, and the page count has not fallen. Pages that acknowledgements do not
free count as used; each source's row stays for the life of the spool. Cause (b) does not end, so there
`Unavailable` names a condition that does not pass. Only a file that an earlier version of the spool grew past
268,386,270 pages meets it: this version's appends raise the page count to 4,198,834 at most, the last admitted
count of 4,194,303 and the 4,531 pages that `67-the-spool-s-writes-keep-the-log-within-the-frame-bound.md`
derives for one append, and a drain, by the engine's allocation rule as read, adds far less than the rest.

**What the callers do.** The producer keeps the arrival and appends it again under the same key. Where every source
the host feeds is drained and `append` still answers `FILE_FULL`, the host makes the later spool through
`IntakeSpool::replacement`, where its floor of two milliseconds admits one. The budget is the spool's own; a full
disk is an engine error of the write, after which the handle has failed.

**An advancing acknowledgement reserves 8,192 frames and the lesser of the page count and 255,852,544.** The
constant is 244 frames for each of the 2^20 deliveries a source can hold, the private constant `DRAIN`, 244 * 2^20.
244 is 2 * (5 * 20 + 2) + 40: one delete in the table and one in the index, each with at most 5 pages of a balance
at each of 20 levels and the entry's page and the leaf whose cell moves up, and 40 trunk pages of a freed overflow
chain. The 40 trunk pages hold at a usable size equal to the page size, the size `create` lays with no reserve: on
512-byte pages a trunk lists 120 leaves, an overflow page holds 508 bytes, and the largest row's chain of at most
4,129 pages writes at most 36 trunk pages. The bound was read from the engine's delete and rebalance rules on a
build without secure delete. It rests on two facts of the build: a freed page is written only where it becomes a
trunk of the free list, unless secure delete is on; the workspace's bundled engine is compiled with neither
`SQLITE_SECURE_DELETE` nor `SQLITE_FAST_SECURE_DELETE`, and the spool sets no `secure_delete` by pragma. On
512-byte pages, an acknowledgement of one delivery at both size bounds of `append` left 39 frames in a truncated
log, and one of four such deliveries 142. The charge is never above the earlier one, the page count and 8,192, and
equals it for a file of fewer pages than the constant. The largest reserve is 255,860,736 frames; two constant
assertions hold it and the budget's reserve, 4,194,304 + 16,384 frames, at or under the frame bound.

**The drain's promise.** So, on a handle the crate makes, no write answers `LOG_FULL` beside an empty log, and each
stored delivery that is read can be acknowledged in one commit, provided that nothing holds the full-log checkpoint
back for good, the files can be written and synced, and the file is below the engine's last page or holds a free
page. Each text of this change that states the promise carries these three conditions. A charge by the count of
deliveries released is not built: it spares a truncating checkpoint beside a log that leaves the constant no room.

**`open`, `create`, the file check and the frame bound stay as they are.** No check at `open` reads the budget or
a cutoff; `open`'s file check still holds the file's length in pages and the pager's page limit against the
engine's last page. A file that an earlier version grew past the budget, or past either earlier cutoff (268,386,270
pages for an append, 268,394,462 for an advancing acknowledgement), opens, reads and acknowledges under the drain's
conditions, and refuses appends as the budget has it. A refusal at `open` for a page count past a cutoff is not
built again: it was built as `7b45293` and reverted as `52d4629`, since a refused file's stored deliveries became
unreadable; a file that opened before that commit kept its deliveries readable, and after it no reader could take
them in.

**The rustdoc.** The rustdoc of `LOG_FULL` loses its clause on a page count that alone leaves an append no room,
since that append now answers `FILE_FULL`, and `LOG_FULL` now lasts only while a reader's snapshot or another
writer holds the truncating checkpoint back. The handle's rustdoc adds `FILE_FULL` to the answers after which the
same handle goes on. Step (1) of the host's order in `replacement`'s rustdoc names `FILE_FULL` where it named a
persistent, size-based refusal of `append`.

**Cases.** `a_spool_at_its_budget_refuses_an_append_and_runs_no_checkpoint` plants 4,194,303 used pages by the main
file's header beside a sparse length: an append that allocates one page passes with one `BEGIN`, no checkpoint
statement and no reading of the free-list count, the used pages read back as 4,194,304, and the next appends
answer `FILE_FULL` on two handles, each refused call on the hooked handle with one `BEGIN` and no checkpoint
statement, beside a full log too; a control row shows the hook counting a checkpoint statement; the log keeps its
length, and `read`, `ack`, `acked` and `left` answer on the refused handle. `a_drained_spool_appends_again` lowers
the budget, appends until one append is refused, acknowledges, and appends again with the page count of the
refusal. `an_append_at_the_bound_leaves_room_to_acknowledge_it` asserts `FILE_FULL` for the append that the page
count alone refuses, again after the acknowledgement, and one `BEGIN` with no checkpoint statement on a hooked
handle. `a_file_between_the_two_cutoffs_opens_and_drains` returns from `52d4629`'s revert with its helper, over the
page counts 4,194,305, 268,386,271, 268,394,462 and 268,394,463: the file opens, reads its delivery, refuses an
append with `FILE_FULL`, takes the advancing acknowledgement, keeps a free-list count of 0 and a page count at
least the planted one, and a new `open` keeps the acknowledged position. The control
`an_acknowledgement_of_the_largest_deliveries_writes_fewer_frames_than_its_charge` leaves at most 976 frames in a
truncated log behind one acknowledgement of four deliveries at both size bounds, on 512-byte pages; it is the
tree's one guard of the constant 244, and it reads `PRAGMA secure_delete` as 0 on its handle. No case plants a
file at the engine's last page with no free page, no case holds a truncation back above 255,852,544 pages, and no
case holds the charge to a frame.

This file replaces sentences of these entries:

- `67-the-frame-bound-stands-at-the-engine-s-unix-index-limit.md`: its paragraph "The bound caps the main file
  too" is replaced. An append past 268,386,270 pages answers `FILE_FULL` with no checkpoint, an advancing
  acknowledgement reserves the capped charge and passes past 268,394,462 pages, and the main file's size budget
  stands here.
- `67-an-append-reserves-the-room-of-the-acknowledgement-that-drai.md`: the advancing acknowledgement's reserve of
  the page count and `GROWTH` is replaced by `GROWTH` and the lesser of the page count and 255,852,544, and its
  sentence "Where the page count alone refuses an append, the refusal holds after the last close too, and the
  producer keeps the arrival for the replacement spool, as with `EXHAUSTED`; the acknowledgements still drain the
  spool" is replaced: that refusal is cause (b) of `FILE_FULL`, and the drain holds under the three conditions
  above.
- `67-the-spool-s-writes-keep-the-log-within-the-frame-bound.md`: in the reserve's derivation, "One write so adds at
  most the page count before it and 4,655 frames" stands for an append. An advancing acknowledgement changes at
  most the lesser of the page count and 244 pages for each delivery it releases, of at most 2^20, beside the
  frames that `GROWTH` covers, so its charge counts the lesser of the page count and 255,852,544.
- `162-replace-a-spool-through-one-checked-call-on-its-handle.md`: in step (1) of the host's order, "a refusal of
  `append` that lasts because of the file's size" reads `FILE_FULL`. Its sentences "A spool that refuses appends
  for `EXHAUSTED`, or for its size while an acknowledgement's smaller reserve still fits, drains by the same calls.
  Where the file's page count leaves an advancing acknowledgement no room even with an empty log, `ack` answers
  `LOG_FULL` and the drain halts there; the host then keeps the kernel on the old spool, and making the
  replacement leaves that answer of the old spool as it stands" are replaced: a spool that can no longer append
  drains by the same calls for either cause, `EXHAUSTED` or `FILE_FULL`, under the drain's three conditions.
