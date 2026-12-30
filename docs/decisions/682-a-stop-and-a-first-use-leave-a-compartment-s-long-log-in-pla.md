# A stop and a first use leave a compartment's long log in place
Area: Local blob store

A clean stop of the service closed each compartment's file, and the last close copied the whole log into the main file
and synced it. The log's pages lie scattered over the main file, so that sync takes as long as the main file is large. A
start behind a kill waited for the same sync at its first use. This entry ends both waits. A close and a first use leave a
long log where it stands, and the copy runs in slices behind later puts. Issue 682 holds the rule under package 1,
"Records and store" (#19).

*A long log* holds 4,096 frames or more that the index does not count as copied. The *mark*, *the word*, *the copy* and *a
slice* are those of `677-a-long-pass-of-a-compartment-s-log-is-synced-in-slices-behin.md`, a *due pass* and the *note*
those of `600-a-blob-compartment-puts-off-the-copy-of-its-log-while-arriva.md`. *The write-again* is the part of a first
use that compares the log with the engine's index, refuses a log that does not stand as it was written, writes the
admitted bytes again and syncs them (entries 294, 348, 588 and 598). *The read back* is that of
`608-a-start-reads-back-the-main-file-s-blocks-that-its-log-names.md`.

## The figures

Read outside the repository on 29 December 2026 at `3bc34ded7718`, on one host, one run each, with no session at work.
The time runs from the signal to the end of the process.

| The compartment's main file | The log at the stop | The stop |
|---|---|---|
| 1.33 GB | 105 MiB | 18.4 s |
| 1.33 GB | 250 MiB | 24.0 and 24.1 s |
| 173 MB | 105 MiB | 2.0 s |
| 173 MB | 250 MiB | 2.1 s |

A start on the large root behind a kill at 250 MiB took 50.9 s to its start line. A trace of the same start at
`b5929201c023` gives 10.0 s to the read back, about 3.5 s to the reads and the second write of the log with its sync, and
23.3 s to the one sync of the main file at the first use. The record store's own read takes most of the rest.

The rows of the build of this entry are owed in the description of the pull request, beside a preview by its author. In that
preview, on a main file of 1.97 GB, the last close took 21.5 and 26.8 s at logs of 110 and 133 MB on the build before, and
under 3 ms on this one.

## The rule

1. **The close.** On a store of `Durability::Full` each close of a handle's connection asks whether the main file still
   lacks a sync that the log makes up for. It does in three cases:
   - the handle's own copy stands unsynced, and the close then reads nothing;
   - the word is above 0, set by another handle;
   - the log is long, by the engine's reading that copies nothing, `PRAGMA main.wal_checkpoint(NOOP)`.

   The close then runs no pass and no sync of the main file. The engine's checkpoint on close is held off, as behind a
   failed pass, so the log, the index and the word stay as they are. In every other case, a failed reading among them, the
   landed close stands: one pass with its sync, and the log leaves. A store of `Durability::NoSync` closes as landed, since
   its commits sync no log.
2. **The first use.** Behind the write-again the handle leaves a long log in place, and the first use is done. The counts
   are those of the index header that the write-again compared under the write lock. A first put then appends to the log,
   and the copy is due by the rules of entries 600 and 677. A shorter log is emptied by the truncating pass, as landed.
   - A reader from outside holds up no first use of a long log, since no pass asks for its lock.
   - A first use that finds the word answers `Unavailable`, by rule 6 of entry 677.
   - A failed read, write or sync of the write-again quarantines the handle as landed, and its close leaves the log.
3. **The read back.** `stores::read_named_blocks` counts the frames of its walk. Where a compartment's log holds 4,096 or
   more, it reads none of the named blocks and answers their runs, parted at each multiple of 256 KiB, the length of a
   slice's range. Behind the open the start hands these pieces to the store by `FsBlobStore::read_behind_puts`. The store
   takes them when it opens that compartment, so the call stands ahead of the first put or `get` there.
   - While pieces are left, each put or batch that commits into the compartment reads pieces behind its commit, through
     the handle's own descriptor of the main file, until 10 ms have passed. It starts no pass. The put that reads the last
     piece goes on to the due reading, so the copy can begin in that same put.
   - A put that finds the log at the bound of 256 MiB drops the pieces and runs the landed truncating pass.
   - A piece that does not read ends the reading and nothing else, as rule 5 of entry 608 has it.
   - Where fewer frames stand in the log, or the store is no compartment, the start reads back as landed.
   - The words `status` and `replace-spool` on a served root take the road of a start, so their handle takes the pieces too. A
     `status` can put one text, that of a stale source's alert. That put reads pieces for 10 ms and begins no copy while some
     are left. With nothing handed on, it would begin the copy of the whole log over blocks that stand in no cache.
4. **What an operator finds.** A stopped root holds the log and the index of each compartment that had a long log. The
   judging steps of a start, and each word on that root, read such a log as they do behind a kill. No line and no status
   changes its words. Two landed refusals now come behind a stop, where each needed a kill before. A start beside a
   process that has the compartment's file open is refused at its lease. Over the word, its first use answers
   `Unavailable`.

No record's shape, no layout, no stored number and no file's name changes. No port changes.

## Why the log may stay

**Every admitted frame that a stop leaves is on the volume.** A commit under `Full` syncs the log before its put answers.
The write-again synced the older frames ahead of the handle's first commit. So a stop leaves what a kill leaves, less the
kill's doubt on the last commit. A commit whose own sync failed has frames in the log's file too, outside the index. Its put
answered `OutcomeUnknown`, and the row on entry 292 below says what becomes of them.

**The truncation is not owed at a first use.** `263-a-handle-s-first-use-empties-a-log-that-holds-bytes.md` asked for it
because a log that no sync covers can come back shorter behind a power loss and then stand in front of newer pages of the
main file. The write-again came later, with entry 294. Behind its sync the whole log stands on the volume, and no copy has
run by then. A power loss ahead of that sync finds the main file as it stood.

**The word counts at a close too.** A handle that ends with slices left leaves the word at 1. A second handle on the same
file can then be the last to close it. Its own reading shows every frame as copied, and the engine would remove the log
with no sync of the main file. Before this entry the first handle synced the main file at its own close.

## The forms not taken

Each was weighed by reading. None was built.

| Form | What ruled it out |
|---|---|
| A stop that syncs the main file in slices ahead of its close | It moves the wait and does not shorten it: the sync's time follows the main file |
| A sync on a thread that outlives the loop | The process cannot end ahead of it |
| A first use that copies a long log at once with no sync and writes the word | The copy still waits for each named block that stands in no cache, ahead of the first healthy line |
| The read back left ahead of the open | Its one use is the copy that follows, and that copy now stands behind the start |
| The named blocks read by the kernel's read ahead, with no wait | Entry 608 weighed that advice. It answers no count of bytes, so the copy could begin ahead of the reads |

## The sentences that read anew

The landed entries keep their bytes. Each sentence is quoted whole. *Stands* says that it holds below the length of a long
log, on a store of `Durability::NoSync`, or both.

| Landed sentence | What holds now |
|---|---|
| `263-a-handle-s-first-use-empties-a-log-that-holds-bytes.md`, its rule: "Where the log holds bytes, the handle runs one truncating checkpoint on the compartment's connection, the statement `PRAGMA main.wal_checkpoint(TRUNCATE)`, steps the statement to its end, and goes on only where that ends with no error and the answer's one row reads 0, 0 and 0: no busy lock, and a log of no frames." | It stands below the length. At a long log no checkpoint runs behind the write-again, and the first use goes on. |
| The same entry, its reason: "With the step, every row visible at a first use stands in the file behind a sync, with no older log in front of it, within the limits below; a row committed later stands in the log behind its commit's sync." | At a long log each such row stands in the main file behind a sync, or in the log behind the sync of the write-again. The log is the whole one, so no older prefix can stand in front of newer pages: no page of the main file is newer than its last frame. |
| The same entry: "So the gate is whether the log holds a byte at its start, and a live peer's log that holds bytes is emptied too." | A live peer's long log is written again and left. |
| The same entry: "A handle's first put into a compartment under `Full`, beside a log that holds bytes, takes the engine's checkpoint lock and write lock once and waits for readers, whether the put is a repeat or a new payload." | Beside a long log it takes the write lock alone and waits for no reader. |
| `292-a-handle-runs-every-checkpoint-itself-and-each-copies-every.md`, limit 3: "The close checkpoint is the engine's, but for the connection of a failed pass, which runs none. At a connection's last close the engine copies the log under the file's exclusive lock, removes it and reports no result; a handle that only reads runs no pass, and its last close is such a checkpoint. That the log stays where that checkpoint fails is read from the source and held by no case." | The connection of a `Full` store beside a long log or an unsynced copy runs none either. The rest stands. |
| The same entry: "The handle's other compartments, and a handle quarantined by another fault, close as before: a build that held the close checkpoint on every connection of a quarantined handle changed six lines more and turned no case red, and behind those closes no sync of the file failed, though one of the log can have, whose commit is not in the index." | They close by rule 1 above. The frames of a commit whose own sync of the log failed then stay in a long log's file, outside the index. The next recovery can admit them, and the write-again syncs them. That put answered `OutcomeUnknown`. |
| The same entry, limit 4: "With limit 3 this makes a loss that no call reports: a last-close checkpoint whose sync of the file fails reports nothing and keeps the log, and on that mount a later handle's whole step can then truncate the only durable copy of a payload whose put answered `Ok`." | It stands below the length. No close copies a long log and no first use truncates it. |
| `600-a-blob-compartment-puts-off-the-copy-of-its-log-while-arriva.md`, rule 5: "The last close, which copies the log and removes it." | It stands below the length and under `NoSync`. |
| The same entry, the limits: "A clean stop of the service that meets an uncopied log copies it in its last close." | It does below the length. A long log stays, and the copy runs behind later puts. |
| The same entry: "A kill inside a burst leaves the whole log to the next first use: 0.5 to 2.5 s at 150 to 250 MB, against 20 to 30 ms at 1 MB." | A stop inside a burst leaves it too. The next first use checks and syncs it, and later puts copy it. |
| The same entry, the limits: "A compartment that gets no write behind the window keeps its log uncopied until its next write outside a window, the bound, the last close or a first use." | A long log stays uncopied past the last close and a first use as well. |
| The same entry, the limits: "The log's file keeps its greatest length until the pass at the bound, a first use or the last close." | It keeps it past a first use and a close that leave the log. |
| The same entry, the limits: "A first `tod status` on a root that a kill left with a long log runs the first use, as it does without this change. It took 3.8 to 4.0 s at 150 MB and 6.3 to 6.8 s at 250 MB on the reader's volume, ended at status 0, and a second call changed no file." | Each call runs the write-again and leaves the log. The log's bytes stay equal and its time of change moves. |
| The same entry, the limits: "So the first use behind a kill copies into a cold file, where a write of one 512-byte page first reads its block of 4,096 bytes." | At a long log the copy behind the read pieces does. |
| `564-a-start-keeps-a-whole-store-and-tells-a-lost-pass.md`, its limit "The switch": "The step keeps a main file's cached pages where the store's log holds no byte, and drops them where the log holds one and the first read gives no word." | It stands. Behind a stop that left a long log the start now drops the compartment's cached pages, where it kept them before. |
| `608-a-start-reads-back-the-main-file-s-blocks-that-its-log-names.md`: "Behind a kill, the step asks the kernel to drop the cached pages of each store whose log holds bytes, and the reads judge the pair from the volume, but for a page that the advice left in the cache (entry 564, "The advice")." | So it does behind a stop that left a long log. |
| The same entry: "A compartment's first use copies its log's frames of 512 bytes into blocks of 4,096 bytes, and the kernel reads each such block ahead of the first write into it: a single read of 0.38 to 0.57 ms, for about 112 blocks in each 1,000 events of 512 bytes." | At a long log the copy behind later puts does. |
| The same entry, item 1: "`judge_with` of `crates/tod/src/serve/setup.rs` runs it behind a `HostFns::read_pairs` that answers nothing and ahead of the stores' open." | The walk of the log stands there. The reads of a long log's blocks stand behind the open, behind later puts. |
| The same entry, item 1: "The read back's descriptors would close while the engine holds the record store and the spool, and a close of any descriptor of a file drops the process's record locks on that file." | The walk's descriptors close ahead of the open. The pieces go through the handle's own descriptor of the main file, which closes behind the file's last connection of the crate (entry 677, rule 10). |
| The same entry, item 4: "The member gets each run of each advised store by rising offset, and both descriptors close ahead of the open." | It stands for each other store and for a shorter log. Of a long log the member gets the pieces, by rising offset too. |
| The same entry: "The words `status` and `replace-spool` on a served root pass `judge_with` through `wire::judged` and read back as a start does, under the data directory's lock." | They do below the length. Their handle takes a long log's pieces too, and reads some of them only where a `status` puts the text of an alert, by rule 3 above. |
| The same entry, on entry 564: "A page of a compartment's runs that stands in no cache now comes from the volume ahead of the open, inside that span." | It does below the length. |
| The same entry, the limits: "Its log keeps its bytes, so each start reads its named blocks back again, and no copy of that start uses them." | Each start walks a long log and reads none of its blocks. |
| `294-the-first-use-writes-the-log-again-before-it-copies-a-frame.md`: "The next handle's first use writes that log again and empties it where the log still holds bytes; where a busy or failed first use came behind a truncating pass that answered 0, 0 and 0, the log is empty while no peer has filled it again, and the next first use syncs it alone." | It writes a long log again and leaves it. |
| The same entry: "In every other case it runs the engine's checkpoint, which copies the log into the file, syncs it and, where that checkpoint passes and the connection keeps no persistent log (`SQLITE_FCNTL_PERSIST_WAL`, which an adopted connection's caller can set), removes the log and the index: a handle whose first use is done, and a handle admitted beside no log or an empty one that only read, or whose first use, beside a log that a peer had filled meanwhile, answered busy or quarantined ahead of the second write, at the root's sync, at the log's open or at the read of its first byte." | Rule 1 above takes the close beside a long log or an unsynced copy out of these cases. |
| The same entry: "Each frame that this close copies was written behind this handle's step or by a commit whose own sync of the log passed: a commit whose sync failed is in no live index, and the step has emptied what stood before." | The step can have left what stood before, written again and synced. |
| The same entry: "In the other order the waiting handle takes the lock between the first one's `ROLLBACK` and its pass, writes the log back while that pass waits, and the pass then truncates it; both orders end with the log emptied." | At a long log both orders leave it, written again and synced by each. |
| `347-the-first-use-step-compares-the-log-with-what-the-engine-adm.md`: "Where every comparison held, the step runs the pass and the sync of the emptied log, as `291-a-handle-runs-every-checkpoint-itself-and-each-copies-every.md`, `277-open-and-from-connection-empty-a-log-that-holds-bytes-before.md` and the `293` entry have them." | It is a sentence of the record store's step. It stands whole. |
| `348-a-handle-s-first-use-compares-the-log-with-the-engine-s-inde.md`: "Where every comparison held, the block runs the pass and the sync of the log, as on the base." | At a long log it runs that sync and no pass. |
| The same entry, limit 12: "A first use whose comparison and sync pass and whose truncating pass an older reader holds back answers busy with the block still owed, so each retried `get` or put that takes the write lock reads, writes back and syncs the admitted log again and waits for its connection's busy timeout again, as the second write's limit 3 states for a retried first put." | At a long log no reader holds the block back. |
| The same entry, limit 12: "A first `get` beside N admitted frames reads and writes back 32 + N x (page size + 24) bytes under the write lock, syncs the log, runs the truncating pass and syncs it again; the service's start pays it at its first read of a compartment." | At a long log it runs no pass. The second sync then finds no byte to write. |
| The same entry, on entry 294: "This entry takes the step at a first `get`, and that limit leaves under `Full`: the reader's first `get` empties the log." | It leaves a long one. |
| `588-a-compartment-s-first-use-refuses-a-log-with-a-later-put-beh.md`: "The service opens each compartment once and empties the log at its first use." | It leaves a long one. The state that this sentence set aside can then arise in the service; see "The limits". |
| `677-a-long-pass-of-a-compartment-s-log-is-synced-in-slices-behin.md`, rule 5: "The truncating pass at the bound and each close of the handle's connection first sync the main file, clear the word and end the read." | The pass at the bound does. A close syncs nothing and leaves the word, by rule 1 above. |
| The same entry, rule 5: "Every close runs that step, since a handle cannot tell that its connection is the file's last." | Every close runs the test of rule 1 above, for the same reason. |
| The same entry, rule 6: "Once the other process has ended with the log in place, the next first open makes the index anew and the first use copies every frame again." | The first use leaves them to the copy behind later puts. |
| The same entry, rule 7: "The handle's other compartments close as entry 292 has it, each by its own descriptor." | They close by rule 1 above. |
| The same entry, on entry 600: "It does. Where a round is unfinished the close first syncs the main file, clears the word and ends the read." | A close beside an unfinished round leaves the log and the word. |
| The same entry, the limits: "Below 128 MiB under arrivals a stop runs one whole pass with its sync, about 11 s on the deep root by the earlier build's figure at 105 MB. A stop inside the first slices syncs what is left at once, at most that build's sync." | A stop runs that pass below 4,096 uncopied frames alone, about 2 MB of log. A stop inside slices syncs nothing. |
| The same entry, the limits: "No put comes to an idle compartment, so its copy stays unsynced until the next put or the close." | It stays unsynced past the close. |
| The same entry, the limits: "Where it commits behind a kill in a slice, or is the last to close the file, it starts the log anew or removes it with no sync of the main file." | It does so behind a stop in a slice too. A handle of this crate that closes last leaves the log, by rule 1 above. Its commit still starts the log anew. |

## The cases

The adapter's cases stand in `crates/tod-blob-fs/src/tests/slices.rs`, over the range function, the sync, the clock and
the trace of the engine's passes of entry 677. The reading of a piece and each sync of a log that holds bytes are recorded
too.

- `a_close_leaves_a_long_log_and_an_unsynced_copy_...`: at 4,096 uncopied frames and with slices left, a close syncs
  nothing and keeps every byte of the main file, the log and the index. At 4,095 frames, and on a `NoSync` store at both
  lengths, no log stays. A first use over the same files empties the log at 4,095 and leaves it at 4,096. The
  close beside the handle's own copy asks the engine for no count.
- `a_close_whose_reading_fails_...`: a denied reading runs the landed pass, and the log leaves.
- `a_handle_that_closes_last_behind_the_unsynced_copy_of_another_...`: the second of two handles leaves the log and the word.
- `a_first_use_of_a_long_log_syncs_it_again_and_leaves_it_...`: behind a close and behind the files of a kill in a slice, by
  a put and by a `get`. The log is synced, no pass runs, the main file keeps its bytes and a put appends. Behind the window
  the copy runs in slices, and the log then starts anew.
- `a_first_use_of_a_long_log_beside_a_read_...`: a second connection's read holds nothing back. A close with no put ahead of
  it keeps every byte. The main file beside a log cut behind its last synced commit reads every answered payload. A failed
  sync of the log quarantines and leaves both files.
- `a_first_use_of_a_log_that_a_live_index_counts_as_copied_...`: a log of over 4,096 frames whose index a live peer keeps, with
  every frame counted as copied, is emptied as landed.
- `a_long_log_that_does_not_stand_as_it_was_written_...`: a log unlike the index of a live peer, a first block of zeros, and
  a failing frame with later commits behind it are each refused with their bytes kept.
- `the_named_pieces_are_read_behind_the_puts_...`: two pieces a put at 5 ms a piece, none at a `get` or a repeat, and the
  copy in the put that reads the last. A failed piece gives way to the copy in the same put. The pass at the bound drops
  what is left.

`the_read_back_hands_on_the_pieces_...` of `crates/tod/src/stores.rs` holds the count of 4,096 frames, the name of a
compartment and the cut at 256 KiB. `a_start_over_a_long_log_leaves_its_blocks_to_the_puts_...` of
`crates/tod/tests/serve_parts.rs` brings the stores up again behind a stop, once by the road of a start and once by that of a
word. Neither reads a named block. Later puts read each one once with the word at 0, and the copy begins behind the last.

Three landed cases change. `with_no_drop_the_long_log_answers_ok` reads the log's bytes kept, where it read an empty log.
Two cases of entry 677 change at the close: the one of the pass at the bound no longer reads a sync there, and the one of a
first use over the word reads the word at 1 behind the close.

## The limits

- **A start behind such a stop** reads the log five times ahead of the open: the digest, three reads of the pair and the walk
  of the read back. The engine then recovers its index from the log, and the write-again reads it, writes it and syncs it. A
  start behind a clean stop found no log before. Each word on the stopped root walks the log too, and one that reads a
  payload runs the write-again: two calls of `tod status` took 2.1 s each at a log of 134 MB in the preview.
- **A compartment that takes no put** keeps its long log. Each start pays its steps and the write-again again.
- **The pieces first.** Until they are read no copy begins, and the log grows by what is posted. On the large root above
  they are about 10 s of the volume's time, spread over the puts.
- **The walk counts more than a recovery admits** where a kill left a commit half written. The first use can then empty a
  log whose pieces stand handed on. Later puts still read them, for no gain. Read from the code, not laid.
- **The record store.** A start behind a kill still reads that store's main file page by page where its log holds bytes,
  13.5 s on that root. It takes a ticket of its own.
- **Room.** The root holds up to 256 MiB more for each compartment until its copy ends.
- **A start right behind a stop in a slice.** The unsynced copy leaves its pages of the main file dirty in the cache. The
  start's step asks the kernel to drop that file's cached pages, and the kernel first begins to write each dirty one. In the
  preview that call took 14.7 s on a main file of 2.17 GB with 215 MB of dirty pages, and 1.7 ms behind a `sync`. Behind a
  kill in a slice it does so on the build before too: 17.7 s with 1.3 GB of dirty pages.
- **A log near the bound.** The pieces and then the slices take longer than a round alone, and the log grows meanwhile. In the
  preview a feed of 64 puts a second behind a stop at 262 MB carried the log to 256 MiB twice: once inside the slices, where
  that put took 15.9 s, and once with pieces left, where it took 72.8 s. The landed pass there copies and syncs at once
  what is left.
- **The put that begins the copy** copies the whole log: 379 ms at 200 MB and 535 ms at 262 MB in the preview.
- **A log at the bound.** A first put that finds 256 MiB runs the landed truncating pass whole. A stop leaves such a log only
  where one transaction carried it past the bound.
- **A process from outside** that has the file open and commits or closes last behind a stop in a slice starts the log anew
  or removes it with no sync of the main file, as entry 677 says behind a kill in a slice. So does the commit of a second
  handle of this crate that is past its first use.
- **Two handles of this crate on one file** meet two states more, read from the code. A handle whose first use found the word
  keeps the index alive by its own connection, so behind the other handle's close it answers `Unavailable` until it ends
  itself. And a close tests first and closes later: where another handle makes a whole copy and closes between the two, the
  engine can still remove the log with no sync of the main file. The service holds one handle.
- **ext4.** On its default mount a sync behind a failed one can pass and leave the pages off the disk (entries 292 and 294). The
  write-again's sync then proves nothing about the frames of a failed commit, and puts behind them can be lost at a power
  cut, where the truncating pass had copied those frames. A start of the service refuses every file system but XFS.
- **A volume that reports a lost write of the log as done** loses with it what the main file held behind a stop before.
- **An earlier build** that opens such a root empties the log at its first use, as behind a kill.
- **Two power cuts.** The first leaves a torn commit behind the last admitted one, and the first use leaves both in the long
  log. A shorter put then writes over the torn commit's first frames, and a second power cut tears that put's last frame
  inside its header. Entry 588 names this state beside a second handle: the next first use refuses the log. No answered put
  is lost. Read from the code, not laid.
- **Another page size.** The length counts frames of the file's own page. A log of another page than 512 bytes has no
  pieces, as entry 608 has it.
- No power was cut. The state of a cut is laid from files.
