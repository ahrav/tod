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

The rows of the build of this entry are owed in the description of the pull request, beside a preview by its author. The
preview times the drop of the opened stores in a program of its own, one run a cell. It is no reading of the service's stop,
which the table above gives. On a main file of 1.97 GB that drop took 21.5 and 26.8 s at logs of 110 and 133 MB on the build
before, and under 3 ms on this one. What a stop inside a slice moves to the next start stands under "The limits".

## The rule

1. **The close.** On a store of `Durability::Full` a handle that closes with its own copy unsynced first looks whether
   another handle of the process has the file open. Where one has, the close syncs the main file, clears the word and then
   ends its read, by the step of rule 5 of entry 677. A handle that is alone runs no such sync.

   Each close of a handle's connection then asks whether the main file still lacks a sync that the log makes up for. It does
   in three cases:
   - the handle's own copy stands unsynced, and the close then reads nothing;
   - the word is above 0, set by another handle, or it does not read;
   - the log is long, by the engine's reading that copies nothing, `PRAGMA main.wal_checkpoint(NOOP)`.

   The close then runs no pass and no sync of the main file. The engine's checkpoint on close is held off, as behind a
   failed pass, so the log, the index and the word stay as they are. In every other case, a failed reading of the counts
   among them, the landed close stands: one pass with its sync, and the log leaves. A store of `Durability::NoSync` closes
   as landed, since its commits sync no log.
2. **The first use.** Behind the write-again the handle leaves a long log in place, and the first use is done. The counts
   are those of the index header that the write-again compared under the write lock. A first put then appends to the log,
   and the copy is due by the rules of entries 600 and 677. A shorter log is emptied by the truncating pass, as landed.
   - A reader from outside holds up no first use of a long log, since no pass asks for its lock.
   - A first use that finds the word answers `Unavailable`, by rule 6 of entry 677. A word that does not read, beside a log
     that holds bytes, ends the first use with the refusal of the step `compare the log with the engine's index`, by the same
     rule.
   - The word is read again behind the `ROLLBACK` of the write-again and right ahead of the pass. Where it is set or does not
     read by then, another handle has made a copy meanwhile. The first use then answers `Unavailable` too, cuts nothing and
     stays owed. This reading stands in the place of the second one of entry 677, behind the step's `BEGIN IMMEDIATE`. It sees
     all that the other sees, and the gap up to the `ROLLBACK`. The write-again has then written the log's own bytes again.
   - A failed read, write or sync of the write-again quarantines the handle as landed, and its close leaves the log.
3. **The read back.** `stores::read_named_blocks` counts the frames of its walk. Where a compartment's log holds 4,096 or
   more, it reads none of the named blocks and answers their runs, parted at each multiple of 256 KiB. That is the length
   of a slice's range, and the store names it `LONGEST_PIECE`. Behind the open the start hands these pieces to the store by
   `FsBlobStore::read_behind_puts`. The store takes them when it opens that compartment, so the call stands ahead of the
   first put or `get` there. Pieces handed on for a compartment that is open stay unread.
   - While pieces are left, each put or batch that commits into the compartment reads pieces behind its commit, through
     the handle's own descriptor of the main file, until 10 ms have passed. It starts no pass. The put that reads the last
     piece goes on to the due reading, so the copy can begin in that same put.
   - A put that finds the log at the cut of rule 5 drops the pieces and runs the landed truncating pass.
   - A piece that does not read ends the reading and nothing else, as rule 5 of entry 608 has it.
   - Where fewer frames stand in the log, or the store is no compartment, the start reads back as landed.
   - The words `status` and `replace-spool` on a served root take the road of a start, so their handle takes the pieces too. A
     `status` can put one text, that of a stale source's alert. That put reads pieces for 10 ms and begins no copy while some
     are left. With nothing handed on, it would begin the copy of the whole log over blocks that stand in no cache.
     Issue 682 says in its item 3: "A word on a stopped root hands nothing on, and so reads none of a long log's blocks." The
     campaign's lead put this form in that sentence's place on 30 December 2026. A word still reads no named block ahead of
     the open.
4. **What an operator finds.** A stopped root holds the log and the index of each compartment that had a long log. The
   judging steps of a start, and each word on that root, read such a log as they do behind a kill. No line and no status
   changes its words. Two landed refusals now come behind a stop, where each needed a kill before. A start beside a
   process that has the compartment's file open is refused at its lease. Over the word, its first use answers
   `Unavailable`.
5. **The cut** is the length of the log's file from which a put runs the truncating pass ahead of its write. It is the
   bound of 256 MiB. A first use that leaves a long log raises it to 448 MiB for that compartment, until the rounds behind
   that first use have caught up. A *round* is one copy with its slices, and its *settle* is the sync of the main file, the
   clearing of the word and the end of the read (entry 677, rule 3).
   - The longer cut stands while pieces or slices are left. It stands over a held copy, which has copied nothing, and over a
     held pass in the place of a copy.
   - It ends at the settle of the first round whose copy held under 4,096 frames.
   - It also ends behind each landed pass that leaves every frame copied and synced with no slices standing: the pass at the
     cut, the pass in the place of a copy that could not be prepared, and the pass behind the last slice of a round.
   - A failed copy, range or sync leaves the cut where it stands, and the quarantine is that of entry 677.
   - Half stays 128 MiB under both cuts. From there on the note puts nothing off and a pass behind a commit truncates.

   Where the log then stands above 256 MiB, the next put meets the pass there. All but the newest frames are copied and
   synced by then.
6. **The start's step over an unsynced copy.** The words here are those of entry 564: *the step* is `stores::drop_logs`, and a
   *held store* one whose main file and log it has leased. A *block* is 4,096 bytes of a main file at a multiple of 4,096. The
   step spares the advice on a held store's main file where a read past the cache needs no drop.
   - *Whom it takes.* The main file has a compartment's name, and the file system of its directory is XFS. The step's first
     read judged the pair silent and found the word above 0. The pages of the main file that this read compares lie in at most
     4,096 blocks.
   - *What the step does.* Behind the read back of the store's two leases it gives the advice on the log alone and takes the
     log's digest again. Where that equals the first digest, it makes the read again. Each byte of the main file that this read
     takes comes past the cache: the block of the header, and each block that a compared page stands in, once.
   - *What it spares.* Where that read ends silent, the store's turn ends with no advice on the main file.
   - *Else the landed road.* At any word of that read, at a direct read that fails or gives too few bytes, at a refused flag and
     at another digest, the step goes on with the turn of entry 564 from its first advice on: the main file, the log, and the
     read through the cache. At more than 4,096 blocks, on another file system, at a word at 0 and at one that does not read, for
     the record store and for the spool that turn runs with no direct read ahead of it. So does the turn beside an index whose
     header names other salts than the log.
   - *The direct read* goes through the leased descriptor, since a second open of the file would break the lease. `F_SETFL` sets
     `O_DIRECT` for one read of one block into an aligned buffer and takes it away behind it, a failed read among them. The
     descriptors that share the flag are the lease's own and its clones, and no other read runs between the two calls. The
     kernel writes that block's dirty bytes and waits for them ahead of the read, and for no other's. The block of the header
     stands outside the bound, so one read takes at most 4,097 blocks.
   - *The names.* `HeldRead::Unsynced` is the first read's answer over a pair that the word and the bound admit.
     `tod_store_sqlite::read_direct` is the read past the cache. A `ReadBlock` is the host's function that gives it one block, by
     the block's offset, up to the file's end. The host's own is `tod_host_os::cache::read_direct`, a member of `HostFns`. Off
     Linux it answers `Unsupported`, which leads to the landed road.
   - *The file system.* A start asks for it by `on_xfs` in `judge_with`, ahead of the step. The words that `leased` of
     `crates/tod/src/main.rs` runs the step for asked nothing. So `HostFns::drop_logs_advised` asks for the directory of the
     store's main file. It asks for a store that the other conditions take and for no other, so a start with no such store asks
     as often as before.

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

**The word counts at a close too.** A handle that ends alone with slices left leaves the word at 1, and so does one whose
sync failed. A second handle on the same file can have opened it by then and be the last to close it. Its own reading shows
every frame as copied, and the engine would remove the log with no sync of the main file.

**Beside another handle of the process a close keeps its sync.** A handle past its first use reads no word at a commit, so
its next commit could start the log anew once the closing handle's read has ended. A look at the open handles is enough. A
handle stands in the crate's list of a file from ahead of its connection's open to behind its connection's close. One that
can commit is past its first use, so the look sees it. One that opens the file behind the look finds the word at its first use
and answers `Unavailable`.

The same sync closes a gap of entry 677 for handles of one process. A handle in its first use has the file open while it waits
for the locks of its pass. Another handle can copy the log and end in that gap. Its close sees the waiting handle, syncs the
main file and clears the word ahead of the end of its read, so the pass that follows gives up no frame that lacks a sync.

**The question for a failed write stands on every road here.** By rule 3 of entry 677 a handle asks its own descriptor of the
main file while its copy stands unsynced, ahead of each commit and behind each read. It does so past 256 MiB under the longer
cut too. The pass at either cut and a close beside another handle ask by their sync of the main file. A close that is alone
asks nothing and gives nothing up. A handle that was told of a failed write keeps the word and the log at each of its closes,
and each later `get` of that compartment stays refused.

**A longer cut behind a first use.** The pieces and the slices come ahead of the end of the first round, and the log grows
meanwhile. With the cut at 256 MiB, 64 puts a second behind a stop at 262 MB met the pass there first, and it copied and
synced at once what was left. That one put took 15.9 s with slices left and 72.8 s with pieces left. The landed cut kept a
stop short, and a stop no longer follows the log's length. 448 MiB leave 192 MiB of room. They hold about 876,400 frames of
512-byte pages, and about 938,400 with the largest chunk behind them. Both counts stand under the 2^20 frames of
`PAIR_FRAMES`, past which the reads of entry 482 judge nothing.

**The longer cut outlasts the first settle.** The put that ends the first round begins a second copy over the frames that
came meanwhile. In a preview of a build whose longer cut ended there, the next put met 256 MiB, synced that whole copy of
11,495 frames at once and took 1.5 s. In the preview of this build that put took 28.3 ms.

**The start's step spares the drop of the main file's cached pages where no read needs it.** With the word set the copied
count reads as 0, so the read `index` names no frame of the copy. The read `tail` still judges pages of the main file, those
that left-over frames of the generation before name. It tells a pass that the volume lost only from the volume's own bytes,
since a cached page still shows that pass. Entry 564 measured it on a device that loses writes, with a commit behind the lost
pass. A step that dropped both files' pages refused by `tail` in 10 of 10. The step that dropped the log's pages alone came
up healthy in 10 of 10, and behind a new mount 339 of 6,377 earlier events were damaged with no line.

The drop asks for far more than that read takes. The copy of 250,000 frames of 512 bytes leaves about 1 GB dirty, since the
kernel's page is 4,096 bytes, and the advice on the main file first writes all of it. A round from 128 MiB on stands over a
log that the pass before it truncated, by rule 4 of entry 677, so few left-over frames are there or none. The direct read gives
`tail` the volume's bytes of the blocks that it compares, and leaves the rest of the copy to the kernel's own time.

**The log has to hold.** Where the volume lost every write from a moment on and a copy ran inside the loss, the volume's log is
the shorter or the older one. The cached main file then holds pages from frames that this log lacks. No read compares them and
no first use writes them again. The landed advice gives the engine the volume's own bytes there, so the step takes it.

**No read behind the step needs the drop** where that read ended silent and the log held. This was read ahead of the code:

- `read_pairs` reads the same log and the same pages again, from the cache.
- `read_named_blocks` walks the log. It reads no block of a compartment's long log, and for a shorter one it brings blocks
  into the cache and judges none.
- The engine's first open cuts the index and makes it anew from the log, so no frame counts as copied. A later copy, or the
  truncating pass over a shorter log, writes the page of each frame again and syncs it.

## The forms not taken

Each was weighed by reading, but for the advice by range, which was measured. None was built.

| Form | What ruled it out |
|---|---|
| A stop that syncs the main file in slices ahead of its close | It moves the wait and does not shorten it: the sync's time follows the main file |
| A sync on a thread that outlives the loop | The process cannot end ahead of it |
| A first use that copies a long log at once with no sync and writes the word | The copy still waits for each named block that stands in no cache, ahead of the first healthy line |
| The read back left ahead of the open | Its one use is the copy that follows, and that copy now stands behind the start |
| The named blocks read by the kernel's read ahead, with no wait | Entry 608 weighed that advice. It answers no count of bytes, so the copy could begin ahead of the reads |
| An advice by range on the compared blocks, in the place of the direct read | The kernel leaves a large folio that the range covers in part. In a measure on XFS 94 to 97 of 100 such blocks stayed in the cache |
| The blocks of the direct read compared with the bytes that the first read saw | Those are the cache's copy, so it is another rule than a read of the pair on the volume's bytes |

## The sentences that read anew

The landed entries keep their bytes. Each sentence is quoted whole. *Stands* says that it holds below the length of a long
log, on a store of `Durability::NoSync`, or both. *The cut that stands* is that of rule 5: 448 MiB behind a first use of a
long log until its rounds have caught up, and else 256 MiB.

| Landed sentence | What holds now |
|---|---|
| `263-a-handle-s-first-use-empties-a-log-that-holds-bytes.md`, its rule: "Where the log holds bytes, the handle runs one truncating checkpoint on the compartment's connection, the statement `PRAGMA main.wal_checkpoint(TRUNCATE)`, steps the statement to its end, and goes on only where that ends with no error and the answer's one row reads 0, 0 and 0: no busy lock, and a log of no frames." | It stands below the length. At a long log no checkpoint runs behind the write-again, and the first use goes on. |
| The same entry, its rule: "Then the handle syncs the log through the descriptor it opened ahead of the checkpoint, which makes the truncation durable, and sets the mark of the first use behind that sync alone." | It stands below the length. At a long log that sync finds the log as the write-again left it, and the mark follows it too. |
| The same entry, its reason: "With the step, every row visible at a first use stands in the file behind a sync, with no older log in front of it, within the limits below; a row committed later stands in the log behind its commit's sync." | At a long log each such row stands in the main file behind a sync, or in the log behind the sync of the write-again. The log is the whole one, so no older prefix can stand in front of newer pages: no page of the main file is newer than its last frame. |
| The same entry: "So the gate is whether the log holds a byte at its start, and a live peer's log that holds bytes is emptied too." | A live peer's long log is written again and left. |
| The same entry: "A handle's first put into a compartment under `Full`, beside a log that holds bytes, takes the engine's checkpoint lock and write lock once and waits for readers, whether the put is a repeat or a new payload." | Beside a long log it takes the write lock alone and waits for no reader. |
| The same entry, on `38-two-durability-modes.md`: "where an earlier sync of that log failed, a new sync of the log covers nothing; so under `Full` a handle's first use of a compartment whose log holds bytes runs a truncating checkpoint of its own, which copies every frame that the index has not marked as copied and then syncs the file, and then syncs the emptied log; that checkpoint holds the write lock, on that first use alone." | It stands below the length. At a long log the write-again and its sync stand in the checkpoint's place, under the write lock too. |
| The same entry, on `38-after-a-failed-sync-inside-commit.md`: "the first put of each handle into the compartment empties the log into the file by a checkpoint, behind the file's sync where the checkpoint copied frames, and syncs the log before it acknowledges anything" | It stands below the length. Beside a long log the first put writes the log again and syncs it before it acknowledges anything. |
| The same entry, on `38-a-handle-s-lock-and-its-open-compartments.md`: "The lock is held through the step and its waits too, and the step truncates the log at a first use." | The lock is. The step truncates a shorter log alone. |
| The same entry: "Record EX-2 (#213:288), "Before a handle's first acknowledgement in a compartment it has synced the root and, in the full mode, the compartment's log", stays true and reads with "and has emptied a log that holds bytes into the file"." | The record stays true. The words that it reads with hold below the length. |
| `292-a-handle-runs-every-checkpoint-itself-and-each-copies-every.md`, limit 3: "The close checkpoint is the engine's, but for the connection of a failed pass, which runs none. At a connection's last close the engine copies the log under the file's exclusive lock, removes it and reports no result; a handle that only reads runs no pass, and its last close is such a checkpoint. That the log stays where that checkpoint fails is read from the source and held by no case." | The connection of a `Full` store beside a long log or an unsynced copy runs none either. The rest stands. |
| The same entry: "The handle's other compartments, and a handle quarantined by another fault, close as before: a build that held the close checkpoint on every connection of a quarantined handle changed six lines more and turned no case red, and behind those closes no sync of the file failed, though one of the log can have, whose commit is not in the index." | They close by rule 1 above. The frames of a commit whose own sync of the log failed then stay in a long log's file, outside the index. The next recovery can admit them, and the write-again syncs them. That put answered `OutcomeUnknown`. |
| The same entry, limit 4: "With limit 3 this makes a loss that no call reports: a last-close checkpoint whose sync of the file fails reports nothing and keeps the log, and on that mount a later handle's whole step can then truncate the only durable copy of a payload whose put answered `Ok`." | It stands below the length. No close copies a long log and no first use truncates it. |
| The same entry, on the crate's text: "It holds but for a connection on which the function or the reading answered an error that quarantines the handle, whose close runs no checkpoint and keeps the log where it closes the file last." | The connection of a `Full` store that rule 1 above names is a second exception. |
| The same entry, "The bound.": "Where the length that the put read ahead of its write is at least `bound` bytes, 268,435,456 (256 MiB), the handle first runs the function with the truncating statement, patient." | It does so from the cut that stands. |
| The same entry, "The bound.": "So a put starts its write where the length it read ahead of the write is shorter than the bound, or behind a whole truncating pass; the length is not read again under the write lock, a peer's commit between that read and the put's `BEGIN` can carry the log past the bound, and for handles whose read of the length succeeds the log's file holds at most the bound and one transaction's frames for each handle that writes, since each handle reads the length ahead of its own write (an unreadable length runs no bound, as "The costs" states)." | It holds with the cut that stands in the place of the bound. |
| The same entry: "A put that writes, beside a log of 256 MiB, waits up to the connection's busy timeout for a reader of the log to leave and for a writer to end, and answers `Unavailable` with the handle usable where they stay." | It does so beside a log at the cut that stands. |
| `226-a-chunk-s-new-payloads-are-stored-by-one-batch-put.md`: "A log that a reader's snapshot keeps long grows to the bound of "A handle runs every checkpoint itself, and each copies every frame or none" (`292-a-handle-runs-every-checkpoint-itself-and-each-copies-every.md`), 256 MiB of the log's file as a handle reads it ahead of its write: there a put or a batch that writes first runs one truncating pass and is refused, with nothing written, while a peer holds that pass back." | It grows to the cut that stands, and the refusal comes there. |
| The same entry: "Read with these: the open log grows to the frames of its largest batch and can pass them, since a batch's frames join those that wait in the log under the handle's threshold of 1,000 frames and a peer's read or write can hold back the handle's pass and the log's restart; the store leaves `journal_size_limit` at the engine's default and runs a truncating checkpoint at two points alone, a first use under `Full` that finds bytes in the log and a put or a batch that writes beside a log of 256 MiB or more, so in the engine's normal reuse the log keeps its greatest length, which later commits overwrite from its start after a restart, until one of those passes is whole or the compartment's last connection closes, and a truncating checkpoint that any connection completes, or a `journal_size_limit` that a peer or an adopted connection sets, can cut it sooner." | The first point stands below the length of a long log, and the second at the cut that stands. The pass behind a commit from half on is a third (entry 677). A close leaves a long log. |
| The same entry: "Ahead of its write, a batch that reads a log of 256 MiB or more runs one truncating pass, patient: where a peer holds it back the batch answers `Unavailable` with nothing written and the handle usable, and an engine error outside the class busy quarantines the handle with `Unavailable` and nothing written." | It does so from the cut that stands. |
| `227-a-new-compartment-s-file-takes-512-byte-pages.md`: "The log's bound of 256 MiB stays in bytes of the log's file, as ticket 292's entry rules, and is a check ahead of a write." | It stands, and the longer cut of 448 MiB is in bytes of the log's file too. |
| `482-a-start-refuses-a-store-whose-main-file-and-log-are-not-of-o.md`, "The bound.": "A life of the record store or of a compartment leaves fewer: at most about 500,800, by 256 MiB of log and one transaction at 512-byte pages." | It stands for the record store. A compartment leaves at most about 876,400 by the longer cut, and about 938,400 with the largest chunk. Both are fewer than 2^20. |
| The same entry, which entries 564, 588 and 610 quote: "A compartment's log keeps its bytes until a call names the compartment, and the spool's until the next start opens it, so each word on a stopped root can walk those logs again, and each start a compartment's, up to 256 MiB for each such compartment." | A long log keeps its bytes behind that call too, up to 448 MiB and one transaction. |
| `598-an-open-refuses-a-log-whose-first-block-does-not-stand-as-it.md`: "A log at a compartment's bound of 2^28 bytes takes 0.14 seconds in an optimised loop of these reads at 500,812 frames of 536 bytes, and 0.02 seconds at 65,154 frames of 4,120, both warm." | The figures stand for that length. A log at the longer cut holds 876,421 frames of 536 bytes. No time was read there. |
| `600-a-blob-compartment-puts-off-the-copy-of-its-log-while-arriva.md`, rule 5: "The last close, which copies the log and removes it." | It stands below the length and under `NoSync`. |
| The same entry, rule 5: "The truncating pass ahead of a write at `bound`, patient, whatever the note says." | It runs from the cut that stands. |
| The same entry, "The price": "It grows by about 2.3 KB for an event of 512 bytes, up to the landed bound of 256 MiB and the one transaction that crosses it: 205.5 MB for 90,000 rows on the rig." | It grows to the cut that stands and that transaction, where the slices do not reach its end. |
| The same entry: "The log grows past the count inside the window too, up to the bound of 256 MiB and one transaction." | It grows up to the cut that stands and one transaction. |
| The same entry: "Behind a kill inside a burst, or behind one with no write into the compartment since, a log the step finds holds every frame since the last whole pass, up to 256 MiB and one transaction." | It holds them behind a stop too, up to 448 MiB and one transaction. |
| The same entry: "What the log grows to widens: inside the window a batch's frames join every frame since the last whole pass, up to the bound of 256 MiB, and one transaction can pass the bound." | They join up to the cut that stands, and one transaction can pass it. |
| The same entry, the limits: "Up to 256 MiB of log and one transaction hold answered puts that no main file holds, where steady small puts with no reader left about 1 MiB." | Behind a first use of a long log it is up to 448 MiB and one transaction. |
| The same entry, the limits: "Each compartment that the handle writes inside a window can hold a log up to the bound and one transaction." | It can hold one up to the cut that stands and one transaction. |
| The same entry, the limits: "At the bound the truncating pass holds every post beside it." | It does so at the cut that stands. |
| The same entry, the limits: "A clean stop of the service that meets an uncopied log copies it in its last close." | It does below the length. A long log stays, and the copy runs behind later puts. |
| The same entry: "A kill inside a burst leaves the whole log to the next first use: 0.5 to 2.5 s at 150 to 250 MB, against 20 to 30 ms at 1 MB." | A stop inside a burst leaves it too. The next first use checks and syncs it, and later puts copy it. |
| The same entry, the limits: "A compartment that gets no write behind the window keeps its log uncopied until its next write outside a window, the bound, the last close or a first use." | A long log stays uncopied past the last close and a first use as well. |
| The same entry, the limits: "The log's file keeps its greatest length until the pass at the bound, a first use or the last close." | It keeps it past a first use and a close that leave the log. |
| The same entry, the limits: "A first `tod status` on a root that a kill left with a long log runs the first use, as it does without this change. It took 3.8 to 4.0 s at 150 MB and 6.3 to 6.8 s at 250 MB on the reader's volume, ended at status 0, and a second call changed no file." | Each call runs the write-again and leaves the log. The log's bytes stay equal and its time of change moves. |
| The same entry, the limits: "So the first use behind a kill copies into a cold file, where a write of one 512-byte page first reads its block of 4,096 bytes." | At a long log the copy behind the read pieces does. |
| The same entry, the limits: "A clean last close took 153.4 ms at 150 MB and 229.4 ms at 250 MB against 21.8 ms, and left no log." | A log of either length is long, so a last close of a `Full` store copies nothing and leaves it. |
| The same entry, the limits: "On a volume with no such room the pass behind a commit quarantines the handle, and a first use refuses the start." | A first use copies no frame of a long log and needs no such room. The copy behind a later put needs it, and without it quarantines the handle. |
| `564-a-start-keeps-a-whole-store-and-tells-a-lost-pass.md`, the step's point 4: "**Store by store,** in the list's order: the read back of the store's two leases, the advice on the main file, the advice on the log, and the read again through the same descriptors." | For a store that rule 6 takes, the advice on the log, its digest and the read past the cache stand behind the read back of the leases. Where that read ends silent, the store's turn ends there. Else the turn goes on as the sentence has it. |
| The same entry, its limit "The switch": "The step keeps a main file's cached pages where the store's log holds no byte, and drops them where the log holds one and the first read gives no word." | It also keeps them where rule 6 spares the advice. Behind a stop that left a long log with no copy unsynced the start now drops the compartment's cached pages, where it kept them before. |
| The same entry, its limit "The advice": "The start can still read such a main page beside a log from the volume." | Behind a spared advice it reads each main page so: `read_pairs` and the engine take the cached main file beside the volume's log. The read that spared the advice took its blocks past the cache. |
| The same entry, its limit "The time of a start": "Each log that holds bytes is read whole for its digest, and once more where the read behind the advices answers `index`." | The log of a store that rule 6 takes is read whole for a second digest too, at every answer. |
| The same entry, the same limit: "The step and `read_pairs` walk it three times, less where a word ends the start." | They do where the advice is spared. Where a direct read was tried and the landed road follows, they walk it four times. |
| The same entry, the same limit: "Of the main file the reads load the header and the pages that they compare, behind the advice from the volume." | Under rule 6 the blocks of the header and of those pages come from the volume with no advice. The first read and `read_pairs` take them from the cache where they stand there. |
| The same entry, its limit "Shapes that no read tells": "The start can then come up healthy with earlier events lost at once, unless `cover`, `rows` or the open refuses." | Behind a spared advice the cached main file still holds those events. They are lost once its pages leave the cache, with no line, as by the step of entry 386. |
| `608-a-start-reads-back-the-main-file-s-blocks-that-its-log-names.md`: "Behind a kill, the step asks the kernel to drop the cached pages of each store whose log holds bytes, and the reads judge the pair from the volume, but for a page that the advice left in the cache (entry 564, "The advice")." | So it does behind a stop that left a long log. For a store whose advice rule 6 spares it drops the log's pages alone, and the step's own read takes the main file's blocks past the cache. |
| The same entry: "A compartment's first use copies its log's frames of 512 bytes into blocks of 4,096 bytes, and the kernel reads each such block ahead of the first write into it: a single read of 0.38 to 0.57 ms, for about 112 blocks in each 1,000 events of 512 bytes." | At a long log the copy behind later puts does. |
| The same entry, item 1: "`judge_with` of `crates/tod/src/serve/setup.rs` runs it behind a `HostFns::read_pairs` that answers nothing and ahead of the stores' open." | The walk of the log stands there. The reads of a long log's blocks stand behind the open, behind later puts. |
| The same entry, item 1: "The read back's descriptors would close while the engine holds the record store and the spool, and a close of any descriptor of a file drops the process's record locks on that file." | The walk's descriptors close ahead of the open. The pieces go through the handle's own descriptor of the main file, which closes behind the file's last connection of the crate (entry 677, rule 10). |
| The same entry, item 4: "The member gets each run of each advised store by rising offset, and both descriptors close ahead of the open." | It stands for each other store and for a shorter log. Of a long log the member gets the pieces, by rising offset too. |
| The same entry: "The words `status` and `replace-spool` on a served root pass `judge_with` through `wire::judged` and read back as a start does, under the data directory's lock." | They do below the length. Their handle takes a long log's pieces too, and reads some of them only where a `status` puts the text of an alert, by rule 3 above. |
| The same entry, on entry 564: "A page of a compartment's runs that stands in no cache now comes from the volume ahead of the open, inside that span." | It does below the length. |
| The same entry, the limits: "Its log keeps its bytes, so each start reads its named blocks back again, and no copy of that start uses them." | Each start walks a long log and reads none of its blocks. |
| The same entry: "On the road of `judge_with` the read back now stands between `read_pairs` and the open." | Of a long log the walk alone stands there. The pieces are read behind later puts. |
| `294-the-first-use-writes-the-log-again-before-it-copies-a-frame.md`, its first rule: "Only then does it run the step's pass, as "A handle runs every checkpoint itself, and each copies every frame or none" (`292-a-handle-runs-every-checkpoint-itself-and-each-copies-every.md`, the blob store's entry; the record store's entry 291 has the same title) has it, and the sync of the emptied log." | Under `Full` it stands below 4,096 uncopied frames. At a long log the step runs no pass, and the last sync covers the log as the write-again left it. |
| The same entry, its second rule: "The first use puts that setting on the connection behind the sync of the emptied log and ahead of the mark of the first use; an engine error of that call quarantines the handle at `empty the compartment's log`, with the first use still owed." | It does so behind the last sync of a long log too. The close can then hold the checkpoint off again, by rule 1 above. |
| The same entry, limit 4: "The hold belongs to each connection: a handle's first put into that compartment empties the log into the file, and its connection's close as the file's last, where its checkpoint passes and the connection keeps no persistent log, removes the log and the index; a handle that only read and closes last keeps both, also behind another handle's first put, and the hold keeps the log's bytes as they stand, which can include the frames of a commit whose sync failed that a later recovery indexes, as `38-after-a-failed-sync-inside-commit.md` states." | A first put, or a first `get` by entry 348, leaves a long log in place, and a close leaves it by rule 1 above. |
| The same entry, limit 4: "The rebuild reads the log's valid frames once, by the engine's recovery of the index (a count from its source, not a measured time), until a first put empties the log." | A retained long log is read so at each such attachment, until the copy behind later puts ends. |
| The same entry, on its second rule: "The next handle's first use writes that log again and empties it where the log still holds bytes; where a busy or failed first use came behind a truncating pass that answered 0, 0 and 0, the log is empty while no peer has filled it again, and the next first use syncs it alone." | It writes a long log again and leaves it. |
| The same entry: "In every other case it runs the engine's checkpoint, which copies the log into the file, syncs it and, where that checkpoint passes and the connection keeps no persistent log (`SQLITE_FCNTL_PERSIST_WAL`, which an adopted connection's caller can set), removes the log and the index: a handle whose first use is done, and a handle admitted beside no log or an empty one that only read, or whose first use, beside a log that a peer had filled meanwhile, answered busy or quarantined ahead of the second write, at the root's sync, at the log's open or at the read of its first byte." | Rule 1 above takes the close beside a long log or an unsynced copy out of these cases. |
| The same entry: "Each frame that this close copies was written behind this handle's step or by a commit whose own sync of the log passed: a commit whose sync failed is in no live index, and the step has emptied what stood before." | The step can have left what stood before, written again and synced. |
| The same entry: "In the other order the waiting handle takes the lock between the first one's `ROLLBACK` and its pass, writes the log back while that pass waits, and the pass then truncates it; both orders end with the log emptied." | At a long log both orders leave it, written again and synced by each. |
| The same entry: "The count is the frame count and not the file's length, since a log file can be far longer than its frames: the bound of `292-a-handle-runs-every-checkpoint-itself-and-each-copies-every.md` lets it reach 256 MiB, and a full pass keeps the file's length." | The longer cut lets it reach 448 MiB. |
| `347-the-first-use-step-compares-the-log-with-what-the-engine-adm.md`: "Where every comparison held, the step runs the pass and the sync of the emptied log, as `291-a-handle-runs-every-checkpoint-itself-and-each-copies-every.md`, `277-open-and-from-connection-empty-a-log-that-holds-bytes-before.md` and the `293` entry have them." | It is a sentence of the record store's step. It stands whole. |
| `348-a-handle-s-first-use-compares-the-log-with-the-engine-s-inde.md`: "Where every comparison held, the block runs the pass and the sync of the log, as on the base." | At a long log it runs that sync and no pass. |
| The same entry, limit 12: "A first use whose comparison and sync pass and whose truncating pass an older reader holds back answers busy with the block still owed, so each retried `get` or put that takes the write lock reads, writes back and syncs the admitted log again and waits for its connection's busy timeout again, as the second write's limit 3 states for a retried first put." | At a long log no reader holds the block back. |
| The same entry, limit 12: "A first `get` beside N admitted frames reads and writes back 32 + N x (page size + 24) bytes under the write lock, syncs the log, runs the truncating pass and syncs it again; the service's start pays it at its first read of a compartment." | At a long log it runs no pass. The second sync then finds no byte to write. |
| The same entry, on entry 294: "This entry takes the step at a first `get`, and that limit leaves under `Full`: the reader's first `get` empties the log." | It leaves a long one. |
| The same entry: "Under `Full`, a first `get` or `get_within` whose root comparison holds, beside a log that holds bytes, runs the handle's first `pass` where its comparison and sync pass, and that `pass` drops a busy handler that the caller set on an adopted connection under the handle's lock." | At a long log it runs no `pass`. The caller's handler stays until a put runs the first one. |
| The same entry, on the restore: "Under `Full` the first use of a handle, a first put or a first `get`, syncs the log, and its pass syncs the file where the index has frames not marked as copied; the first put syncs the root." | At a long log no pass runs, and no frame is copied at the first use. |
| `588-a-compartment-s-first-use-refuses-a-log-with-a-later-put-beh.md`: "The service opens each compartment once and empties the log at its first use." | It leaves a long one. The state that this sentence set aside can then arise in the service; see "The limits". |
| The same entry, on the limit of a wrong read: "Now: that holds where the block's own read of the frame is right." | The compare still passes such a prefix. A long one is not emptied, so the frame's commit and the later ones stay in the log's file behind the admitted end. |
| `677-a-long-pass-of-a-compartment-s-log-is-synced-in-slices-behin.md`, rule 5: "The truncating pass at the bound and each close of the handle's connection first sync the main file, clear the word and end the read." | The pass at the bound does. A close beside another handle of the process does too. A handle that is alone syncs nothing and leaves the word, by rule 1 above. |
| The same entry, rule 5: "Every close runs that step, since a handle cannot tell that its connection is the file's last." | Every close with an unsynced copy runs the look and every close the test of rule 1 above, for the same reason. |
| The same entry, on rule 5 of entry 600: "Both stand behind the step of rule 5 above." | The pass at the bound does. The last close runs the test of rule 1 above, and beside a long log it copies and removes nothing. |
| The same entry, rule 6: "Once the other process has ended with the log in place, the next first open makes the index anew and the first use copies every frame again." | The first use leaves them to the copy behind later puts. |
| The same entry, rule 7: "The handle's other compartments close as entry 292 has it, each by its own descriptor." | They close by rule 1 above. |
| The same entry, on entry 600: "It does. Where a round is unfinished the close first syncs the main file, clears the word and ends the read." | A close beside an unfinished round does so beside another handle of the process alone. Else it leaves the log and the word. |
| The same entry, the limits: "Below 128 MiB under arrivals a stop runs one whole pass with its sync, about 11 s on the deep root by the earlier build's figure at 105 MB. A stop inside the first slices syncs what is left at once. Where frames were committed behind the copy, the last close then copies them with a sync of its own, so such a stop runs two syncs of the main file." | A stop runs that pass below 4,096 uncopied frames alone, about 2 MB of log. A stop inside slices copies and syncs nothing. |
| The same entry, the limits: "No put comes to an idle compartment, so its copy stays unsynced until the next put or the close." | It stays unsynced past the close. |
| The same entry, rule 4: "The length stands as it was ahead of the write, and as 0 behind a put's own pass at the bound." | It counts as 0 behind the pass at the cut that stands. Between 256 MiB and the longer cut no pass has run, so the length counts as it is. |
| The same entry, rule 6: "The word is read ahead of the step's transaction and once more behind its `BEGIN IMMEDIATE`, since another handle can set it and copy every frame while the step waits for that lock." | The second reading stands behind the `ROLLBACK`, right ahead of the pass, by rule 2 above. |
| The same entry, rule 6: "It changes no byte of the main file and of the log, and in the index nothing but the engine's own locks and read marks." | It holds where the first reading finds the word. Where the second one does, the write-again has written the log's own bytes once more and synced them. |
| The same entry, rule 6: "Where the setter ended with the word set, the refused handle's own connection keeps the index too: every connection of the file, that one included, has to end with the log in place before an open makes the index anew." | It stands. A setter that closes in the refused handle's process still syncs its copy and clears the word, so the retry goes on. One that is alone in another process now ends with the word set. |
| The same entry, on `38-two-durability-modes.md`: "The cost is one descriptor of the main file for each handle that prepared a copy of the compartment." | A handle that reads a piece opens that descriptor too, by rule 3 above. |
| The same entry, the cases: "The pass at the bound and a close each sync the main file with the word at 1, and the engine's call finds it at 0." | A close does so beside another handle of the process alone. |
| The same entry, the cases: "Behind a put whose COMMIT is refused the close still syncs the copy and clears the word first: at that put where its ROLLBACK is refused too, and else at the handle's end." | It does so beside another handle of the process alone. |
| The same entry, the cases: "A sync or a clearing that first fails at a close leaves the log and the word, and a second compartment of that handle still syncs its own copy." | The first half stands for a close that syncs. The second compartment does so where another handle of the process has its file open. |
| The same entry, the limits: "The other is the pass of a first use whose word read 0 behind `BEGIN IMMEDIATE`: another handle's copy can start between that step's `ROLLBACK` and the locks of its pass. Where the copy's owner then ends with no sync while the pass waits, the pass cuts the log." | The gap begins behind the second reading of rule 2 above. It is closed for handles of one process, whose close syncs beside the waiting handle, but where that sync fails. What stays is an owner in a process from outside. |
| The same entry, the limits: "A process from outside or a second handle that closes last then lets the log go with no sync of the main file, as the first limit says behind a kill." | A process from outside does. A second handle of this crate reads the word at its close and leaves the log, by rule 1 above. |
| The same entry, the limits: "Where another handle has since set the word and ended, by a kill or as in the limit above, with no frame behind its copy, and this connection closes last, its close lets the log go in the same way." | That close reads the word and leaves the log, by rule 1 above. |
| The same entry, the limits: "A start behind a kill in a round first writes the copy's dirty pages at its advice on the main file, and the first use then copies the log again." | The start spares that advice by rule 6 above, and the first use leaves a long log to the copy behind later puts. |
| The same entry, the limits: "Where it commits behind a kill in a slice, or is the last to close the file, it starts the log anew or removes it with no sync of the main file." | It does so behind a stop in a slice too. A handle of this crate that closes last leaves the log, by rule 1 above. |
| The same entry, "The figures": "**The cut at 256 MiB** is the landed bound." | Behind a first use of a long log the cut is 448 MiB, by rule 5 above. |
| The same entry, on "The price" of entry 600: "Behind that the slices and the arrivals run beside each other, and the bound cuts the log where the slices do not reach its end." | The cut that stands does. |
| The same entry, "The ruling": "Ruled by the decision panel on 29 December 2026: slices from 128 MiB with the cut at 256 MiB; a mark that says that a copy stands unsynced, as a word of the engine's index; a first use that finds the word set gives up nothing; and nothing in this change on a reader from outside the service." | The ruling below adds the longer cut. Slices still begin at 128 MiB. |

**The sentences of this entry that rule 6 ends.** They stood in this file ahead of it and landed nowhere.

| Sentence | What holds now |
|---|---|
| "The start's step keeps the drop of the main file's cached pages." | It spares that drop for a store that rule 6 takes, where the read past the cache ends silent, and else keeps it. |
| "It tells a pass that the volume lost only where the drop hands it the volume's own bytes, since a cached page still shows that pass." | The direct read hands it the volume's own bytes too. |
| "The start's step keeps the drop of the main file's cached pages, and the wait behind a stop in a slice stands as a limit." | The wait stands where the advice is not spared. |
| "The set-up of 15.6 s stands inside the 30 s that a start may take, and past the aim of 10 s of issue 682." | The start behind such a stop took 1.0 s in the preview of rule 6. |

## The cases

The adapter's cases stand in `crates/tod-blob-fs/src/tests/slices.rs`, over the range function, the sync, the clock and
the trace of the engine's passes of entry 677. The reading of a piece and each sync of a log that holds bytes are recorded
too.

- `a_close_leaves_a_long_log_and_an_unsynced_copy_...`: at 4,096 uncopied frames and with slices left, a close syncs
  nothing and keeps every byte of the main file, the log and the index. At 4,095 frames, and on a `NoSync` store at both
  lengths, no log stays. A first use over the same files empties the log at 4,095 and leaves it at 4,096. The
  close beside the handle's own copy asks the engine for no count.
- `a_close_whose_reading_fails_...`: a denied reading runs the landed pass, and the log leaves.
- `a_close_beside_another_handle_syncs_its_copy_...`: two used handles and a whole unsynced copy. The first one's close syncs
  the main file and leaves the word at 0 while the log still holds its old salts, and the second's next commit starts the log
  anew. Behind a failed range that close syncs nothing and leaves the word.
- `a_handle_that_closes_last_behind_the_unsynced_copy_of_another_...`: the first handle's sync fails at its close, and the
  second leaves the log and the word.
- `a_close_that_cannot_read_the_word_...`: the same second handle beside an index with a second name, whose word does not
  read, leaves both too.
- `a_first_use_reads_the_word_again_...`: another handle copies the whole log and closes with a failing sync, once as the
  first use begins its write-again and once behind its end. Each first use answers `Unavailable`, and the log and the word
  stay.
- `a_copy_behind_the_second_reading_is_synced_by_its_owners_close_...`: another handle copies a long payload and closes as the
  first use asks for its pass. The main file is synced with the word at 1, and the pass finds the word at 0 and cuts the log.
- `a_handle_refused_over_the_word_works_again_behind_the_setters_close`: the setter closes beside the handle that it had
  refused. Its sync clears the word, and the same handle's next `get` ends its first use.
- `a_failed_write_under_the_longer_cut_ends_the_handle_...`: behind a first use of a long log a slice runs past the bound, and
  the system then tells a failed write, once ahead of a put's commit and once behind a `get`. Each answers `Unavailable` and
  so does a later `get`. The close, alone and beside another handle, syncs nothing and keeps the log and the word.
- `a_put_over_a_torn_commit_behind_a_long_log_...`: a commit cut ahead of its mark, and one with a failing frame ahead of its
  whole mark, each stand behind a long log. A shorter put writes over the first frames, and the next first use passes with
  every answered payload and without the torn one. The third leg lays the second cut of "Two power cuts" below.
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
  copy in the put that reads the last. A failed piece gives way to the copy in the same put, and no later put reads one, past
  the end of the slices too. The pass at the longer cut drops what is left.
- `past_the_bound_the_rounds_behind_a_first_use_...`: the first use finds the log just under a lowered bound. Three rounds
  then run in slices past it, with no pass. The second copy holds over 4,096 frames and the third under. The put behind the
  settle of the third runs the pass at the bound.
- `each_landed_pass_behind_a_first_use_...`: puts carry the log past the bound to the longer cut, once with slices left and
  once with pieces left, and the pass runs there. On a third leg it runs in the place of a copy that cannot be prepared.
  Behind each of the three a later copy meets the pass at the bound.
- `a_held_pass_behind_a_first_use_...`: a reader holds back two copies and a pass in the place of one. Each put past the bound
  still answers `Ok`, and behind the reader the copy runs in slices.
- `from_half_the_bound_a_note_puts_nothing_off_and_a_pass_cuts_...`: at four fifths of the bound, and past the bound, the
  copy begins under a young note, and the pass behind the last slice truncates.
- `each_other_road_that_closes_a_handle_leaves_the_log`: four closes keep each byte of the main file and the log, and the word:
  an adopted connection over a long log with no copy, a connection retired inside its transaction over its own unsynced copy, a
  handle refused over the word of another, and a handle over its own unsynced copy. At the last two the index stands away from
  its name, so no word reads. Two tests of the code keep the log at each of these two, the word that does not read and either the
  setting of the refusal or the handle's own copy. The case fails there where both are gone. The setting of the refusal is
  `hold` of entry 677. Without it this case passes, and two cases of that entry fail at their look at the setting itself:
  `a_first_use_that_a_copy_overtakes_at_its_begin_...` and `a_busy_first_use_over_a_word_that_does_not_read_...`. The one state
  of the files that rests on it is a log left in place where the other handle has synced its copy ahead of this close.
- `a_close_empties_a_settled_log_and_one_restarted_behind_a_first_use`: over a log of 4,096 frames or more that are all copied and
  synced, a close runs its pass and the log leaves. So it does behind a first use of a long log, once the slices have ended and a
  put has started the log anew, since that first use gives the engine's own checkpoint on close back.
- `a_first_use_of_a_long_log_writes_each_of_its_bytes_again`: by the kernel's count for the thread, a first `get` writes as many
  bytes between its `BEGIN IMMEDIATE` and its `ROLLBACK` as the log's file holds.
- `one_piece_left_holds_the_copy_back_at_half_the_bound_and_the_engines_lock_stands`: at a log of half the bound with three pieces
  handed on, the first put reads two and begins no copy. The next put reads the third and then copies. Behind the reads the
  engine's lock on the main file stands, which the close of a new descriptor of that file would drop.
- `a_put_reads_the_pieces_of_its_own_compartment_alone`: two pieces are handed on for a second compartment. A put into the first
  one, which opens ahead of it, reads neither, and a put into the second reads both.

Two ends of a close stand with no case that can fail on them. The reading connection of a copy could close with the engine's
checkpoint on and turn no case red, since it always closes ahead of the handle's own connection and so is never the file's last.
A connection retired inside its transaction over a long log with no copy asks for the counts there and is refused, so its close
takes the reading as failed and runs the landed pass, and the put that fails waits for the main file.

`the_read_back_hands_on_the_pieces_...` of `crates/tod/src/stores.rs` holds the count of 4,096 frames, the name of a
compartment and the cut at 256 KiB. `a_start_over_a_long_log_leaves_its_blocks_to_the_puts_...` of
`crates/tod/tests/serve_parts.rs` brings the stores up again behind a stop, once by the road of a start and once by that of a
word. Neither reads a named block. Later puts read each one once with the word at 0, and the copy begins behind the last.

Six cases S21 of `crates/tod/tests/serve.rs` hold rule 6. A stand-in hands the volume's bytes to the direct read and leaves
the file's bytes as the cache holds them. Each case reads the list of advices and the list of blocks read directly.

- `s21_a_lost_pass_behind_a_compartment_s_log_that_started_anew_...`: the third state of entry 564 on a compartment's files
  with the word at 1. The start is refused by `tail`, and so is the next one.
- `s21_lost_last_writes_of_a_compartment_...`: the first state of entry 564 on such files. The log moved, so no block is read
  directly and the main file gets its advice. The start comes up with each payload ahead of the loss and none behind it.
- `s21_a_start_over_the_word_and_a_log_that_held_...`: the files of a copy with no earlier filling. One block is read directly,
  the main file gets no advice, and the start comes up with every payload.
- `s21_the_direct_read_takes_4096_named_blocks_...`: two pages in each of 4,096 blocks, and two pages past the file's end. The
  block of the header and each named one are read once, and the advice is spared. At 4,097 blocks the landed road runs alone.
- `s21_a_moved_log_a_failed_read_and_a_refused_flag_...`: behind each of these, and behind a block that comes short, the main
  file and the log get the landed advice in its order.
- `s21_the_direct_read_judges_the_header_and_the_named_page_...`: one byte that differs on the volume, in the header and at both
  ends of the named page. The bytes beside the page, in its own block, tell nothing.
- `s21_no_other_store_word_salt_or_file_system_...`: another file system, the record store's name with a value at the word's
  place, the word at 0, an index of other salts and one with two unlike headers. Each takes the landed road alone.

`read_direct_gives_a_dirty_page_whole_...` of `crates/tod-host-os/tests/cache.rs` reads a real file on the target's own file
system. A read past the cache leaves no page there, a dirty page comes whole, and the flags read as before behind a read that
ended and behind one that failed. The case `a26_the_word_of_an_unsynced_copy_...` of entry 677 now tells the silent read over
the word from the silent read without it.

Landed cases change. `with_no_drop_the_long_log_answers_ok` reads the log's bytes kept, where it read an empty log.
Two cases of entry 677 change at the close: the one of the pass at the bound no longer reads a sync there, and the one of a
first use over the word reads the word at 1 behind the close. There the leg of the adopted connection has a second handle
beside that close, whose sync it lets fail. Three more cases of a close of that entry open a second handle beside it, since a
handle that is alone syncs nothing. They are the one of a put that was turned back, the one of a sync or a clearing that fails
at the close, and the one of a failed compartment beside another one. The case of a copy that overtakes a first use at its
`BEGIN IMMEDIATE` now reads the sync of the write-again ahead of the refusal.

## The limits

- **A start behind such a stop** reads the log five times ahead of the open: the digest, three reads of the pair and the walk
  of the read back. Over a store that rule 6 takes it is six times, by the second digest, and seven where the landed road
  follows a direct read. The engine then recovers its index from the log, and the write-again reads it, writes it and syncs
  it. A start behind a clean stop found no log before. Each word on the stopped root walks the log too, and one that reads a
  payload runs the write-again: two calls of `tod status` took 2.1 s each at a log of 134 MB in the preview.
- **A compartment that takes no put** keeps its long log. Each start pays its steps and the write-again again.
- **A compartment that takes few puts between two stops** can keep its long log across them. The pieces, the copy and the
  slices go on behind puts that commit alone; a repeat and a `get` move none of them. A stop carries none of that work
  over: the next start hands on every piece again, and the next copy begins its slices at the start of the main file. Where
  no run reaches the end of the slices, the log can grow from start to start. The growth ends at the longer cut of 448 MiB,
  where the next put of a new row runs the landed truncating pass whole.
- **The pieces first.** Until they are read no copy begins, and the log grows by what is posted. On the large root above
  they are about 10 s of the volume's time, spread over the puts.
- **Memory for the pieces.** A piece that is read puts its blocks in the page cache, and nothing holds them there until the
  copy. The time of the copy below holds where they still stand there. Where the pieces, gaps included, are longer than the
  memory left for the cache, the kernel can drop the first of them ahead of the copy, and the put that copies then waits for
  each dropped block, 0.38 to 0.57 ms by entry 608. Arrivals can put the copy off behind the last piece below half the bound,
  and the pieces wait as long. Where a start hands no pieces on, the copy waits for each block itself. Read from the code, not
  measured.
- **The walk counts more than a recovery admits** where a kill left a commit half written. The first use can then empty a
  log whose pieces stand handed on. Later puts still read them, for no gain, and the due pass runs behind the last. The case
  of the close lays that end with a log of 4,095 frames and a piece handed on beside it.
- **The record store.** A start behind a kill still reads that store's main file page by page where its log holds bytes,
  13.5 s on that root. It takes a ticket of its own.
- **Room.** The root holds up to 448 MiB and one transaction more for each compartment until its rounds have caught up.
- **Where rule 6 does not spare the advice** the start waits for the copy's dirty pages as before, in one call: behind a word of
  the direct read, at a direct read that fails, at a log that moved, at more than 4,096 blocks and off XFS. In the preview below
  that call took 25 to 27 s on the build before.
- **A spared advice leaves a cached main file beside the volume's log.** That is sound over a log that held. A start that ends
  between the log's advice and the second digest leaves it over a log that moved too, and no line says so. The next start
  judges that pair with its own first read. A page of the log that its advice left in the cache reaches the second digest from
  there, so that digest can agree while the volume lacks the page (entry 564, "The advice").
- **The copy's pages reach the volume later** where the advice is spared: by the kernel's own time or by the syncs of the next
  round. Until then a power cut meets them as it meets any unsynced copy, and the log holds each of their frames.
- **The preview of rule 6,** by the author and no row of the host rows. Each cell is one run on the same root, on one host with
  one network block volume under XFS. The program ran the service's own set-up. *The build before* is `59c41b51c71a`. Ahead of
  each run the log was folded into the main file and synced. The feed then left 209 MB of log and a copy of about 251,000
  frames with slices left. The main file grew from 2.12 to 2.52 GB over the six runs.

  | Right behind it | The build before | This build | Dirty memory at the begin, before and now | Blocks read directly |
  |---|---|---|---|---|
  | A stop in a slice: the start's set-up | 25.9 s, 24.9 s of it in the advice on the main file | 1.0 s | 349 and 370 MB | 1 |
  | A kill in a slice: the start's set-up | 28.1 s, 27.2 s of it in that advice | 1.0 s | 383 and 329 MB | 1 |
  | A stop in a slice: `tod status` | 26.9 s | 2.4 s | 341 and 358 MB | 1 |

  The first reading of the start behind a stop in a slice, on a main file of 2.17 GB, was 15.6 s. So the build before stood past
  the aim of 10 s of issue 682 in each reading, and this build stands inside it. The first use behind the set-up took 1.4 to
  1.5 s on both. No row was read on a device that loses writes, and none with a left-over filling of thousands of blocks.
- **A log near the bound.** In the preview of the built cut, 64 puts a second behind a stop at 262 MB ran two rounds. The first
  copy began at 15.6 s and settled at 49.9 s. The second held 12,370 frames and ended 1.8 s later, and the pass behind its
  last slice cut the log in 73.5 ms. The log's greatest length was 259.4 MiB. The longest put took 615 ms, the one that began
  the first copy. No other put took 100 ms.
- **A second stop inside the first minute** leaves less room. The log can stand above 256 MiB by then, and the next start
  hands on every piece again and copies the whole log again under the same 448 MiB.
- **A burst that fills its chunks** can meet 448 MiB with slices left. The pass there then holds one put, as it did at
  256 MiB. In a preview behind the same stop, 64 batches a second of 30 bodies of 512 bytes were asked for, 1,920 bodies a
  second. The second round began at 54.0 s with 240,134 frames. The log met the cut 62.6 s behind the first batch, with slices
  of that round left. That put took 30.9 s: it synced what the round had left, then copied 58,745 later frames and synced
  the main file again. A start behind a stop with a long log is no moment for a burst. `tod status` prints no length of a log.
  In the health document `oldest_pending_age_ms` shows how long a pending event has waited behind such a put.
- **The same burst on a root whose log was short at the start** has less room. The cut is 256 MiB there, and under the note
  the first copy begins at 128 MiB, over about 250,400 frames. In the preview above the log grew by 3.5 MB a second in the
  first round, so 128 MiB last about 39 s. That round took 37 s over 577,573 frames. So the room outlasts the first round,
  and a second round has what is left of it. Read from the code and from that preview's figures, and not run.
- **Rounds that stay long.** Where each round holds 4,096 frames or more, the longer cut stands for as long as the feed lasts,
  at most until the log meets 448 MiB: no commit starts the log anew between two such rounds.
- **The put that begins the copy** copies the whole log: 379 ms at 200 MB, 535 ms at 262 MB, 615 ms at 265 MB and, under the
  batches, 884 ms at 310 MB in the previews.
- **A log at the cut.** A first put that finds 448 MiB runs the landed truncating pass whole. A stop leaves such a log only
  where one transaction carried it past the cut.
- **A process from outside** that has the file open and commits or closes last behind a stop in a slice starts the log anew
  or removes it with no sync of the main file, as entry 677 says behind a kill in a slice. It can also make a whole copy and
  end in one of three gaps of a handle here: between a close's test and the close, between a first use's second reading of the
  word and its pass, and between the reading and the pass of a put from half the bound on. The log then leaves with no sync of
  the main file. A handle of this crate in another process counts as such a process: the look of a close sees the handles of
  its own process alone. A handle of the same process that copies there holds its read, and its close sees the first handle.
- **Two handles of the process on one file.** Where the sync of a close fails, or a range or a sync failed ahead of it, the
  word stays at 1. The next commit of the other handle can then start the log anew, and the pass of its first use can cut the
  log in the gap behind the second reading, as on the build before. A handle that opens
  the file behind the look of a close can keep the index alive by its own connection. It then answers `Unavailable` until it
  ends itself. Read from the code. The service holds one handle.
- **ext4.** On its default mount a sync behind a failed one can pass and leave the pages off the disk (entries 292 and 294). The
  write-again's sync then proves nothing about the frames of a failed commit, and puts behind them can be lost at a power
  cut, where the truncating pass had copied those frames. A start of the service refuses every file system but XFS.
- **A volume that reports a lost write of the log as done** loses with it what the main file held behind a stop before.
- **An earlier build** that opens such a root empties the log at its first use, as behind a kill. A start of this build alone
  does not clear the word for an earlier build (entry 677).
- **Two power cuts.** The first leaves a torn commit behind the last admitted one, and the first use leaves both in the long
  log. A shorter put then writes over the torn commit's first frames, and a second power cut tears that put's last frame
  inside its header. Entry 588 names this state beside a second handle: the next first use refuses the log. No answered put
  is lost. A case lays the state from files: each start refuses, both files keep their bytes, and the answered puts read from
  the log cut at the last of them. So this refusal can stand on a root that lost nothing. The operator then keeps the root
  whole and lays no older copy over it on this line alone.
- **Another page size.** The length counts frames of the file's own page. A log of another page than 512 bytes has no
  pieces, as entry 608 has it.
- No power was cut. The state of a cut is laid from files.

## The ruling

Ruled by the decision panel on 30 December 2026, on the form as built. Admitted are:

- a stop that leaves a long log in place, with no pass and no sync of the main file;
- a first use that leaves it too, behind the compare, the write-again and its sync;
- the read back of a long log's blocks behind the start, in pieces ahead of the copy;
- the two refusals that now come behind a stop, where each needed a kill before.

At first the panel kept the start's drop of the main file's cached pages, with the wait behind a stop in a slice as a limit. On
30 December 2026 at 02:58 UTC it admitted rule 6 in that limit's place.

The panel ruled on the cut on the same day, in the form of rule 5. It admitted two ends of the longer cut: the first settle,
and the settle of the first round whose copy held under 4,096 frames where the put behind the first settle passes 250 ms. That
put took 1.5 s, so the second end is built.
