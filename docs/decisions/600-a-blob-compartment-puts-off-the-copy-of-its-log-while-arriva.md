# A blob compartment puts off the copy of its log while arrivals are taken
Area: Local blob store

A put or a batch that finds its compartment's log at the handle's count runs a full pass behind its commit, by
`292-a-handle-runs-every-checkpoint-itself-and-each-copies-every.md` and
`227-a-new-compartment-s-file-takes-512-byte-pages.md`. In the service that put stands on the thread of the loop, and
the writes and the sync of the compartment's file share the volume with the syncs that the spool's appends wait for.
This entry puts the pass off while the service takes arrivals. The first write into the compartment that finds the last
note 250 ms old or older runs it.

Below, a *due reading* is the landed reading behind a commit, in `copy`, whose row shows first column 0, at least the
compartment's `pass_at` frames and more frames than the mark. The *note* is the instant of the last call of `arrivals`
on a handle. The *window* is the 250 ms behind the note. The figures of this entry come from a rig of files outside the
repository, which drove the adapter alone at the durability that the service's stores admit. Each figure of the
candidates below is one run.

**The price.** While the note is under 250 ms old, a compartment's log is not copied into its main file. It grows by
about 2.3 KB for an event of 512 bytes, up to the landed bound of 256 MiB and the one transaction that crosses it: 205.5
MB for 90,000 rows on the rig. One long pass copies it behind the first write outside the window (97.7 to 2,385.2 ms
over 123 to 206 MB in 7 readings) or ahead of a write at the bound (235.2 to 2,642.9 ms in 5 readings). That first write
can be the first chunk of the next arrivals. During a run a note can be older than 250 ms at a take-in. The limits below
state both. A write into a growing log took 2.1 to 2.6 ms at the median, where a write into a log of settled length took
1.0 to 1.1. A kill inside a burst leaves the whole log to the next first use: 0.5 to 2.5 s at 150 to 250 MB, against 20
to 30 ms at 1 MB.

## The rule

1. **The note.** `FsBlobStore::arrivals` reads the handle's clock under the handle's lock and keeps that instant in the
   handle's state. The lock comes first, so a wait for another thread's pass does not age the note. It counts its calls
   in an atomic beside `puts`, which the public method `notes` reads. It returns nothing, makes no engine call and no
   file call, and does the same on a quarantined handle. No port gains an item, and no line of the kernel or of the core
   changes.
2. **The clock.** The handle holds `clock: fn() -> Instant`, `Instant::now` from every constructor, as it holds `sync`.
   The crate's unit tests plant it. The age of the note is taken saturating, so a note ahead of the clock reads as inside
   the window.
3. **The hold.** At a due reading inside the window `copy` runs no pass and answers as it answers a reading that is not
   due. The window is the constant `PUT_OFF` beside `THRESHOLD`, and no setting sets it. The clock is read behind the
   commit, and the reading itself runs inside the window as outside it. The note is the handle's, so the hold covers
   every compartment that the handle writes inside the window.
4. **The end.** A due reading 250 ms or more behind the note, or on a handle with no note, runs the pass with the full
   statement, not patient, as landed. The window alone ends the hold: no length of the log, no count of frames and no
   count of passes put off ends it sooner.
5. **What stays.** The truncating pass ahead of a write at `bound`, patient, whatever the note says. The step of a first
   use. The last close, which copies the log and removes it. Each answer, class and quarantine of an error of the reading
   and of the pass. A store of `Durability::NoSync` takes the hold as one of `Full` does; the limits below state
   what that puts off there.
6. **The caller.** `run` of `crates/tod/src/serve/run.rs` calls `arrivals` on the handle that the kernel's port writes
   through, at three places. Each place notes on its own signal, behind the puts of the step whose arrivals it notes.
   - *At the top of a pass, for a moved cursor of the worker's first source.* `run` reads that cursor's position ahead of
     each step, as it did, and keeps the last reading that answered. Where this reading is another position, a step since
     that one took arrivals in. A step behind which the loop does not read the position is noted here: one that does not
     read idle, one that is midway and one with a full page of a held source.
   - *Directly behind the step, for a held source's take-in that consumed a delivery.* `Stepper::step` keeps whether the
     answer of the take-in that it already makes counts a delivery, stored or repeated. A page of repeats counts, since it
     moves the cursor and stores nothing. What the top of the pass noted does not bear on this note.
   - *Behind an idle step, ahead of the wait, where the first source's cursor moved and the step made no held note.* The
     reading is the one that the loop made there before to judge whether deliveries stand behind the page. It becomes the
     last reading that answered, so the pass behind the wait does not note the same move again.

   So a pass whose top notes a move of the first source and whose step takes a held source's delivery in makes two notes,
   the second behind that delivery's puts. An idle step that takes both sources in makes one, since its two notes would
   carry nearly the same instant. One move of the first source's cursor gives one note at most. The first reading of a
   position, an unchanged position and a failed reading make no note. No store is read more often than before: the
   position is read once at the top of a pass, and once behind an idle step that is not midway and has no full page of a
   held source.

   The draft of this entry held this sentence here: "Where the top of a pass made a note, the held take-in of that pass
   makes none, and where the held take-in made one, the reading behind the same idle step makes none." Its second half
   stands. Its first half is replaced, by the lead's ruling of 28 December 2026: behind a step of 250 ms or more it left
   the held source's next put with an old note, so a due pass ran inside the burst, and whether it did hung on a delivery
   of the other source one step earlier.

   The puts of the step that first takes a burst in stand outside this burst's window. Each source has its own page of 64
   arrivals. The worker's first source gives one chunk where a seeking pass claims a task right behind it, and otherwise
   up to its page. A held source gives up to its page whether or not the pass claims. So one step of a configured service
   can put up to 128 arrivals ahead of its own note. A full backlog of a page goes in as chunks of 30, 30 and 4, and short
   reads make more chunks. A note of earlier arrivals can still hold these puts.

**The two sources.** The worker's first source is `intake` on an unconfigured service and `triage` on a configured one,
whose held source is `intake`. So an arrival under each source of a service is noted, also where one pass notes both. No
run writes into the compartment of `intake` on a configured service, so a put-off copy there lands behind the next
arrival's first chunk.

**During a run** the worker takes the arrivals of its first source in once in 1,000 ms of the store's clock at most. The
note of that take-in stands ahead of the wait and not at the wake. The age of the handle's last note at the reading behind
a commit decides. So where the store's clock and the steady clock run alike, that step took under 750 ms and no later note
was made, the note is older than 250 ms at the next take-in of the first source, and a pass that this take-in's commit
finds due runs as landed. On an unconfigured service no other source makes a later note.

On a configured service each step takes `intake` in ahead of the worker's pass, with no such spacing, and a delivery that it
consumes, stored or repeated, makes its note behind the step. The note is the handle's, so while it is under 250 ms old it
puts off the next due pass in the compartment of `triage` as in that of `intake`.

**How late a note can stand.** The note of either source stands behind the whole step that took its arrivals in, and its
age counts from there. The held source's note is younger than its arrivals by the length of its step, up to 45 s behind a
relayed provider call, whose deadline is 45,000 ms, and no wait stands behind such a step. The first source's note is
younger than its arrivals in the same way. During a run its take-ins stand 1,000 ms apart or more, so that delay reaches
its next take-in behind a step of 750 ms or more. A due reading under 250 ms behind the last note is put off, however long
ago the noted arrivals came. So arrivals seconds apart can put off a due pass where such steps follow each other. The cost
is a longer uncopied log under the same bound, and the truncating pass at the bound ends it. A due reading 250 ms or more
behind the last note, as behind an idle wait of that length, runs its pass.

## The sentences of issue 600 that these places widen

Both stand in item 6 of the issue's scope and are for the decision panel to judge with the form as built.

| Sentence of the issue | What holds now |
|---|---|
| "It keeps the last reading that answered a position, and where the reading ahead of this step is another position, it calls `arrivals` on `faults.blobs`, the adapter's handle that the kernel's port writes through, ahead of the step." | It does so for a step behind which the loop does not read the position: one that does not read idle, is midway or has a full page of a held source. The take-in of a held source is noted directly behind its own step, whatever the top of that pass noted, and a move of the first source's cursor under any other step is noted behind that step, ahead of any wait, by the held take-in's note where the step made one. |
| "The first pass and a failed reading call nothing." | The first reading of a position and a failed reading call nothing. The first pass makes a note where its own step takes a held source's delivery in, or where the loop reads the position behind that step and it differs from the first reading. |

The last sentence of that item is "The call is one pass late, so a burst's first chunk is not covered." A move of the first
source's cursor is still noted one pass late where the loop does not read the position behind the step, and later where a
reading fails. The first chunk is not covered, and it is no bound: rule 6 states by source what one step leaves uncovered.
The count of notes is a point for the panel too: one pass can make two, one for each source.

## The sentences that read anew

The landed entries keep their bytes. Each sentence is quoted whole.

| Landed sentence | What holds now |
|---|---|
| `292-a-handle-runs-every-checkpoint-itself-and-each-copies-every.md`: "Where that reading is one row with first column 0, at least `threshold` frames and more frames than the mark, the handle runs the function with the full statement, not patient." | It does so where the handle holds no note or the note is 250 ms old or older. Inside the window it runs no pass, and the put answers `Ok`. |
| The same entry, under "What changes for a caller": "Behind a commit whose byte gate opens and whose reading shows at least 1,000 frames in total and at least one frame above the mark, which can be one put that writes after the commit that reaches 1,000 frames, the handle's own pass holds the checkpoint lock and the write lock while it copies, and where a peer reads behind the log's end or writes, its lock stops that pass before its first page write." | Inside the window such a commit is followed by the reading alone, which takes neither lock where the index's header reads consistent; where it does not, the reading takes the write lock. The first due reading behind the window runs the pass, over every frame that the window left. |
| The same entry, its row for `38-a-handle-s-lock-and-its-open-compartments.md`: "The threshold is the handle's own, 1,000 frames, and the handle's pass runs where the engine's did, behind the put's commit, or one put that writes later, a put that samples the length after the crossing." | Inside the window the pass waits for the first due reading behind it. |
| The next sentence of that row: "A reader behind the log's end holds the whole pass back, where it made the engine's stop short; the log's file then grows to the bound and one transaction's frames for each handle that writes, and at the bound a whole truncating pass empties it, while a held-back one refuses the put." | It stands. Inside the window the log's file grows so with no reader too. |
| The same entry, under "The costs": "Behind its commit, below the bound and with the set-up and the restore passing, it runs one statement more past the gate, the reading, and four where the reading calls for a pass: the reading, two reads of `PRAGMA busy_timeout` and the checkpoint statement; the restore of the timeout is a call of the binding." | Where the reading calls for a pass inside the window, the put runs the one statement, the reading. |
| The same entry, under "The costs": "Beside a reader whose snapshot ends above the mark, each such put past the threshold runs a pass that builds its page index over the uncopied log and syncs the log before the interrupt is seen, and copies nothing; that work grows with the uncopied log up to the bound, and a peer inside a write transaction holds such a pass back in the same way." and "Beside a reader above the mark this holds on each such put, since the held-back pass runs again." | Inside the window such a put below the bound runs the reading alone, and one at the bound runs the truncating pass ahead of its write as well. Outside the window both sentences stand. |
| The same entry, "Behind a put's commit": "Whole or held back, the put answers `Ok`; a held-back pass runs again behind the next commit whose reading shows the same." | A held-back pass runs again behind the next such commit outside the window. |
| `227-a-new-compartment-s-file-takes-512-byte-pages.md`: "Behind a commit the handle's reading runs a full pass where the log holds at least the handle's `threshold` frames of 1,024-byte pages counted in the file's own pages, rounded down, and more frames than the mark." | It does so where the handle holds no note or the note is 250 ms old or older. The count stands. |
| The same entry: "It is no cap. A transaction larger than the threshold writes all its frames into the log before the pass, and a reader's snapshot holds a pass back as that entry states, so the log can grow past the count." | The log grows past the count inside the window too, up to the bound of 256 MiB and one transaction. |
| The same entry, its row for `38-a-handle-s-lock-and-its-open-compartments.md`: "A commit that leaves the log at the handle's count for the file's page size or more, 2,000 frames at 512 bytes; with steady small puts a pass runs about once for each MiB of pages written, at 512-byte pages as at 1,024." | With steady small puts and no note inside the last 250 ms a pass runs about once for each MiB of pages written. Under notes that never leave 250 ms between two of them, a pass runs at the bound alone. |
| The same entry, its row for `263-a-handle-s-first-use-empties-a-log-that-holds-bytes.md`: "Behind the store's own handles, whose pass is due at 1,024,000 bytes of pages, a log the step finds holds about 1 MiB of page images at every page size: 2,000 frames at 512 bytes, 1,000 at 1,024 and 250 at 4,096." | Behind a kill inside a burst, or behind one with no write into the compartment since, a log the step finds holds every frame since the last whole pass, up to 256 MiB and one transaction. |
| The same entry, its two rows for `226-a-chunk-s-new-payloads-are-stored-by-one-batch-put.md`: "Join those that wait in the log under the handle's count for the file's page size, 2,000 frames at 512 bytes and 1,000 at 1,024." and "Where that reading shows at least the handle's count for the file's page size, 2,000 frames at 512 bytes, and more frames than the mark, it runs one full pass." | They hold outside the window. Inside it a batch's frames join every frame since the last whole pass, and no full pass runs behind the batch's commit. The truncating pass ahead of a write at the bound stands. |
| The same entry: "On a file of pages larger than 1,024 bytes, the held-back pass of that entry's costs, with its build of the index and, where the reader leaves frames above the mark, its sync of the log, runs behind each writing put whose gate opens below the bound from the smaller count on, 250 frames at 4,096 bytes, where it ran from 1,000." | It runs so outside the window. |
| The same entry: "On a file of pages larger than 1,024 bytes, with steady small puts and passes that no reader holds back, a pass with its sync of the log and of the file is now due about once for each 1 MiB of pages written where it was due at 1,000 frames: about four times as often at 4,096 bytes." | A pass is due as often. Inside the window a due pass does not run. |
| The same entry: "A transaction that already crosses 1,000 frames runs one pass at either count." | It does so where the handle holds no note or the note is 250 ms old or older. Inside the window the reading alone follows its commit. |
| The same entry: "The handle's pass runs on an adopted connection at the size rule of that file's page size, as it ran at 1,000 frames before." | It runs so where the handle holds no note or the note is 250 ms old or older. The note is the handle's, so inside the window the handle's own pass is put off on an adopted connection too. The automatic checkpoint of such a connection, or a peer's, can still copy the log there. |
| `226-a-chunk-s-new-payloads-are-stored-by-one-batch-put.md`: "Read with these: the open log grows to the frames of its largest batch and can pass them, since a batch's frames join those that wait in the log under the handle's threshold of 1,000 frames and a peer's read or write can hold back the handle's pass and the log's restart; the store leaves `journal_size_limit` at the engine's default and runs a truncating checkpoint at two points alone, a first use under `Full` that finds bytes in the log and a put or a batch that writes beside a log of 256 MiB or more, so in the engine's normal reuse the log keeps its greatest length, which later commits overwrite from its start after a restart, until one of those passes is whole or the compartment's last connection closes, and a truncating checkpoint that any connection completes, or a `journal_size_limit` that a peer or an adopted connection sets, can cut it sooner." | What the log grows to widens: inside the window a batch's frames join every frame since the last whole pass, up to the bound of 256 MiB, and one transaction can pass the bound. The two points of a truncating checkpoint stay the only two. The log keeps its greatest length as that sentence has it, and that length can now be the bound's. |
| The same entry: "Behind a batch's commit the handle runs its own pass by the rule of "A handle runs every checkpoint itself, and each copies every frame or none", once for the batch and through `copy`, the function that a put's commit calls: where the log's length read ahead of the write and the summed length of the payloads that the first probes found unstored reach 536,000 bytes, the handle reads the log's frame count and the mark, and where that reading shows at least 1,000 frames and more frames than the mark it runs one full pass." | It runs that pass where the handle holds no note or the note is 250 ms old or older. The gate and the reading stand. |

These stand. Entry 292: "`threshold` and `bound` are fixed figures, and no setting sets either."

## The candidates weighed

The rig's burst is a batch of 3 rows of 512 bytes every 3.3 ms for 100 s, each with a note. Behind it stand single rows at
the same rate with no note, and then one note a second.

- **A rule inside the adapter, with no caller:** no pass while the last write is under 250 ms old. It holds the burst
  alike. It turned 12 landed cases of the crate red. It copied nothing through 15,000 writes with no arrival, while the log
  grew from 205.5 to 251.4 MB, and ran the whole copy, 1,729.3 ms, behind the next arrival's write. The built
  form's copy can stand behind such a write too, as the limits state.
- **An item of the port:** about 12 production lines in three crates. At `d77b4455597a` 43 places
  implement the trait, and each wrapper must pass the item on. Not built.
- **Another window.** At 100 ms a stalled writer let 1 pass through in a burst and 3 in a steady feed, up to 5,107.9 ms.
  At 1 s, one arrival a second put off 5,681 of 5,690 due readings while the work went on. At 250 ms no pass ran inside
  10 bursts.
- **An end in time,** a pass at the latest 5 s behind the first one put off: 17 passes inside the burst, 93.4 ms at the
  median and 2,020.9 ms at the longest.
- **A truncating statement at the end of a put-off.** Not built. It left 1.1 MB where the full pass keeps 123 to 206 MB, at
  a like pass time: 114.1 ms against 97.7 and 101.6 ms, alone on the volume. A second burst's write behind it took 2.13 ms
  at the median, where it took 1.07 ms over the kept file, by one pair of runs. The limits below hold what the kept file
  costs.

## The cases

The adapter's ten stand in `tests::put_off` of `crates/tod-blob-fs/src/tests.rs`: a put and a batch inside the window,
the window's end and a later note, a due put below the bound that the note behind a long step holds and the note ahead of
that step alone lets through, the pass at the bound with the reading behind its put, two compartments under one
note, a first use inside the window, a batch whose own commit moves the clock to the window's end, a failed reading inside
the window, the note's reading under the handle's lock, and the clock that the constructor sets. Each but the last plants
the clock. The loop's three cases stand in `crates/tod/tests/serve.rs`: one reads `notes()` behind one delivery, one reads
it at each put and finds the note ahead of the next step's put, and one reads it at each wait of a run whose peer asks
nothing and finds the note ahead of the wait and no further one behind the wake. The case of a configured service stands
in `crates/tod/tests/start/deliveries.rs` under the feature `agent`. It
reads the notes of seven feeds. Five make one note: a delivery under `intake` alone, one under `triage` alone, a repeat
under `intake`, a full page of one delivery and its repeats under `intake`, and an idle step that takes both sources in.
Two make two notes, one for each source: a step that takes `intake` in and claims a task of `triage`, and a take-in of
`intake` in the pass whose top notes a move of `triage`, where the case first finds its late delivery sent. The unit case
of `moved` stands in `run.rs`. No case sleeps or bounds a time.

No case lays a kill's image. The landed cases of the first use hold a log of uncopied frames, and the case of a first use
inside the window opens a new handle on a sound log that a peer's connection keeps. The first use does not change.

## The limits

- Up to 256 MiB of log and one transaction hold answered puts that no main file holds, where steady small puts with no
  reader left about 1 MiB. The figure is that of one writing handle that can read the log's length. A first use behind a
  kill writes again the frames that the recovery admits.
- Under `Durability::NoSync` the engine syncs at a checkpoint and where the log starts or restarts, and the hold puts off
  the handle's own checkpoint. So a crash of the operating system or a power cut can drop answered puts of that same
  span. The pass at the bound, another connection's checkpoint or the last close can end it sooner. A kill of the process
  drops none of them, and under `Durability::Full` each commit syncs the log. The service opens `Full` stores alone.
- A compartment that gets no write behind the window keeps its log uncopied until its next write outside a window, the
  bound, the last close or a first use. A pause alone starts no copy. Where the worker is level with the feed and nothing
  else writes into the compartment, that next write can be the first chunk of the next arrivals. The whole copy then runs
  behind that chunk, on the thread of the loop and beside the posts of that feed. No row of this entry reads a post there.
  This entry adds that row to the ones that issue 600's box 8 lists, read outside the lane on the base and on the head: a
  worker level with the feed, no gap of 250 ms while the log grows, a pause above 250 ms with no backlog and no other write
  into the compartment, then the posts again, each post timed from its intended time, with the length of the pass behind the
  first chunk. It is owed on an unconfigured service and on one configured for the agent, there through the service's loop
  with the posts under `intake` and a run of `triage` on. The log stays under the bound in both. Until it is read, the
  effect on a post's time is not measured on either form.
- **The commits of the owed rows.** Each row of boxes 7 and 8 names the two commits that it was read on. A row of the landing
  form is read on the head behind its forward step and on the default branch's commit that this head holds. There the start
  of box 7 holds the reads of issues #588 and #598 and the read back of #608, and both sides of box 8 hold the turn at the
  spool's gate as issue #590 landed it. A row read on an earlier pair is a preview of that form. Box 8 lets the decision
  panel rule on the form without the rows.
- While a run is on, the hold ends by the age of the last note and not at each take-in, as the paragraph "During a run"
  states. With no later note a due pass at the next take-in of the first source runs as landed. A note of the held source
  can put it off, and so can a note of either source that stands late behind a long step.
- Each compartment that the handle writes inside a window can hold a log up to the bound and one transaction. The service
  writes the compartment of `intake`, on a configured service that of `triage` too, and a pause puts one text into the
  store's own.
- This entry does not promise that every put of a burst is held. A stall of 250 ms between a note and the write behind it
  lets a pass through.
- Where the reading behind an idle step fails, the next reading that answers makes the note, which can stand behind a wait
  of up to 5 s. Where the take-in of a held source fails ahead of a chunk that it knows committed, its puts make no note.
- The first take-in over an empty spool moves the first source's cursor to the spool's base, which makes one note with no
  arrival behind it.
- The log's file keeps its greatest length until the pass at the bound, a first use or the last close. A start behind a
  kill reads it whole from the volume, as the set-up reads each log it finds; the rig did not read that. The adapter's
  first use over a kept file of 150 and 250 MB took 24 and 26 ms from the cache and 238 and 135 ms from the volume,
  against 15 and 42 ms at 1 MB, with neither of the reads that issues #588 and #598 ask for. On the rig a read of every
  frame behind the admitted count took 46 to 127 ms and 451 to 1,033 ms more, one reading each.
- The set-up drops the cached pages of a compartment's file and of its log ahead of the open. So the first use behind a
  kill copies into a cold file, where a write of one 512-byte page first reads its block of 4,096 bytes. The hash index
  scatters its pages over the whole file, so the blocks that one copy touches grow in number with the main file. Issue #608
  reads back such blocks of the files that qualify, ahead of the stores' open, and does not promise that the copy finds each
  one cached. This entry holds no time of a first use over a long-served root.
- A recovery ends at the first frame that fails its checks and drops the frames behind it, as before. In a tree without the
  reads of issues #588 and #598, as at the commit that adds this entry, the first use then empties the log and serves the
  root with no line, and what it can cut holds up to 256 MiB of log and one transaction of answered puts. With them the
  first use of a `Full` store refuses a log where a later commit's mark stands behind the failing frame (#588) or where the
  log's first block does not stand as written (#598). A damaged frame of the last put still reads as a torn end. Neither
  repairs a log, so the same fault then leaves that span behind a refused start. A store of `Durability::NoSync` runs no
  first use.
- **The order of landing.** This entry lands after issues #588, #598 and #608, by the lead's ruling of 28 December 2026,
  since the hold raises what one damaged frame can drop. This entry promises no repair, and it does not promise that every
  damage is detected.
- A copy needs room in the main file for the pages that the log adds, up to the log's own length. On a volume with no such
  room the pass behind a commit quarantines the handle, and a first use refuses the start. The log keeps the rows.
- Read on the rig: a `get` through a log of 190 MB took 9 to 10 microseconds at the median against 3 at 1 MB, and the
  engine's index held 2.9 MB. A clean last close took 153.4 ms at 150 MB and 229.4 ms at 250 MB against 21.8 ms, and left
  no log. Behind a kill at 150 and 250 MB every answered put read back in 24 of 24 opens.
- The pass runs on the thread of the loop and under the handle's lock, as landed. So the one long pass holds the loop and
  every other call of the handle for its whole length, also where new posts arrive beside it.
- Untested: a post's time on the built form, beside the long pass above all; a power cut; a second volume; a row of
  another size.

No part of this entry: a bound on the loop's turn at the spool's gate, the passes of the spool and of the record store, a
setting for the window, and a pass with no write behind it.
