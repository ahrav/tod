# A spool at its size budget refuses an append, and every stored delivery drains
Area: Intake spool

This records decisions 9 to 11 of the stores' specification: the spool's size budget with its answer
`FILE_FULL`, the capped charge of an advancing acknowledgement, and `open` and `create` as they stand. Before it,
an append was accepted until the main file held 268,386,270 pages, and past that count it answered `LOG_FULL`
behind a truncating checkpoint and a second try that could not help; past 268,394,462 pages every advancing
acknowledgement answered `LOG_FULL` too while the stored deliveries stayed readable, so nothing drained.

**The budget counts used pages.** The used pages are the database's page count less its free-list count. An
append answers `Unavailable` with the public detail `FILE_FULL`, "the spool's file has reached its size
budget", where (a) the used pages stand at 4,194,304 or more, or (b) the page count with the append's reserve of
16,384 frames passes the handle's frame bound of 268,402,654. The room check that `append` calls under its
`BEGIN IMMEDIATE`, before its first write statement, reads `PRAGMA page_count` through the log in the write's own
transaction, and reads `PRAGMA freelist_count` there only where the page count has reached the budget; no code of
the crate holds a page count against the budget or a cutoff outside a write's transaction. The check reads the
free-list count as the header's unsigned 32-bit field, which the engine returns through a signed integer. A count
that leaves fewer than 5 used pages, page 1 and the four roots that layout 1 lays, is damage of the file: the
append answers "check the log's room failed with code 11" and closes the handle. The check holds the count's
range only and reads no free-list chain. Cause (b) is decided first, so a file past the frame bound's cutoff
reads no free-list count. Both causes are
decided before the log's length is read, so a spool at its budget beside a full log answers `FILE_FULL` and runs
no checkpoint statement in any mode, the frame reading included. One private variant of the crate's fault,
`FileFull`, carries the answer: it keeps the connection and is no cause for the write path's truncating checkpoint
and second try, which `LOG_FULL`'s variant alone starts. Where the call's first write transaction finds the spool
at its budget, the call issues no position, writes nothing and runs no checkpoint statement and no second try. A
call whose first try meets a full log runs the truncating checkpoint, and its second try reads both counts again;
where that try meets the budget, because another handle's commit reached it in between, the call answers
`LOG_FULL`, so a `FILE_FULL` answer always comes from the call's first try. `append` alone answers it; `ack`
reads no budget and never answers it.

**The order of `append`'s answers** is: a closed handle; the two size refusals of an arrival; a write lock not
free within the busy timeout; damage; `EXHAUSTED`; `FILE_FULL`, with an impossible free-list count at its step;
a failed read of the log's metadata or header; `LOG_FULL`.

**The value** is 2^22 pages, 16 GiB at the 4,096-byte pages that `create` lays. It is an unmeasured operating
figure that the deployment's measurements of workload and disk can change by a decision file. It is the private
constant `BUDGET`, copied into the handle's field `budget`, which unit tests lower, as the frame bound's
`MAX_FRAMES` is copied into `frames`. The room check's caller names its write, an append or an advancing
acknowledgement, in place of a frame count. The constant `GROWTH` keeps its name and its value of 8,192 frames.

**How long `FILE_FULL` lasts.** Cause (a) ends once acknowledgements have freed pages so that the used pages stand
under the budget: the next append passes, and the page count has not fallen. Pages that acknowledgements do not
free count as used; each source's row stays for the life of the spool. Cause (b) does not end, so there
`Unavailable` names a condition that does not pass. The cutoff of 268,386,270 pages is a check at the start of
an append alone; no write is refused for raising the page count past it. A file meets cause (b) where an earlier
version of the spool grew it past the cutoff, or grew it to within a drain's growth under it, which later
acknowledgements can carry across. This version's appends raise the page count to 4,198,834 at most, the last
admitted count of 4,194,303 and the 4,531 pages that `67-the-spool-s-writes-keep-the-log-within-the-frame-bound.md`
derives for one append; an acknowledgement can raise it too, as the split in the drain's promise below shows, and
a drain's growth, by the engine's allocation rule as read, stands far under the rest. A third
constant assertion holds the budget with one more `GROWTH`, which covers that last append's 4,531 pages, beside
the next append's reserve, at or under the frame bound; a drain's growth stays argued.

**What the callers do.** The producer keeps the arrival and appends it again under the same key. Where every source
the host feeds is drained and `append` still answers `FILE_FULL`, the host makes the later spool through
`IntakeSpool::replacement`, where its floor of two milliseconds admits one. The budget is the spool's own; a full
disk is an engine error of the write, after which the handle has failed.

**An advancing acknowledgement reserves 8,192 frames and the lesser of the page count and 255,852,544.** The
constant is 244 frames for each of the 2^20 deliveries a source can hold, the private constant `DRAIN`, 244 *
2^20, which a constant assertion pins to 255,852,544. The log takes one frame for each distinct page that a
transaction changes, since the engine overwrites the frame that an earlier spill of the same transaction wrote.
For each delivery the acknowledgement deletes, 244 is 2 * (5 * 20 + 2) + 40: one delete in the table and one in
the index, each changing at most 5 pages of a balance at each of 20 levels, the entry's page and the leaf whose
cell moves up; and 40 pages of the free list. A balance that takes a page from the free list changes the first
trunk and writes the page it takes, which its 5 pages at that level count. A page freed onto the free list as a
leaf adds no frame of its own: the engine frames only the pages that the transaction changed, a freed overflow
page that the delete only read stays unchanged, and a page that the transaction had changed is counted already.
The free list's first trunk and each new trunk are changed pages. At a usable size equal to the page size, the
size `create` lays with no reserve, a trunk on 512-byte pages lists 120 leaves and an overflow page holds 508
bytes, so one delivery frees at most 4,129 overflow pages of its row, 2 of its index entry, whose source runs to
256 bytes, and 2 pages at each of 20 levels of each tree's balance, 4,211 pages; they make at most 35 new trunks,
36 trunk pages with the first, under 40, and a larger page holds more leaves a trunk and needs fewer overflow
pages. At the engine's least usable size, 480 bytes, a trunk lists 112 leaves and an overflow page holds 476
bytes: the 4,406 overflow pages of the row and the 2 of its index entry make at most 40 trunk pages with the
first, and the pages that a balance frees, among the 5 it changes at its level, can take leaf slots that call for
one trunk more; the 20 levels stand above the depth of about 14 that a file under the frame bound holds at a
fanout of 4, and that slack covers it. An allocation changes the free list's first trunk, one distinct page until
that trunk empties, and an emptied trunk is itself the page allocated. Page 1,
the source row's leaf and its balance, the commit frame's copy and the sector padding change once for the whole
transaction and stand in `GROWTH`. The derivation rests on two facts of the build: secure delete writes every
freed page, and the workspace's bundled engine is compiled with neither `SQLITE_SECURE_DELETE` nor
`SQLITE_FAST_SECURE_DELETE`, and the spool sets no `secure_delete` by pragma. The bound is argued from the
engine's code, and no case measures its worst case. On 512-byte pages, an acknowledgement of one delivery at both
size bounds of `append` left 39 frames in a truncated log, and one of four such deliveries 142. The charge is
never above the earlier one, the page count and 8,192, and equals it for a file of fewer pages than the constant.
The largest reserve is 255,860,736 frames; constant assertions hold it and the budget's reserve, 4,194,304 +
16,384 frames, at or under the frame bound.

**The cap holds for a plain file with one row a position.** The derivation counts a file whose auto-vacuum is
off and whose secure delete is not full, as every file `create` lays on the workspace's build, and one delivery
row for each covered position, which the unique index `delivery_position` keeps. `open` checks none of the
three, so where the page count passes 255,852,544 the acknowledgement checks them in its own write transaction,
before its `UPDATE`. It counts the delivery rows that its `DELETE` covers, at most one more than the positions it
acknowledges by `LIMIT`, and answers damage, closing the handle and moving no position, where they pass those
positions: the cap needs the count of deleted rows, and a file without the unique index can hold more. It reads
`PRAGMA auto_vacuum` and, for a plain file, `PRAGMA secure_delete`. Full secure delete on a plain file retains the
page-count charge because SQLite writes every freed page. Auto-vacuum retains that charge through 268,394,462
pages. Above that size even an empty log cannot fit the page-count charge, so the acknowledgement also computes
a bound on the pages its delete and the engine's vacuum can change. At or below
255,852,544 pages the charge is the page count and 8,192, which bounds every write, and the acknowledgement runs
no added statement.

**Auto-vacuum above the page-count cutoff.** A file with auto-vacuum above 268,394,462 pages takes a derived charge
in place of its page count. With n the count of delivery rows the acknowledgement covers, and f the header's
free-list count under full vacuum and 0 under incremental vacuum, the charge is 44,739,243 + 8 * (f + (n + 1) *
8,192), kept between 255,852,544 and the file's page count, and the acknowledgement reserves it and 8,192 frames.
The derivation: charge every pointer-map page in the largest SQLite database, 4,294,967,294 pages: at 480 usable
bytes each map holds at least 96 five-byte entries, which gives 44,739,243 maps. For non-map pages charge 8,192 per
covered delivery plus 8,192 for the source update. This bounds the delivery and index overflow, the tree balances
and the freelist changes counted above even if each freed page is written. Full vacuum at commit can also move one
live page for each available free slot, including slots already free before the delete. Incremental vacuum does not
move pages at commit. Count eight non-map pages for each charged page or pre-existing full-vacuum free slot: this
covers the original change, the relocated page, its parent's pointer and freelist trunk changes. Child back-pointers
are in the separately charged maps. Keep the result between the plain-file cap and the file's page count and add the
ordinary commit margin. The factor of eight is argued from the engine's code, and no case measures its worst case.

**The derived charge's limit.** The drain's promise below is stated over a plain file. For a file with auto-vacuum
above 268,394,462 pages the reserve fits beside an empty log while the derived charge stands at or under
268,394,462, the frame bound less 8,192 frames: while f + (n + 1) * 8,192 stands at or under 27,956,902. Past that
the acknowledgement answers `LOG_FULL` beside an empty log and moves no position. So a full-vacuum file whose
free-list count stands at 27,940,519 or more refuses the acknowledgement of one delivery, and a file in either
vacuum mode refuses one acknowledgement of 3,412 deliveries or more. A seat of the decision panel measured both
figures at `f0ef6da1`. The case `a_large_auto_vacuum_file_reserves_the_derived_charge_above_its_floor` repeats
both plants on files past 268,394,462 pages, beside an empty log and under the frame bound a handle starts with.
Under full vacuum a planted free-list count of 27,940,519 answers `LOG_FULL` and writes no frame, and 27,940,518
passes the room check: the planted count has no free list behind it, and the commit fails with the engine's code
11 and closes the handle. In each vacuum mode one acknowledgement of 3,412 deliveries answers `LOG_FULL` and one
of 3,411 commits.
`open` goes on admitting such a file, and its
stored deliveries read. An acknowledgement of fewer deliveries passes the second figure, and the kernel's `intake`
acknowledges behind each chunk of at most 30. The first figure has no such way out through the spool: an append
to that file answers `FILE_FULL` and the acknowledgement `LOG_FULL`, so no commit of the spool lowers the
free-list count. The engine's full vacuum empties the free list at each commit, so such a count stands at rest
only in a file that something other than a full-vacuum commit wrote.

**The drain's promise.** So, on a handle the crate makes over a plain file with one row a position, no write
answers `LOG_FULL` for want of room beside an empty log, and each stored delivery that is read can be acknowledged
in one commit, provided that nothing holds the full-log checkpoint
back for good, the files can be written and synced, and the engine can allocate the pages that the
acknowledgement's update and delete take before they free one. The specification words the third condition as a
file below the engine's last page or holding a free page, which admits one page, and one page is short where the
update widens the source row on a full leaf. The update rewrites the source row at its size where the acknowledged
position keeps its integer width, as every position of a spool with a base of 2^47 or more does, which `create`
gives for a `now` of 2^27 milliseconds or more. For a smaller base the row widens where the position passes 2^23,
2^31 or 2^47, and a full leaf then splits: at a root leaf that takes two pages, and one more at each level above.
The delete's balances can take pages too, from the free list that its freed pages feed. An append is refused
before the page count passes 268,386,270, some 4,026,000,000 pages under the engine's last page of 4,294,967,294,
so on a spool that this crate grew the third condition holds with that margin, as argued and not measured; it
binds a connection whose page limit was lowered, or a file grown by other means. The case
`an_acknowledgement_that_widens_the_source_row_on_a_full_leaf_takes_two_pages` shows the split: with one
allocatable page the acknowledgement fails with the engine's code 13 and closes the handle, and with two it
commits. An append whose second try behind a completed truncation meets the budget answers `LOG_FULL` once
with the log emptied, and a fresh append then answers `FILE_FULL`; that answer names no want of log room. Each
text of this change that states the promise carries these three conditions. A charge by the count
of deliveries released is not built: it spares a truncating checkpoint beside a log that leaves the constant no
room.

**`open`, `create`, the file check and the frame bound stay as they are.** No check at `open` reads the budget or
a cutoff; `open`'s file check still holds the file's length in pages and the pager's page limit against the
engine's last page. A file that an earlier version grew past the budget, or past either earlier cutoff (268,386,270
pages for an append, 268,394,462 for an advancing acknowledgement), opens, reads and acknowledges under the drain's
conditions, and refuses appends as the budget has it. A refusal at `open` for a page count past a cutoff is not
built again: it was built as `7b45293` and reverted as `52d4629`, since a refused file's stored deliveries became
unreadable; a file that opened before that commit kept its deliveries readable, and after it no reader could take
them in.

**The public errors.** The truncating checkpoint runs when the first try finds no log room. Only a completed
checkpoint permits a second try; a held checkpoint answers `LOG_FULL` immediately. If an append's second try
meets the file budget, it answers `LOG_FULL` once and a fresh append then answers `FILE_FULL`. `FILE_FULL`
documents the producer's retry and replacement rules. Only `append` returns that detail.

**Cases.** `a_spool_at_its_budget_refuses_an_append_and_runs_no_checkpoint` plants 4,194,303 used pages by the main
file's header beside a sparse length: an append that allocates one page passes with one `BEGIN`, no checkpoint
statement and no reading of the free-list count, the used pages read back as 4,194,304, and the next appends
answer `FILE_FULL` on two handles, each refused call on the hooked handle with one `BEGIN` and no checkpoint
statement, beside a full log too; a control row shows the hook counting a checkpoint statement; the log keeps its
length, and `read`, `ack`, `acked` and `left` answer on the refused handle. A second acknowledgement there, beside
a denied free-list reading, moves the cursor to the source's last position: both handles read it, and the stored
rows hold that cursor and no delivery row. `a_drained_spool_appends_again` lowers
the budget, appends until one append is refused, acknowledges, and appends again at the budget that refused with
the page count of the refusal; beside the nonempty free list a budget of the used pages then refuses and one
page more admits. `an_append_at_the_bound_leaves_room_to_acknowledge_it` asserts `FILE_FULL` for the append that
the page count alone refuses, again after the acknowledgement, and one `BEGIN` with no checkpoint or free-list
statement on a hooked handle whose budget the page count has reached.
`a_file_between_the_two_cutoffs_opens_and_drains` returns from `52d4629`'s revert with its helper, over the page
counts 4,194,305, 268,386,271, 268,394,462 and 268,394,463: the file opens, reads its delivery, refuses an
append with `FILE_FULL`, answers `LOG_FULL` to the advancing acknowledgement beside an empty log under a frame
bound one frame below its charge, takes it at a bound of the charge, keeps a free-list count of 0 and a page count
at least the planted one, and a new `open` keeps the acknowledged position; a second source's two deliveries
stay stored behind that acknowledgement and are released by one acknowledgement behind the new `open`, and the
helper's guard leaves the main file at no length. The control
`an_acknowledgement_of_the_largest_deliveries_writes_fewer_frames_than_its_charge` leaves at most 976 frames in a
truncated log behind one acknowledgement of four deliveries at both size bounds, on 512-byte pages, and moves the
cursor to the fourth position with no delivery left; it is the tree's one guard of the constant 244, and it reads
`PRAGMA secure_delete` as 0 on its handle.
`a_peer_commit_before_the_write_lock_meets_the_budget_under_it` commits a peer's append from the hooked handle's
`BEGIN` authorization: at the call's first `BEGIN` the append answers `FILE_FULL`, and at the retry's `BEGIN`
behind a completed truncation it answers `LOG_FULL`, then a fresh append answers `FILE_FULL` with one `BEGIN`;
where a peer's write at a later retry's `BEGIN` leaves the source's row damaged, that retry answers damage and
the handle closes.
`file_full_answers_ahead_of_a_failed_read_of_the_logs_metadata` points a hooked handle's log at a name too long to
read, and then at a dangling link whose header cannot be opened: each cause answers `FILE_FULL` ahead of the
metadata, the used pages ahead of the header, and with neither the append fails at that step and closes the
handle. `a_free_list_count_at_or_above_the_page_count_is_damage` plants free-list counts of 4 and 1 under the
page count, the page count, one above it, 2^31 and 2^32 - 1 at the budget.
`the_capped_charge_holds_on_a_plain_file_with_one_row_a_position` lays files at 268,394,462 pages with full secure
delete, with full and with incremental auto-vacuum, with fast secure delete, and with a repeated delivery row and
no unique index: the first three answer `LOG_FULL` beside a frame bound of the capped charge and beside one a
frame under the page count's charge, and pass at that charge; the file with fast secure delete answers `LOG_FULL`
one frame under the capped charge and passes at it; and the last answers damage with its cursor and rows
unchanged, and the next call on its handle answers a closed handle. Each file reads its planted page count back.
`a_large_auto_vacuum_file_acknowledges_its_next_delivery` plants 268,394,463 pages under full and under
incremental auto-vacuum: the acknowledgement of one delivery answers `LOG_FULL` one frame under a bound of
255,860,736 frames and commits at the bound a handle starts with, and a new `open` keeps the cursor. Its
full-vacuum half has a control with free pages at rest, 100 or more by its assertion and 118 as read, freed
under incremental vacuum before the header's mode word is set to full, and a live delivery's pages behind them.
There the commit of one acknowledged delivery, taken at a bound of 255,860,736 frames, moves the live pages into
the free slots, empties the free list and cuts the file by the free pages; it left 124 frames in the log as
read. The control holds those frames above one and at or under eight for each free page, the derived charge's
count for a free slot, which it states as a literal: beside so few free pages the charge stands at its floor of
255,852,544. The moved delivery reads back behind a new `open`.
`a_large_auto_vacuum_file_reserves_the_derived_charge_above_its_floor` holds the derived charge above that floor.
In each vacuum mode it lays a file past 268,394,462 pages with free pages at rest, 100 or more by its assertion
and 118 as read, and the small deliveries of three sources. One acknowledgement of 3,222 deliveries answers
`LOG_FULL` one frame under a bound of 44,739,243 + 8 * (f + 3,223 * 8,192) and 8,192 frames and commits at that
bound, with f the free pages at rest under full vacuum and 0 under incremental vacuum. Under the frame bound a
handle starts with, beside an empty log, one acknowledgement of 3,412 deliveries answers `LOG_FULL`, moves no
position and writes no frame, and one of 3,411 commits. Under a raised bound the page count caps the derived
charge of 3,412 deliveries: the acknowledgement answers `LOG_FULL` one frame under the page count and 8,192
frames and commits at it. A new `open` keeps the three cursors. On files of 268,394,463 pages with a planted
free-list count, the acknowledgement of one delivery answers `LOG_FULL` at a count of 27,940,519 under full
vacuum and commits at that count under incremental vacuum; at 27,940,518 under full vacuum it passes the room
check, and its commit fails with the engine's code 11 and closes the handle.
`an_append_at_the_budget_answers_the_public_file_full`, in the crate's integration tests, names the constant by
the path `tod_intake_spool::FILE_FULL`: on a spool that `create` made, an append passes at 4,194,303 used pages
and answers `Unavailable` with the constant at 4,194,304.
`an_acknowledgement_runs_its_added_statements_only_above_the_constant` plants 255,852,544 and 255,852,545 pages
under a hooked handle: at the first count the acknowledgement reads the page count alone behind its `BEGIN`, and
at the second it reads `auto_vacuum` and `secure_delete` too and prepares more `SELECT` statements.
`at_the_budget_damage_and_exhausted_answer_ahead_of_file_full` holds the order of `append`'s answers for each
cause of `FILE_FULL`: where a source with positions left answers `FILE_FULL`, a damaged source answers damage
and closes the handle, and an exhausted source answers `EXHAUSTED`.
`a_file_of_the_layouts_five_pages_is_sound_at_the_budget` reads a new spool as five pages with no free page: it
answers `FILE_FULL` at a budget of five and takes an append at a budget of six.
`a_page_count_past_the_cutoff_refuses_an_append_under_the_budget` plants 268,386,270 and 268,386,271 pages beside a
free-list count that leaves 4,194,303 used pages, under the frame bound a handle starts with: at the first count
an append passes behind one reading of the free-list count, and at the second it answers `FILE_FULL` with no such
reading and no checkpoint statement. The refused append runs no write statement, both handles read the source's
last position as it stood, and the stored rows equal those read before the call; the passing append is the
control, whose write statements the hook counts and whose stored rows change.
`a_full_log_write_whose_rollback_fails_answers_log_full_and_closes_the_handle`, ticket 161's case, holds one
further row for the budget, on a handle whose budget is lowered to the file's used pages. Behind an allowed
rollback an append answers `FILE_FULL` and the handle goes on. Behind a denied rollback the append answers
`FILE_FULL`, the hook counts one denial and no checkpoint or write statement, the handle closes, and a new `open`
reads the source's last position and its cursor as they stood.
`an_acknowledgement_that_widens_the_source_row_on_a_full_leaf_takes_two_pages` is
the drain's third condition. No case plants a file at the engine's last page with no free page, and no case holds
a truncation back above 255,852,544 pages.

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
- `67-the-spool-s-writes-keep-the-log-within-the-frame-bound.md`: in the reserve's derivation, "One write so adds
  at most the page count before it and 4,655 frames" stands for an append. An advancing acknowledgement changes at
  most the lesser of the page count and 244 pages for each delivery it releases, of at most 2^20, beside the
  frames that `GROWTH` covers, so its charge counts the lesser of the page count and 255,852,544. Its sentence
  "An acknowledgement's `UPDATE` rewrites the source row at its size, since every position is an eight-byte
  integer" holds for a base of 2^47 or more; for a smaller base the row widens as the drain's promise above
  states, and the split's pages, at most 41 at 20 levels, stand in the frames of `GROWTH`. Its first paragraph's
  "`room` charges the main file's page count against the frame bound, so that bound caps the main file too"
  reads: an append whose page count with 16,384 frames passes the bound answers `FILE_FULL`.
- `67-the-spool-takes-six-file-rules.md`: its sentences from "The spool's byte bound is the frame bound's cap on
  the main file" through "belongs to the checkpoint policy of the defect ticket over the three stores" are
  replaced: the budget of used pages above caps appends, an append past 268,386,270 pages answers `FILE_FULL`, and
  an advancing acknowledgement takes the capped charge at every page count under the drain's three conditions.
  The budget counts used pages and sets no limit on the file's bytes. Its sentence on a full disk and a shared
  filesystem stands.
- `67-what-the-spool-defends.md`: its sentence "`append` and the advancing `ack` refuse with `LOG_FULL`, under the
  write lock and before their first write, a write after which the log with the file's page count and 8,192
  frames more would pass `u32::MAX - 4096` frames" reads: under the write lock and before their first write,
  `append` refuses with `FILE_FULL` where its page count with 16,384 frames passes the frame bound of 268,402,654,
  and with `LOG_FULL`
  where the log with that reserve passes it, and the advancing `ack` refuses with `LOG_FULL` where the log with
  8,192 frames and the lesser of the page count and 255,852,544 passes it.
- `67-an-append-reserves-the-room-of-the-acknowledgement-that-drai.md`: its sentence on `within`, which answers
  that a reserve above the bound leaves no room before it reads the log's header, stands for an acknowledgement;
  an append with that reserve answers `FILE_FULL` before `within` runs.
- `67-log-full-answers-unavailable-and-keeps-the-handle.md`: the private variant it names `Full` is named
  `LogFull`, beside `FileFull`.
- `162-replace-a-spool-through-one-checked-call-on-its-handle.md`: in step (1) of the host's order, "a refusal of
  `append` that lasts because of the file's size" reads `FILE_FULL`. Its sentences "A spool that refuses appends
  for `EXHAUSTED`, or for its size while an acknowledgement's smaller reserve still fits, drains by the same calls.
  Where the file's page count leaves an advancing acknowledgement no room even with an empty log, `ack` answers
  `LOG_FULL` and the drain halts there; the host then keeps the kernel on the old spool, and making the
  replacement leaves that answer of the old spool as it stands" are replaced: a spool that can no longer append
  drains by the same calls for either cause, `EXHAUSTED` or `FILE_FULL`, under the drain's three conditions.
