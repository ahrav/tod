# A long pass of a compartment's log is synced in slices behind its copy
Area: Local blob store

On a root of 1.0 million payloads and a main file of 634 MB, one pass over a log of 256 MiB held the service's loop for
11.8 s, 11.3 s of it in the sync of the main file. The hash index scatters the pages of new payloads over the whole
main file, so the time of that sync grows with the root. This entry splits such a pass: the frames are copied at once
with no sync, and the sync of the main file then runs in slices of about 10 ms behind later puts. One word of the
engine's index says that a copy stands unsynced. Issue 677 holds the rule under package 1, "Records and store" (#19).

Below, a *pass*, the *mark* and a *peer* are those of
`292-a-handle-runs-every-checkpoint-itself-and-each-copies-every.md`, and the *note*, the *window* and a *due reading*
those of `600-a-blob-compartment-puts-off-the-copy-of-its-log-while-arriva.md`. *The word* is the unsigned 32-bit number
at bytes 132 to 135 of a compartment's index (`-shm`), in the host's byte order. *The copy* is a pass with no sync, *the
read* is the transaction of a second connection that holds the log's end, and *a round* is one copy and its slices.
*Half* is half the bound, 128 MiB.

## The rule

1. **When a copy runs.** On a store of `Durability::Full`, a due pass behind a commit over 4,096 uncopied frames or more
   is a copy. It is due as entry 600 has it, and from half on the note puts nothing off. A shorter pass runs with its own
   syncs. A store of `Durability::NoSync` keeps every rule of entries 292 and 600: under it no commit syncs the log, so a
   power loss behind an unsynced copy could keep pages of commits that the log lacks.
2. **The copy.** The handle opens a descriptor of the main file where it holds none. A second connection, whose close
   runs no checkpoint, begins the read. Ahead of that connection's open and again behind its read, the file at the main
   file's name is compared with the handle's own by device and inode, at every round. The word is written as 1 and read back.
   The handle's connection then goes to `synchronous=OFF`, runs the pass function of entry 292 with the full statement, not
   patient, and goes back to its level, which is read back. The pass copies every frame or none. An interrupt from another
   thread inside the engine's copy loop counts no frame and has written pages of the main file (`sqlite3.c` 69262, 69291).
   No frame is given up by it: the log keeps every frame above the mark, and the mark reaches the log's end only by a pass
   with its own sync or by a copy under the word.
   - Held back, with the mark in the index as it read ahead of the copy: no frame came to count as copied. The word is
     cleared, the read ends and the put answers `Ok`.
   - The answer alone does not say so. An interrupt from a caller's progress handler behind the statement's row, or a busy
     error at the read back of the busy timeout, gives a held or busy answer behind a whole copy. Where the mark moved or
     does not read, the copy ends as a failed one, by rule 7.
   - Where the descriptor, the second connection, the read, the comparison or the word fails, nothing has been copied, and
     the landed pass runs in the place of the copy.
   - A word above 0 that another handle set is such a failure: the handle makes no copy and leaves that word.
3. **The slices.** While a copy stands unsynced, each put or batch that writes into the compartment runs one slice behind
   its commit, in the place of the due reading. A slice syncs ranges of 256 KiB of the main file from the last place on,
   until 10 ms have passed. Behind the last range the handle syncs the file, clears the word and then ends the read. Where
   1,024 uncopied frames or more then stand in the log, the copy runs again behind a new read. Else the landed pass runs,
   with its own syncs. A store that was handed no range function syncs the file in one step at its first slice.
   While the copy stands unsynced the engine reads copied pages from the main file, and the system can drop a page whose
   write failed. So behind the last read of a put's transaction and ahead of its COMMIT, and behind the statement of each
   read, the handle asks whether the system has told its descriptor of a failed write. It asks by the range function, with
   one byte at 2^43, where no page lies, so the call writes nothing. A store with no range function asks by its sync.
   Where the write fails at its completion, the system records the error ahead of the page's drop, since it sets the error
   before the writeback ends (`iomap_finish_ioend_buffered` in `fs/iomap/ioend.c` of Linux 6.18). So an answer behind the
   read covers every page that the read took. An error turns the put back with no frame in the log, and the put or the
   read ends by rule 7.
   The place of the question stands between two bounds, and a case checks both when it compiles:
   - *Above 2^41 bytes, the end of the greatest main file.* The engine gives a file at most 4,294,967,294 pages
     (`sqlite3.c` 15037, 145989), so at 512 bytes a page the file ends below 2^32 pages, 2^41 bytes. A handle takes no file
     of that length or more at any page size (`BOUND` in `crates/tod-blob-fs/src/file.rs`). At a lower place a page of the
     file could lie, and the question would write it and wait for it.
   - *Below 2^44 bytes, the reach of a 32-bit page index at pages of 4,096 bytes.* A 32-bit Linux answers a range that
     begins at 2^32 pages or later with success and with no look at the pending error (`sync_file_range` in `fs/sync.c`
     246 to 254 of Linux 6.18). From there on a failed write would go unheard.
4. **From half on a pass truncates.** The pass behind a commit takes the truncating statement where the log's file
   held half the bound or more ahead of the write, and the full statement below. The handle reads the file's length and no
   count of live frames. A full pass keeps that length, so behind one long log the note would put nothing off in any
   later burst. The length stands as it was ahead of the write, and as 0 behind a put's own pass at the bound. The pass is
   not patient, and it runs with no copy left unsynced.
5. **No frame is given up ahead of the sync that covers it.** While the read stands, no commit starts the log anew. The
   truncating pass at the bound and each close of the handle's connection first sync the main file, clear the word and
   end the read. Every close runs that step, since a handle cannot tell that its connection is the file's last.
6. **A first use that finds the word set** gives up nothing. It changes no byte of the main file and of the log, and in
   the index nothing but the engine's own locks and read marks. It answers `Unavailable` with the detail
   of a held first use, `empty the compartment's log failed: busy error, code 5`, and leaves the handle usable and its
   close with no checkpoint. The index of a killed process lives on where another process has the file open, and its mark
   counts every frame of the copy. A sync there would prove nothing, since the system reports a failed write once, to a
   descriptor that is gone. A commit there would start the log anew. Once the other process has ended with the log in
   place, the next first open makes the index anew and the first use copies every frame again.
   The word is read ahead of the step's transaction and once more behind its `BEGIN IMMEDIATE`, since another handle can
   set it and copy every frame while the step waits for that lock. While the step holds the lock no copy of this crate
   passes: the engine would go on with a passive pass, and the busy handler of the pass function has interrupted the
   connection by then, so that pass ends ahead of its first page. A copy that the lock turns away sets the word for a
   moment, so the step can answer this refusal once with no copy standing, and a later call goes on. A step that ends with
   a failure over a word that is set or does not read leaves the close with no checkpoint.
   A retry on the refused handle goes on where the setter syncs its copy and clears the word. Where the setter ended with
   the word set, the refused handle's own connection keeps the index too: every connection of the file, that one included,
   has to end with the log in place before an open makes the index anew.
   A word that does not read beside a log that holds bytes ends the first use as an index that does not read ends it: the
   refusal of `compare the log with the engine's index`, with the quarantine, ahead of any write. The close's checkpoint is
   held off ahead of the step's first statement. Beside an empty log the word is not read.
   Over a sound log a start or a status word meets that refusal by the compare step only beside another process that holds
   the index file open, with the engine's shared lock on its byte 128, and no other file of the compartment. With no such
   lock the open makes the index anew from the log. A connection of the engine in another process is met earlier, by the
   lease of the start's step (`no sole lease stood on <file> or its log`), with no file changed.
   For a reader of a stopped root: a compartment's file that is opened with the engine's own program gets its index anew
   and, at that program's close, every frame copied and the log and the index removed, so a root that is to be kept as it
   was found is read on a copy.
7. **Failures.** A copy, a range or a sync of the file that fails, a failed write that the question of rule 3 finds, a held
   or busy answer of a copy over a mark that moved, a level that does not read back and a word that does not clear each
   quarantine the handle at the step `copy the compartment's log`. The put answers `OutcomeUnknown` behind a commit and
   `Unavailable` ahead of one. The close of that connection runs no checkpoint. From then on the handle keeps the read to
   its end, clears no word of that compartment, runs no further sync of its main file and answers each read of it with
   `Unavailable`, since the system tells an error once. The handle's other
   compartments close as entry 292 has it, each by its own descriptor.
8. **The start's reads.** `read_pair` and `read_held` read the word beside the index's counts, under the counts' own
   conditions: two equal copies of the header, and the log's salts. A word above 0 is set.
   - The copied count then reads as 0, so the read `index` names no frame of the copy. `cover`, `tail` and `rows` are read
     as before.
   - Where the log then holds fewer valid frames than the index counts as copied, the answer is `HeldRead::ShortIndex`, or
     `cover` where that read speaks first. The log cannot give back what the volume may lack, so the start is refused and
     no index is cut.
   - Beside no log the word is not read, and the start goes on.

   The step of `564-a-start-keeps-a-whole-store-and-tells-a-lost-pass.md` needs no arm of its own. It cuts
   behind a read `index` over a silent first one, and with the word set neither read gives `index` over a log that holds
   every counted frame.
9. **The call.** `tod_host_os::cache::sync_range(file, at, length)` is one call of `sync_file_range` that writes the range
   and waits for it. Off Linux it answers `Unsupported`. `crates/tod/src/stores.rs` hands it to the store through
   `FsBlobStore::ranged`, and off Linux or without the feature `host-os` it hands none.
10. **Descriptors.** A close of any descriptor of a main file or of an index drops the process's record locks on that
    file. So the handle's descriptor of the main file stands in its `Share`, which moves it to the file's entry of `INDEXES` at the
    handle's end, and that entry closes with the file's last `Share`, behind its connection. Each handle has a descriptor
    of its own, since the system reports a write error once for each. The word goes through the entry's descriptor of the
    index, which opens for writing too.

## Why the word stands in the index

The word is written ahead of the mark and cleared behind the sync, and both stand in the first 512 bytes of the index. So
no power loss leaves the mark moved, the pages absent and the word 0. A file beside the main file would need two syncs of
its directory a round, and a name that every list of a root's files knows.

The engine of the lock file, SQLite 3.54.1, names these bytes `notUsed0`, "Available for future enhancements". The word
rests on an engine that reads and writes those bytes nowhere. A change of the engine's version reads the engine's struct
`WalCkptInfo` again, where the landed case `the_engine_is_the_one_whose_pass_was_read` of the record store stops it. The
first open of a stopped store cuts the index to three bytes, and the engine then makes it anew, so the word reads 0 there.

No record's shape, no layout of a main file or a log, no stored number and no file's name changes.

## The figures

No setting sets one of them. A *deep root* is the root of the first paragraph. Each reading comes from one worker and
one volume, outside the repository, on the form that was measured ahead of this build. That form had no word, no rule of
`Durability::Full` alone and no step at a first use over the word. This build has no reading of a post, of the health
document or of a stop at these lengths yet, so no figure of this section is one of this build.

- **4,096 frames** hold 2 MiB of 512-byte pages. A pass over less is short beside its own sync.
- **1,024 frames for a further round.** With 4,096 here too, one feed left 4,084 frames to the last pass, whose sync then
  took 681 ms. With 1,024 the last pass took 43 and 48 ms.
- **Ranges of 256 KiB, 10 ms a slice.** A slice ends behind the range that passes 10 ms. The longest slice took 17 ms, and
  a round of slices over 634 MB took 15 s at 64 posts a second.
- **Slices from 128 MiB.** From 256 MiB, with the cut at 512 MiB, a stop at a log of 210 MB took 11.5 and 11.7 s, since no
  frame was copied by then. From 128 MiB a stop at 179 MB took 2.5 and 2.6 s.
- **The cut at 256 MiB** is the landed bound.

On the deep root, under a feed of 64 posts a second to the bound, the longest post of the measured form took 18 to 26 ms
and the longest read of the health document 6 ms, where the build before took 1,718 and 1,887 ms, and 1,604 and 1,761 ms.

## The forms not taken

| Form | What ruled it out |
|---|---|
| A shorter bound, so that each pass is shorter | The sync's time follows the pages that lie scattered over the main file, and their count grows with the root |
| Slices from 64 MiB | They ran inside a burst and never reached the log's end: 118 posts over 100 ms in 4 seconds, 372 ms the longest |
| Copies of 3,000 frames, each with a sync of its own | Each slice wrote the scattered index pages again: 165 slices held the loop for 31 s in all |
| The sync on a thread of its own | One sync slows the spool's appends to as much as 39.5 ms each. Paced by ranges it meets the aim, with a last pass of 0.33 to 0.43 s and a thread to join |
| A pass up to a reader's mark in place of a whole one | It skips a page that a later frame holds and counts its frame as copied, so a start behind a plain kill was refused by `index` |
| A first use over the word that syncs the main file and clears the word | A write that failed ahead of it was reported to a descriptor that is gone |

## The sentences that read anew

The landed entries keep their bytes. Each sentence is quoted whole.

| Landed sentence | What holds now |
|---|---|
| `292-a-handle-runs-every-checkpoint-itself-and-each-copies-every.md`: "So the mark moves only behind a sync of the file that covers every frame up to it." | It ends for a copy. A copy moves the mark ahead of the sync that covers it. While that sync is owed the word reads 1 and the read keeps every frame in the log. A pass with its own sync keeps the sentence. |
| The same entry, the paragraph "The bound.": "The handle runs no sync of its own for the truncation at the bound: where frames are left to copy, the engine syncs the log ahead of the copy and the file ahead of the truncation (`sqlite3.c` 69231, 69287), in both modes, so a log that a power loss puts back is the whole old log beside a file that holds every frame of it; where the mark already covers the log, the truncation rests on the sync of the pass that moved the mark, and on that mark, as "What it rests on" states; and the next commit syncs the new log's header ahead of its first frame (71080), which carries the truncation." | Where a copy stands unsynced the handle first syncs the main file, clears the word and ends the read, and the truncating statement follows. A failure of that step answers as any other engine error at the bound does. The rest of the paragraph stands. |
| The same entry: "A failed sync of the compartment's file inside the pass is such an error: the engine returns it ahead of the mark's store, so the mark stands where it stood and the log keeps every frame; a caller's progress handler that turns it into an interrupt hides it, as "The answers" above states." | It holds for a pass with its own sync. Behind a failed range or sync of a slice the mark stands past the frames of the copy, and the log keeps every frame by the read, by the held close and by the word. |
| `38-two-durability-modes.md`: "`Full` sets `synchronous=FULL` on every connection of the handle: the engine syncs the log at each commit, one log sync for each new payload, beside the header syncs of a log restart and the syncs of each checkpoint." | The handle's connection stands at `synchronous=OFF` for the statement of a copy alone, with no transaction open, and each commit runs at `FULL`. A checkpoint of a copy runs no sync, and the handle syncs the main file itself. The second connection holds the read and writes nothing. |
| The same entry: "Each connection's setting is set and read back when its compartment's file opens." | It is set and read back behind each copy too. |
| The same entry: "The promise also needs every connection that writes or checkpoints a compartment's file to run at the store's `synchronous` level: a peer that no handle holds, lazy or adopted handles of other processes, and the checkpoint at the last close of a connection that only read, since the engine checkpoints and removes the log at that close; a write or a checkpoint at a lower level can leave acknowledged rows, those of earlier puts included, in pages that no sync covers (the third delta round's C20)." | It holds for every connection but the handle's own at its copy, whose frames the read, the word and the later sync of the main file cover. Beside a copy that a kill left unsynced a peer at the store's level is not enough: the first three limits below. |
| `38-two-durability-modes.md`: "The log is the one engine file the adapter opens beside the engine, since the engine holds its locks on the database file and the shared-memory index, and closing any descriptor of a file releases every POSIX lock the process holds on it; the repair of a log's or an index's mode at open works by path, as "The engine files stand at 0600 whatever the umask" states." | `348-a-handle-s-first-use-compares-the-log-with-the-engine-s-inde.md` narrowed it to the log and a read of the index. The adapter now opens the index for reading and writing, and the main file for reading. The cost is one descriptor of the main file for each handle that prepared a copy of the compartment. It serves the handle's later rounds and stays open behind the handle's end until the file's last `Share` drops. The repair by path stands. |
| `38-the-quarantine-and-its-results.md`: "Every later put on it, into any compartment, returns `Unavailable` before any engine or filesystem call, for good, and the handle keeps the first error as its fault; `get` still answers and returns what other handles and processes put later; the detail of a quarantined put names the quarantine and the first fault." | A `get` of the compartment whose copy failed answers `Unavailable`, by rule 7. A `get` of any other compartment still answers, and the rest stands. |
| `292-a-handle-runs-every-checkpoint-itself-and-each-copies-every.md`: "From then on the quarantine holds as "The quarantine and its results" has it: every later put, into any compartment, answers `Unavailable` ahead of any engine call, `get` still answers, and `fault()` names the step." | The same, for a copy. Behind a failed pass with its own sync the sentence stands. |
| `386-a-start-drops-the-logs-cached-pages-under-a-sole-write-lease.md`: "`crates/tod-host-os` holds a module `cache` with three public functions." | `564-a-start-keeps-a-whole-store-and-tells-a-lost-pass.md` counts a fourth, `lock_index`. `sync_range` is a fifth. |
| `600-a-blob-compartment-puts-off-the-copy-of-its-log-while-arriva.md`, rule 3: "At a due reading inside the window `copy` runs no pass and answers as it answers a reading that is not due." | It holds below half. From half on, on a store of `Durability::Full`, the due pass runs whatever the note says. The pass or the copy behind the last slice of a round also runs inside the window. |
| The same entry, rule 4: "A due reading 250 ms or more behind the note, or on a handle with no note, runs the pass with the full statement, not patient, as landed. The window alone ends the hold: no length of the log, no count of frames and no count of passes put off ends it sooner." | Such a reading runs a copy over 4,096 uncopied frames or more, and else the pass with its own syncs, with the truncating statement from half on. A log's file of half the bound ends the hold, and so does the end of a round of slices. |
| The same entry, rule 5: "The truncating pass ahead of a write at `bound`, patient, whatever the note says." and "The last close, which copies the log and removes it." | Both stand behind the step of rule 5 above. |
| The same entry, rule 5: "A store of `Durability::NoSync` takes the hold as one of `Full` does; the limits below state what that puts off there." | It holds below half. From half on the hold of a `Full` store has ended, and that of a `NoSync` store stands to the bound. |
| The same entry, on the sentence of `38-a-handle-s-lock-and-its-open-compartments.md` on steady small puts: "Under notes that never leave 250 ms between two of them, a pass runs at the bound alone." | It holds for a `NoSync` store. On a `Full` store a due pass or a copy runs from half on. |
| The same entry, "The limits": "A compartment that gets no write behind the window keeps its log uncopied until its next write outside a window, the bound, the last close or a first use." | On a `Full` store a write inside the window ends that too, from half on. |
| The same entry, "The limits": "The log's file keeps its greatest length until the pass at the bound, a first use or the last close." | On a `Full` store a pass behind a commit from half on cuts it too. |
| The same entry, "The price": "It grows by about 2.3 KB for an event of 512 bytes, up to the landed bound of 256 MiB and the one transaction that crosses it: 205.5 MB for 90,000 rows on the rig." | Under the note it grows to half. Behind that the slices and the arrivals run beside each other, and the bound cuts the log where the slices do not reach its end. |
| The same entry, "The price": "One long pass copies it behind the first write outside the window (97.7 to 2,385.2 ms over 123 to 206 MB in 7 readings) or ahead of a write at the bound (235.2 to 2,642.9 ms in 5 readings)." | A copy and its slices stand in the place of the pass behind a write. The pass at the bound stands. |
| The same entry, "The limits": "The pass runs on the thread of the loop and under the handle's lock, as landed. So the one long pass holds the loop and every other call of the handle for its whole length, also where new posts arrive beside it." | The copy, each slice and the last pass run there. A put pays a copy, a slice, or the step that ends a round with what follows it. A put at the bound pays the step of rule 5 and the truncating pass. The posts and the other calls run between. |
| The same entry, "The limits": "At the bound the truncating pass holds every post beside it." | It holds where a log reaches the bound ahead of the slices' end. |
| The same entry, "The limits": "A clean stop of the service that meets an uncopied log copies it in its last close." | It does. Where a round is unfinished the close first syncs the main file, clears the word and ends the read. |
| Entry 600 on the sentence of `226-a-chunk-s-new-payloads-are-stored-by-one-batch-put.md` that names two points of a truncating checkpoint: "The two points of a truncating checkpoint stay the only two." | A third is the pass behind a commit from half on, by rule 4. |
| `263-a-handle-s-first-use-empties-a-log-that-holds-bytes.md`: "Where the index marks every frame as copied, by a peer's checkpoint, this statement copies nothing and syncs nothing (69176), and the rows rest on that peer's sync of the file, which the engine makes before it stores a copied count at the log's end; they then rest on the condition of "Two durability modes" that every connection that checkpoints the file runs at the store's level." | It holds with the word at 0. With the word set the step runs no statement, by rule 6. |
| `227-a-new-compartment-s-file-takes-512-byte-pages.md`: "Behind a commit the handle's reading runs a full pass where the log holds at least the handle's `threshold` frames of 1,024-byte pages counted in the file's own pages, rounded down, and more frames than the mark." | It runs a pass there, by entry 600's rule and by rules 1 to 4 above. |
| `482-a-start-refuses-a-store-whose-main-file-and-log-are-not-of-o.md`: "A pass raises the copied count only behind its writes of those frames' last images, and a later pass writes later images alone." | It holds for the pair as the page cache gives it, as entry 564 has it. On a sound volume a power cut in a slice leaves the count raised over images that the volume lacks, and the word then takes the count away from `index`. |
| `564-a-start-keeps-a-whole-store-and-tells-a-lost-pass.md`: "So at a page that a counted frame names, the volume's main file lacks the image that the cached one held, and the log, as the page cache gives it, holds that image in a valid frame." | It holds with the word at 0. With the word set `index` names no frame, so the step makes no cut, and the store's open makes the index anew from the whole log. |
| The same entry: "Where the volume lost a pass, the log still holds every frame, the index still counts them as copied, and `index` speaks at every start." | Where the word stands beside that count, `index` is silent and the start comes up from the log. |

## The cases

The cases of the adapter stand in `crates/tod-blob-fs/src/tests/slices.rs`. They hand the store a range function, a sync
and a clock of their own, read the word, the mark and the log's salts from the files, and wait for no time. A
second connection asks for a truncating pass at each sync of the main file, and the answer busy shows that the read
stands there.

- A long copy is synced by ranges, two a slice at 5 ms a range, and each commit between appends to the log. The sync of
  the file stands ahead of the clearing and the read's end behind it. The descriptor of the main file stands ahead of the
  copy.
- 4,095 frames run a pass with its own sync and 4,096 a copy, and 1,023 and 1,024 likewise behind a round.
- While slices are left, a put of 4,096 frames or more begins no second copy; the round's end does, under a note too.
- A copy runs at `OFF`. A shorter pass, a round's last one and the cuts at the bound and from half on run at `FULL`.
- The pass at the bound and a close each sync the main file with the word at 1, and the engine's call finds it at 0.
- Behind a put whose COMMIT is refused the close still syncs the copy and clears the word first: at that put where its
  ROLLBACK is refused too, and else at the handle's end.
- A first use over the word answers `Unavailable` and changes no byte of the main file and of the log, and in the index
  nothing but the engine's own locks and read marks. It does so beside a peer that outlived the setter, behind a failed
  range, and on a connection adopted beside an empty log. The peer's read has set the marks by then, so the case finds every
  byte of the three files as it was.
- A handle refused over the word begins no transaction. Behind the setter's sync it reads, and its close copies again.
- A held copy writes no page, behind a reader and beside a sibling of a shared cache, and a `NoSync` store makes none.
- A failure of a range, of the sync at a slice, of the sync and of the clearing at the bound, of the copy, of the level's
  restore and of its read back, and of the clearing behind a slice each quarantine, and no later sync clears the word or
  gives up the log.
- A whole copy that answers held, behind an interrupt, or busy, beside a sibling that locks the schema, ends as a failed one.
  No hook of the engine stands between the read back of the busy timeout and that of the level, so in the second row both
  fail. The function that judges a copy's answer has a table of its own, which holds a busy answer over a mark that moved
  beside a level that reads back.
- Beside older pages of the main file and a failed write that the system tells once, a read answers `Unavailable` in the
  place of an absent payload, and a put ends ahead of its COMMIT with no frame in the log. Each later read of that
  compartment is refused, and a new handle reads every payload. Both hold with a range function and with none.
- A copy that another handle makes at the first use's `BEGIN IMMEDIATE`, and leaves unsynced at its end, ends that first
  use with the refusal, no pass and a held close. The same handle stays refused, and a new one reads every payload.
- A busy first use over a word that does not read holds the close of an adopted connection too.
- A copy beside a write lock that another connection holds writes no page, leaves the mark and clears the word.
- A first use over an index that ends ahead of the word is refused, and the three files keep their bytes to the last close.
- A sync or a clearing that first fails at a close leaves the log and the word, and a second compartment of that handle
  still syncs its own copy.
- A copy that cannot be prepared gives way to the landed pass at the store's level. Among the causes is another file at the
  main file's name, at the first round and at a later one. The handle copies again behind it.
- A round that ends inside the window runs its last pass, with the truncating statement from half on. A put at the bound
  cuts the log once.
- The end of a handle leaves the record locks of a second handle in the process, behind a failed range too.

`a26_the_word_of_an_unsynced_copy_...` of `crates/tod-store-sqlite/src/tests.rs` reads both of the start's reads over laid
files at the word 0, 1 and 4,294,967,295. Six cases S20 of `crates/tod/tests/serve.rs` start the service's stores over a
copy that the store made, with the log and the index as they stood at the first range of a later put's slice. The main file
from ahead of the copy, with none, one and four of the copy's ranges laid over it, comes up with every event and payload.
So does that file with each second range alone, with the last range alone, and the whole copy beside the word.
The same files at the word 0 and a log short of the copied count are refused by `index`, and the word beside no log is not
read. `slices_run_the_host_s_call_...` of `crates/tod/src/stores.rs` runs a round through the host's call.
`crates/tod/tests/ranges.rs` records that call and its descriptor on each road that opens the stores.

Two landed cases of `crates/tod-blob-fs/src/tests.rs` change in what they lay, and every landed assertion of the two
stands. In
`a_put_inside_the_window_runs_no_pass_and_a_close_copies_its_rows` the two rows of a `Full` store double the bound, since
the hold of such a store ends at half, and the row of a `NoSync` store keeps the landed one, a byte past the log's length.
In `a_descriptor_on_a_replaced_index_stays_open_until_the_files_last_share` the file that stands in for an index takes
136 bytes of it in the place of 100, since the first use now needs a word that reads.

Three more landed cases keep their fixtures, with the bound at 1 byte: `the_pass_at_the_bound_runs_inside_the_window`,
`the_pass_at_the_bound_inside_the_window_runs_again_behind_a_peers_checkpoint` and
`a_batchs_commit_runs_one_pass_and_a_failed_pass_is_the_batchs_answer`. An earlier build of this entry moved them to 2
bytes. *The old form* of the half was `bound / 2`, which reads 0 at a bound of 1, so every put stood from half on and ran one
truncating pass more. *The new form* is `bound.div_ceil(2)`, which reads 1 there, so that reason has ended. At 256 MiB both
read 128 MiB. `each_pass_but_a_copy_runs_at_the_stores_level`, a case of this entry, read two truncating passes at a bound of
1 by the old form. It now lays the bound by the log's length: at the bound a truncating pass and a full one behind the commit,
and from half on one truncating pass.

A mutation run over the changed lines leaves three mutants, all of `sync_range` in `crates/tod-host-os/src/cache.rs`:
two put `^` for one `|` between its three flags, each a bit of its own, and are equal builds, and the third answers
`Ok(())` in the function for systems other than Linux, which a run on Linux does not build.

## The limits

- **A process outside the service,** or a second handle of this crate that is past its first use, which
  `386-a-start-drops-the-logs-cached-pages-under-a-sole-write-lease.md` lets a host have. Where it commits behind a kill in
  a slice, or is the last to close the file, it starts the log anew or removes it with no sync of the main file. A
  power loss right behind that, or a write of the main file that failed ahead of it, can lose those pages. So behind a
  start that a first use refused over the word, such a process is ended by KILL, which leaves the log.
  Two passes of a second handle of this crate count here too. One is its truncating pass at the bound, which reads no word.
  The other is the pass of a first use whose word read 0 behind `BEGIN IMMEDIATE`: another handle's copy can start
  between that step's `ROLLBACK` and the locks of its pass. Where the copy's owner then ends with no sync while the pass
  waits, the pass cuts the log.
- **A failed write that no descriptor of the handle hears of.** The question of rule 3 covers what the system reports to
  the handle's own descriptor. It covers no write that the device lost with no report, and no read of the same file by a
  second handle or a process from outside while a copy stands unsynced.
  A kernel ahead of about 5.19 could drop a page whose mapping failed at submission a few instructions ahead of the
  error's record. Nobody here read that in the kernel's source.
  One row is owed, *the question over a device whose writes fail*: a descriptor that was opened ahead of the failed write
  gets the error once, and the next call answers 0.
- **A handle that ended with the word set and no frame behind its copy,** quarantined or by a sync that failed at its
  close. Its own close leaves the log. A process from outside or a second handle that closes last then lets the log go with
  no sync of the main file, as the first limit says behind a kill.
- **A connection that was admitted beside an empty log or none, ahead of its first use.** A caller handed it over, or the
  handle opened it and its first use ended early, by a failed sync of the root or of the empty log for one. The connection
  keeps its checkpoint on close until a first use reads the word. Where another handle has since set the word and ended, by
  a kill or as in the limit above, with no frame behind its copy, and this connection closes last, its close lets
  the log go in the same way.
- **A handle that meets the word of a setter that has ended.** A handle refused at its first use keeps the index by its own
  connection, so each put and read of that compartment answers `Unavailable` until the handle ends. A handle past its
  first use makes no copy there, and each long pass runs with its own sync, until every connection has closed the file.
- A connection outside the service that writes below the store's level leaves frames that no sync of the log covers, and a
  copy syncs no log. The crate's text asks the store's level of every writer.
- Two handles that set the word in one moment from two processes can both read it as 0. A handle's later copy can then
  stand under a word that the other clears. Handles of one process take turns by the lock of `INDEXES`.
- **The clearing is not synced.** Until the system writes that page of the index back, about 35 s at its default settings,
  a power cut can leave the word at 1 beside a synced file. That start comes up, and its `index` tells no lost pass.
- An earlier build does not know the word, so behind a power cut in a slice it refuses the root by `index`. On the way back
  to such a build a start of this one alone does not clear the word. The start itself reads one payload in the compartment of
  the intake's root scope, and of triage's where the root holds one. Any other compartment's file opens at its first put or
  get. The word reads 0 behind a first use of each compartment whose log holds bytes.
  One status word of this build (`tod status`) that ended at status 0 clears an earlier build's refusal by `index` for each
  compartment that the root registers. A file of a compartment that no registration names is opened by no status word and,
  by itself, by no start, so its word stays, and an earlier build, which reads every file of the directory, still refuses
  it. The store's own compartment is one of them. A later put or get there clears its word, as the alert of a `tod pause`
  over a store that is not paused does.
- **A short index that another process holds.** On a root that lost power inside a slice a compartment's index can be
  shorter than the 136 bytes that hold the word. With no lock on it the next open makes it anew, and no frame is lost. Where
  another process holds the engine's shared lock on that index, and no other file of the compartment, the engine keeps the
  index and lengthens it with zeros (`sqlite3.c` 45532, 45836). An index of 100 to 132 bytes then holds a count and a word
  of 0.
  - With frames in the log behind the copy, a status word of any build ends at the set of the engine's synchronous level
    (`other error, code 1`). From there each build refuses the root by `index` where the volume lacks pages of the copy,
    although the log holds every frame. The way out: end that process, take that compartment's index file away and run the
    status word again. Not without that earlier end: under a plain refusal by `index` a removed index hides a pass that the
    volume lost.
  - With no frame behind the copy, the status word ends at status 0 instead, and its first use empties the log by that
    count. The pages that the volume lacks are then lost, and a whole copy is the way back. In the run the next status word
    was refused by `cover`.

  So on a root with an index of 100 to 132 bytes no word and no start is safe until that index file is taken away with no
  process on it.

  The lengths were laid by hand, beside the lock, over a main file that lacks every page of the copy. The status word of this
  build ended so, one run each:

  | Bytes of the index | With frames behind the copy | With none |
  |---|---|---|
  | 0 and 3 | status 0, every payload read | not run |
  | 96 | the refusal at the level; once the process had ended, status 0 and every payload | the same |
  | 100 and 132, and 131 with frames | the refusal at the level, then the one by `index`; with the index away, status 0 and every payload | status 0, payloads lost |
  | 135 | the refusal at the level; once the process had ended, status 0 and every payload | the refusal of a first use over the word; once the process had ended, status 0 and every payload |

  The status word of the base ended the same at 96, 100 and 132 bytes. At 135, where the word's low byte stands, it ended as
  at 132, since it knows no word. The engine itself gives the index 3 bytes or a multiple of 4,096 (`sqlite3.c` 45556,
  45836), and nothing else that writes this file gives it a length between. Whether a volume leaves one was not read.
- **The stop.** Below 128 MiB under arrivals a stop runs one whole pass with its sync, about 11 s on the deep root by the
  earlier build's figure at 105 MB. A stop inside the first slices syncs what is left at once. Where frames were committed
  behind the copy, the last close then copies them with a sync of its own, so such a stop runs two syncs of the main file.
  Their sum was not read. The stop inside 5 s is claimed for the lengths at which the measured form was read.
- A round past about 30 s meets the system's own flush of old pages, which was not read.
- The put that begins slices pays the first copy whole. How long a memory limit of the unit or the system's own limits of
  dirty pages make it was not read. The put that ends a round pays its slice, the file's sync and the next copy or the
  last pass.
- A first pass over fewer than 4,096 uncopied frames keeps its own sync on the loop, as before. So does the landed pass in
  the place of a copy that could not be prepared, over every uncopied frame.
- From half on a put beside a reader that holds the log tries the copy again, with its second connection and its two changes
  of the level. What that costs was not read.
- A process outside the service, or a second handle, whose own pass moves the mark while a copy is held back ends the
  handle by rule 7, since the mark does not say who moved it. No row is at stake there.
- **The cut from half on.** Behind it the next burst appends to a file that grows from nothing. Entry 600 read such a
  burst's write at 2.13 ms at the median, against 1.07 ms over the kept file, by one pair of runs on its rig.
- **A long burst.** On the measured form two bursts of 100 s in three held no second with a post over 100 ms, and the third
  held one, seven posts, 124 ms the longest. Where the slices never reach the log's end, the log grows to the bound. The put
  there first syncs at once what is left, and the truncating pass then copies the later frames with a second sync.
- A word that was written and does not read back stays at 1 with no handle to clear it, until every connection has closed
  the file. Until then each long pass there runs with its own sync, and a first use beside a log is refused.
- A sync or a clearing that fails at a close keeps the log and the word, and the handle's fault does not name it, as no
  failure of the engine's own last pass is named.
- No put comes to an idle compartment, so its copy stays unsynced until the next put or the close. The log keeps every
  frame until then.
- A store of `Durability::Full` whose handle has no range function, off Linux among them, runs the whole sync in one slice.
  It runs that sync ahead of the commit too, by the question of rule 3, and at a read while the copy stands unsynced.
- A start behind a kill in a round first writes the copy's dirty pages at its advice on the main file, and the first use
  then copies the log again. Issue 682 holds that wait.
- No power was cut. The state of a power cut is laid from files.

## The ruling

Ruled by the decision panel on 29 December 2026: slices from 128 MiB with the cut at 256 MiB; a mark that says that a copy
stands unsynced, as a word of the engine's index; a first use that finds the word set gives up nothing; and nothing in
this change on a reader from outside the service. That ruling asked for the sentence on the engine's version under "Why the
word stands in the index", and for the second handle in the first limit.

The panel ruled on 29 December 2026 on the form as built, and admitted it with one change: a first use beside a log that
holds bytes is refused where the word does not read, by rule 6. Admitted are:

- The three points that issue 677 names: the mark as a word of the index; what a start does where the word stands beside no
  log, and beside fewer valid frames than the index counts as copied; and a log that is let go only behind the sync and the
  clearing.
- Four differences from the measured form: the sync of the file goes through the store's own function; a failure ahead of the
  copy gives way to the landed pass; a busy error at the level's restore quarantines; and a failed handle keeps its read.
- Two readings of the issue: from half on the pass behind a round's last slice takes the truncating statement; and a handle
  that failed keeps the word and the log of the compartment whose sync failed, while its other compartments close as before.

The panel ruled on 30 December 2026 on the form as fixed behind round 1 of the review, and admitted it. A held or busy
answer of a copy is taken as nothing copied only where the index's mark says so too, by rule 2. A first use beside a log
that holds bytes is refused where the word does not read, by rule 6.

Round 2 of the review changed the form behind that ruling in three points. The panel ruled on them on 30 December 2026 and
admitted the form with one change, the place of the question: 2^43 in the place of 2^62, by the two bounds of rule 3.
Admitted are:

- The question for a failed write while a copy stands unsynced, behind the last read of a put and ahead of its commit, and
  behind each read, by rule 3.
- The `get` that is refused where the compartment's copy has failed, by rule 7.
- The second reading of the word in a first use, by rule 6.

The truncating statement of rule 4 and the quarantine behind a word that does not clear, in rule 7, are this entry's own:
issue 677 states neither. The three points of round 2 are this entry's own too.
