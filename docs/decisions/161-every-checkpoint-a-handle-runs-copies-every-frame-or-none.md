# Every checkpoint a handle runs copies every frame or none
Area: Intake spool

A checkpoint that is held back could mark a prefix of the log as copied before the main file was synced: the
engine's automatic checkpoint, and a full or truncating checkpoint whose busy handler gives up, which then
"proceeds from that point in the same way as SQLITE_CHECKPOINT_PASSIVE"
(https://www.sqlite.org/c3ref/wal_checkpoint_v2.html). A later checkpoint skips those frames, so a lost write
of the main file lost deliveries that `append` had accepted. A handle that waited for the writer lock beside a
producer that appends back to back was starved, since the engine's own handler sleeps 1 to 100 ms between
tries.

**No automatic checkpoint.** A kept connection sets `wal_autocheckpoint` to 0 once its check of the file has
passed; a failed setting answers `Failed` from `open` or `create` at "turn the automatic checkpoint off".

**Two checkpoints of the handle's own.** A write reads the log file's length under the write lock, before it
writes, and notes whether the log is long enough to hold the threshold, 1,000 frames of the main file's page
size, kept in a field of the handle that unit tests lower. Behind the commit of a write that found it so, and
at no other point, the handle reads the log's frame count and copied count with `PRAGMA
main.wal_checkpoint(NOOP)`, which copies nothing; the commit that carries the log to the threshold runs no
reading. Where the reading shows the threshold's frames or more and more frames than the copied count, the
handle runs `PRAGMA main.wal_checkpoint(FULL)`; a held-back attempt is made again behind the next commit
whose reading shows the same. Where a write finds that the log has no room, it rolls its transaction back
and ends without writing, the handle runs `PRAGMA main.wal_checkpoint(TRUNCATE)`, and where that checkpoint
completes the write runs once more; a held-back one answers `LOG_FULL`. A rollback that fails answers its own
step, "roll the append back" or "roll the acknowledgement back", with the engine's code, and closes the handle;
no checkpoint statement and no second run follow it, and the function that runs a call runs the truncation
only on a connection outside a transaction. No other answer of a write starts a checkpoint statement or a
second run. Each statement runs outside a transaction and names the
schema; the binding's own checkpoint function needs a feature that the crate's rules exclude. The function
that runs a call on the handle's connection drives the write, the reading and both checkpoints, since setting
a busy handler needs the connection mutably; the private function `spare`, which wrapped a write with the
full-log checkpoint, leaves, `run` takes over its truncation and second run, and `acked`, `last` and `read`
pass their bodies in the new form. The entries
`docs/decisions/67-a-write-that-meets-a-full-log-truncates-it-by-a-checkpoint-a.md` and
`docs/decisions/67-the-frame-bound-stands-at-the-engine-s-unix-index-limit.md` name `spare`; `run` is that
function now.

**The handler.** For a FULL or TRUNCATE statement, and for no other, the handle replaces the engine's timeout
handler by a busy handler of its own, whose closure owns an interrupt handle of its connection. At the
threshold it gives up at its first call; at a full log it gives up once the connection's busy timeout has
passed, measured from one start, and sleeps 100 microseconds between two calls. Before it gives up it
interrupts its own connection. Its body holds no call of its own that can panic, since the binding answers a
panic by giving up with no interrupt; the binding's interrupt call unwraps a lock that only a panic inside
the binding poisons. The engine's copy loop tests the interrupt ahead of each frame
(https://www.sqlite.org/releaselog/3_16_0.html, item 7), so a checkpoint that a reader behind the log's end or
a writer holds back copies nothing. After the statement, on every path, the handle sets the busy timeout back
with the binding's call and then reads `PRAGMA busy_timeout`, a statement of the engine that runs behind the
checkpoint statement's reset and clears the interrupt; the binding's call that sets the timeout runs no
statement. So when a call of a handle returns, its connection holds the busy timeout it held when the call
began, the engine's timeout handler, and no pending interrupt, which the close checkpoint would read. The
busy timeout is read from the connection each time a call needs it, while the engine's timeout handler
stands, and is kept in no field of the handle, since existing fixtures shorten it on a live handle's
connection. After a failed sync of the main file the copied count stands, readers take those pages from the
log, and the next complete checkpoint writes the same pages again and syncs them.

**The answers.** A checkpoint is complete where it answers one row whose busy field is 0, held back where it
answers a row whose busy field is not 0 or an error whose primary code is busy or interrupt, and failed on any
other error. A frame reading counts only as one row with busy 0; any other answer skips the checkpoint behind
that commit. At the threshold the call answers what its commit earned, the position or `Ok`, whatever the
reading or the checkpoint answered, and the handle goes on; a failed sync of the main file therefore stays
unseen until the log is full. At a full log: complete, the write runs once more; held back, `LOG_FULL`, and
the handle goes on (a truncating checkpoint that a reader at the log's end holds at its reset has copied and
synced every frame); failed, the step "truncate the log" and the engine's code, and the handle closes, as D17
has it. Another handle's checkpoint holds the engine's checkpointer lock, and a checkpoint that meets it
answers held back at once. So three engine errors keep a handle that the crate's rule for an engine error
would close: an error of the frame reading, an error of the threshold checkpoint, and the interrupt of either
checkpoint. The handle never retries a commit. Where the handler cannot be set, no checkpoint runs; at a full
log the call then answers `LOG_FULL` and keeps the handle. A timeout that cannot be read or set back closes
the handle: ahead of a write the call answers `Unavailable` at "set the busy timeout", and behind a commit it
answers what the commit earned; the engine answers success to both on an open connection, so no case reaches
either.

**A write's own tries.** An `append` and an advancing `ack` read their connection's busy timeout immediately
ahead of `BEGIN IMMEDIATE`, so an acknowledgement that returns ahead of its write transaction reads no
timeout; they set it to 0 and run `BEGIN IMMEDIATE`, and while the answer's primary code is busy and less than
that timeout has passed since the first try, they wait one step of 100 microseconds and try again. A busy
`BEGIN IMMEDIATE` starts no transaction and holds no lock. The value read is set back before the next
statement, on every path, and the second run of a write at a full log has a bound of its own. The tries give
no order among waiting writers; the pull request's figures show that an acknowledging handle beside a
producer's burst gets the lock.

**Two readings.** Issue 53's rule says the spool "installs no engine hook outside its test module"; a busy
handler needs no feature of the binding, and the busy timeout that the spool sets installs one through the
same engine call, so the rule allows it. The engine's page says a busy handler "should not take any actions
which modify the database connection that invoked the busy handler", and that such actions "result in
undefined behavior" (https://www.sqlite.org/c3ref/busy_handler.html). An interrupt stores one flag and takes
no lock, and the engine admits the same store from another thread at that instant; on that ground, which a
measurement bears out and the page does not promise, the handler interrupts its own connection.

**What it rests on.** `synchronous=FULL`; the rule of one client of one version; an engine at 3.51.0 or
later, the first with the NOOP mode, below which the NOOP mode is read as a passive checkpoint, held by one
row of the case on the threshold; and five behaviors of the engine pinned at 3.54.1, as read there, that its
pages do not promise, each with its guard: the copy loop tests the interrupt before its first write (the case
on a checkpoint beside a reader behind the log); in a complete checkpoint the copied count is stored behind
the main file's sync, read from the source (the lost-write case holds the recovery alone); the interrupt
stays set until the next statement (the case on the busy timeout behind each kind of call); a NOOP reading
can answer busy, read from the source (the failed-checkpoint case plants a denied reading); the close
checkpoint leaves the log where it did not pass (no case). A change of the engine's version lands only with
the cases on a checkpoint beside a reader, on a failed checkpoint and on the busy timeout passing. Those cases
hold a checkpoint back by a reader. A checkpoint that a writer holds back calls the handler at the writer lock,
falls back to a passive checkpoint as the engine's page states, and reaches the same copy loop; that course was
read from the source, and no case observes it. The case on the busy timeout shows that a truncation beside a
reader waits out its busy timeout; no case observes that the threshold checkpoint gives up at the handler's
first call, since a check of that would need an upper bound on the call's time, nor a checkpoint that meets
another handle's checkpoint, whose lock the engine answers busy at once without calling the handler.

**Costs.** Where a reader's snapshot ends above the copied count, a held-back attempt builds its page index
over the uncopied log and syncs the log before the interrupt is seen, so beside such a reader each commit past
the threshold pays one; a reader whose mark stands at the copied count, as after a complete checkpoint, holds
an attempt back at its slot with neither step, and in both cases the attempt copies no frame. One
writeback error of the main file fails one checkpoint of every open handle, and its dropped answer at the
threshold is the only report of it before the log is full. On the pinned engine the commit behind a complete
checkpoint starts the log again where no other connection holds a snapshot in the log. The reading behind a
commit reports the log as it stands when the reading runs, which another handle's commit, checkpoint or
truncation in between can change, and the write and the reading form no one snapshot. A FULL checkpoint runs
only where that reading answers one row with busy 0, the threshold's frames or more and more frames than the
copied count. For the small appends of the case on the threshold, with no other writer, the reading shows the
commit's own frames, all uncopied and fewer than the threshold, and no checkpoint runs behind it, while a large
commit on a file of small pages, or other handles' commits ahead of the reading, can reach the threshold
again. While a reader that began before the
complete checkpoint stays in its snapshot, the commit appends behind the copied frames, and its reading starts
a checkpoint that the reader holds back. With four producers on one spool the 99th percentile of `append` rises
from about 2 ms to about 200 ms in the pull request's figures, while the largest falls from about 5 s to under
1 s (638 to 907 ms over the runs that the description states, with the revision they were taken at) and no append answers a busy lock. Read from the code, a
write that has just committed makes its first try at once while a waiting handle tries on the 100-microsecond
step; the figures do not isolate that cause.

This replaces the sentences of `docs/decisions/67-the-spool-takes-six-file-rules.md` on the automatic
checkpoint, from "The spool sets no `auto_vacuum`" to "before a checkpoint policy is set", and the entry
`docs/decisions/67-a-checkpoint-s-lost-write-can-lose-accepted-deliveries.md`, whose checked policy this is.
It adds the handler and its interrupt to the truncating checkpoint of
`docs/decisions/67-a-write-that-meets-a-full-log-truncates-it-by-a-checkpoint-a.md`, whose answers stand.
