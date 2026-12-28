# A start keeps a whole store and tells a lost pass
Area: Service

This entry corrects "A start drops the logs' cached pages under a sole write lease"
(`386-a-start-drops-the-logs-cached-pages-under-a-sole-write-lease.md`), "A start refuses a store whose main file and
log are not of one life" (`482-a-start-refuses-a-store-whose-main-file-and-log-are-not-of-o.md`), "A start refuses a
record store whose log and main file hold rows of two lives"
(`493-a-start-refuses-a-record-store-whose-log-and-main-file-hold.md`) and one sentence of "Every start calls the
connections writer, outside the build of data"
(`223-every-start-calls-the-connections-writer-outside-the-build-o.md`). "The sentences of landed files" quotes each
sentence that it ends or widens. The four files keep their bytes, and the rest of each stands.

The words are entry 482's. *The step* is `stores::drop_logs`. *A held store* is one whose main file and log the step
has leased. *A lost pass* is a pass whose writes to the main file the volume reported as done and lost, so that the page
cache holds the one whole copy of those pages. *The cached pair* is the pair as the page cache gives it. *A log that
moved* is a held log whose bytes changed between the step's two digests of it. *A log held* where the two digests agree:
the bytes that the page cache gave did not change between them. That says nothing on what the volume holds of a page that
stayed in the cache; see "The advice" under "Limits".

## The reason

On a volume that reports a lost write as done, the step of entry 386 dropped the log's cached pages alone. The reads
then judged a cached main file beside the volume's log: starts were refused, and earlier events were damaged (#529). A
step that also drops the main file's cached pages, with no read ahead of it, refuses a store that lacks nothing. Where
the volume lost a pass, the log still holds every frame, the index still counts them as copied, and `index` speaks at
every start.

The states, measured outside the repository on a device that reports writes as done and loses them:

| State | A step that drops both files' pages, with no read and no cut | The step of entry 386 |
|---|---|---|
| 1. The last events' writes lost, the kill behind them | up in 6 of 6, every earlier event whole | refused in 3 of 3; 10 of 30 earlier events damaged |
| 2. A lost pass, the kill ahead of the next commit | refused at every start in 12 of 12, the volume lacking 0 of 7,555 events; up in 12 of 12 with the index files taken away | up in 20 of 20, 0 lost at once and later |
| 3. A lost pass, the kill behind the next commit, so that the log has started anew | refused by `tail` in 10 of 10; 1,167 of 6,305 earlier events absent from the volume | up healthy in 10 of 10; behind a new mount 339 of 6,377 earlier events damaged, with no line |

## The step

1. **The leases,** as entry 386 has them, over every store whose log holds bytes or whose log's length does not read. A
   `sole` that answers `Ok(None)`, or no held store, proves nothing: the step makes no read, no advice and no cut.
2. **The digests.** The step takes a digest of each held log through the leased descriptor. It is the standard
   library's `DefaultHasher` over the log's bytes, read by offset in pieces of 1 MiB. A failed read ends the step with
   `Error::Log`, as a failed advice does.
3. **The first read.** `tod_store_sqlite::read_held` judges each held store by the four reads of entries 482 and 493,
   ahead of the first advice. The first word ends the step with `Error::Told`, which holds the main file and the word.
   The step has then made no advice and no cut. A read that could not judge a pair ends nothing, and the step notes it for
   that store.
4. **Store by store,** in the list's order: the read back of the store's two leases, the advice on the main file, the
   advice on the log, and the read again through the same descriptors. Where either lease is no write lease at that read
   back, the step ends with `Error::Held`, with no advice for that store and its index as it was. Where the read behind
   the advices answers `index`, the step takes the log's digest again.
   - *Equal, so the log held.* Where the first read judged the pair silent, the step has seen a lost pass. It reads the
     store's two leases back once more, and where either is no write lease it ends with `Error::Held` and cuts nothing.
     Where the read behind the advices answered `HeldRead::ShortIndex`, the step ends with `Error::Told` and the word
     `index` and cuts nothing.
     Else it takes the engine's lock on the store's index without waiting and cuts the index to three bytes, and where the
     lock is refused it ends with `Error::Uncut` and cuts nothing. Where the first read could not judge the pair, the step
     makes no read back ahead of a cut and no cut, and `read_pairs` answers for that store behind the step.
   - *Unequal, so the log moved.* The step ends with `Error::Moved`, which holds the main file, with no read back behind
     the advices and no cut.

   At any other word, and at none, the step goes on to the next store, whatever the log did: see "A log one generation
   back" under "Limits".
5. **The read back** of every lease, and the release, as entry 386 has them.

**The rule of the cut.** The step cuts at the word `index` behind its own drop, over a log whose bytes held and whose
valid frames are at least as many as the index that gave the word counts as admitted, in a store whose first read judged
the pair silent, under both leases read back, and nowhere else. The cut sets the length of the
regular file at the name `-shm` to three bytes. An
index that is absent, is no regular file, has more than one link or holds at most three bytes is left. The cut opens the
name with the flags of the reads, `tod_store_sqlite::READ_FLAGS`, which on Linux follow no link in the last part of the
path and wait at no pipe. It writes only where the opened file has the device and the inode of the entry that it looked at,
and it reads kind, link count and length again from the opened file, by the same rule. So a link, a pipe or another file
that takes the name behind the look ends the step with `Error::Uncut`. That look at the opened file is a snapshot too: a
hard link added to the file behind it goes unseen. On a Linux architecture for which the constant holds no flags the
step cuts nothing and ends with `Error::Uncut`. Ahead of the resize it takes the engine's lock on the opened file: see
"The cut" and "What the lock gives" below. A failed cut, a refused lock among them, ends the step with `Error::Uncut`,
which holds the main file.

**The read.** `read_held` takes the open descriptors of a main file and its log with the main file's path. It opens
neither file again and finds the index by name. `None` means the pair could not be judged. `Some(HeldRead::Silent)`
means a judged pair with no mismatch. `HeldRead::Mismatch` carries the diagnostic word. `HeldRead::ShortIndex`
also reports `index`, but the same header shows that its frame counts cannot justify a cut. Both reads hand their
descriptors to one private function, `read_files`, and `read_pair` keeps its answer for every pair. `HostFns` gains no
member: `HostFns::drop_logs` hands two functions to the step by name, the adapter's `read_held` and the host's
`tod_host_os::cache::lock_index`. In a build without the feature `host-os` the second answers `Unsupported`; there `sole`
of `HostFns::system()` proves nothing, so the step reaches no cut.

`read_held` answers `None` where it could not judge the pair: a clone, a read of the metadata, an open of the index or a
read of a page failed, an entry other than a regular file has the index's name, or the main file's page size or the log
gives no walk. When the four reads are silent and the index counts any copied frames, a judged pair requires
`copied <= admitted <= valid committed frames`. If that comparison fails, `read_held` answers `None` and `read_pair` stays silent.
When the second read finds an index mismatch, it checks the counts of the header that produced the mismatch. A changed
digest still reports a moved WAL first; a short WAL with an unchanged digest refuses by `index` instead of authorizing a cut.
A pair with no index, a short index or an index of other salts has a count of 0 and is judged. The
check shows lost frames only as of the index that stands, which the engine never syncs, so a log that passes it can lack
frames all the same. A pair whose rows the fourth read does not know, such as the spool's and a compartment's, and a pair
past that read's budget count as judged, since `cover`, `index` and `tail` were silent over them.

**The order of a start** stays the landed one on both roads: the step, `HostFns::read_pairs`, the open. Where the step
cut, `index` finds no count in `read_pairs`, and the store's own open makes the index anew from the log.

**How the first word reaches the refusal.** The step returns the word instead of leaving it to `read_pairs`. Between two
reads of one pair the kernel can drop clean pages, so the later read could judge other bytes and be silent. `setup::judge`
and `setup::judge_as_found` carry `Told`, `Moved` and `Uncut` as they carry `Held`, with the main file as the entry and
`setup::reason` for the reason. `leased` of `crates/tod/src/main.rs` carries `Moved` and `Uncut` as it carries `Held`, and
turns `Told` into the refusal that it makes of an answer of `read_pairs`, so a word prints one line for either.

## The refusals' texts

`stores::Error::Told` prints the text by the read's word, and `HostFns::read_pairs` takes its text from there. Each opens
`the main file and its log are not of one life (<read>)`. `cover` and `rows` keep the landed text,
`; lay the whole directory of one copy`. The two others go on:

- `index`: `: a page that the index counts as copied does not stand in the main file as its frame in the log holds it; the volume lost writes, or the files were put back from copies of two ages; lay the whole directory of one copy`
- `tail`: `: the main file does not hold the pages that the last whole pass of this log wrote, and events handled ahead of that pass may be absent from this volume; the volume lost writes, or the files were put back from copies of two ages; lay the whole directory of one copy`

**The cause that `index` names.** The ticket's text says `the volume lost writes of the main file`. The read also answers
`index` where the log lost frames beside a whole main file, as the cases S17 lay it, so the text names neither file as the
one that lost writes.

A log that moved has a text of its own, whole:

    the log of <main> does not stand on the volume as this start first read it; the volume lost writes, and events handled behind them may be absent from this volume; lay the whole directory of one copy

A failed cut prints `the cut of the index of <main>: <kind>` and names no act. The kind of a refused lock on Linux prints
`operation would block`.

**The act by hand left every text.** The ticket's Scope item 4 words another text for `index`, and an earlier form of this
entry held it: under two conditions the operator takes the store's `-shm` file away and starts again. The conditions were
that no hand had put the files back and that no earlier refusal had told a log that moved. By the decision panel's ruling
on finding C1 of the change's first review round the act left every text of the program and of the runbook, and the text
above replaces the ticket's. Whichever read prints it, it sends the operator to the whole directory of one copy.

The reason is that the two conditions do not show that the log is whole. One run of the step compares the log with itself
by its two digests, and nothing else does. So both conditions hold over a log that lost frames where the files' pages had
left the cache ahead of the first read, as behind a restart of the host or a new mount; where a word meets the pair in
`read_pairs` alone; and where an earlier start or word was killed, or ended with `Error::Log`, between the advice on the
log and the second digest. A killed start leaves no line. With the index away the engine replays the frames that are left
over newer pages. Of 72 such layings on the rig of files 6 came up healthy with pages of two ages and 24 as a whole older
store with no line. "A log that moved" under "Limits" holds the other counts.

**What a read can show of the log.** The ticket's Scope item 9, and this entry in that earlier form, said that no read can
tell whether the log is whole. That sentence is taken back. The index's header holds the count of frames that the engine
admitted, at bytes 16 to 19. A valid run of frames shorter than that count shows lost frames. A run at least that long
shows the log whole only as of that index, which the engine never syncs, so the index can itself be old. For an index
with a positive copied count at bytes 96 to 99, `read_held` requires the copied count to be at most the admitted count
and the admitted count to be at most the number of valid committed frames before a silent read can authorize a cut.
It obtains both counts from the same index read. With no copied frame there is no page on which `index` can report a mismatch.

**What the text gives up and what the step keeps.** A store in state 2 whose files are read cold needs a whole copy, as
with the step of entry 386, although its log holds every frame. The warm start over state 2 comes up by the step's own
cut.

**The procedure follows the text.** In `docs/runbook/a-start-refused-by-the-word-rows.md` a line with `index` takes steps
1, 3, 6 and 7, whatever file it names, as a line with `cover` or `tail` does: the stop of the unit, the read of the
holders and the copy aside, the laying of one whole copy, and the checked start. `docs/runbook/README.md` lists the file
so. In `docs/runbook/the-replacement-word.md` the row that quotes the text of `rows` holds for `index` and `tail` too. No
page names an act by hand on a `-shm` file.

## Why the step refuses no sound pair, takes no laying at its read and cuts soundly

- **The first read** is the landed read over bytes that no advice has touched. For a laying these are the bytes that the
  step of entry 386 left to the reads, so the word is the same. For a sound pair they are what one life left, so the
  argument of entry 482 stands. A pair in which the kernel dropped a page that the volume lacks is no such pair: see
  "Limits".
- **Over a log that moved** `index` does not tell which file is behind: the log can lack frames that the main file holds,
  or the main file can lack a pass. So where `index` speaks over a log that moved, the step cuts nothing and refuses.
- **Over a log that held,** in a store whose first read judged the pair, that read judged the log that the first digest
  read, and it was silent. Between that
  silence and the word `index` the advice on the main file alone stands. So at a page that a counted frame names, the
  volume's main file lacks the image that the cached one held, and the log, as the page cache gives it, holds that image in
  a valid frame. Pages that only an earlier lost pass wrote are no part of this judgment: see "Limits". Nor is a page of
  the log that stayed in the cache behind its advice. The admitted count also checks the log suffix that a partial pass
  has not copied.
- **The cut** takes the index from no connection that stood when the step read the store's leases back. Every engine
  connection holds a descriptor of the main file from its open to its close, and the write lease read there proves that
  no other descriptor of the main file stood. A process that stalls behind that read back, past the time in which the
  kernel breaks a lease, lets another program open the store. So the cut has a lock of its own. Ahead of the resize the
  step asks, without waiting, for an exclusive record lock on byte 128 of the opened index, on which each process that
  has the index attached through the engine holds a shared one. The descriptor that sets the length holds the lock until
  the resize has returned, and its close inside the call releases it, ahead of the store's own open. Where the lock is
  refused or its call fails, the step ends with `Error::Uncut` and the index keeps its bytes. The engine's own first open
  of a store cuts the same file to the same length, makes the index anew from the log's valid frames, and the store's
  open then copies each of those frames again.
- **What the lock gives.** It excludes other processes that use the engine's shared-memory protocol, at the resize, and
  nothing else. It excludes no attachment inside the caller's own process: record locks of one process do not conflict,
  and a close of any descriptor of the file drops that process's locks on it. So the rule stays that the caller holds no
  connection of its own at the cut. A process that maps the file without that lock is outside the guarantee.

## The layings that the cut takes

A hand can put an older main file back behind a cut and ahead of the store's next engine open. `index` has no count then.
In a store whose volume lost a pass, such a hand is taken in every clause that `index` tells of the landed cases A2, A4,
A9, A10, A13, A18 and A19, which are 18 clauses, and is told by `tail` in A15.

## Limits

The counts are of two outside measurements: *the device*, as above, and *a rig of files*, which lays the volume's bytes
over copies of a store's files.

- **State 3.** The step drops the one whole copy of the lost pass and then refuses: a loss told at once over a smaller loss
  that nothing tells. On the rig of files 503 and 684 of 1,140 earlier events were held behind the refusal. The device's
  figures stand in the table above.
- **The switch.** The step keeps a main file's cached pages where the store's log holds no byte, and drops them where the
  log holds one and the first read gives no word. Both are limits.
- **Shapes that no read tells,** read from the code and not measured, but where a count is named. A log that a lost
  truncating pass emptied is passed by, and the loss comes at a later mount: on the device up in 9 of 9, then 245 of
  5,539 events lost, with each run healthy. Four shapes leave `tail` no frame: a lost pass that a later pass covered
  whole (on the rig of files 1,314 of 1,770 events held); one that a later pass covered and lost too, where the step
  cuts; a lost truncating pass with a commit behind it; and a generation before of one transaction. The start can then
  come up healthy with earlier events lost at once, unless `cover`, `rows` or the open refuses. The step of entry 386
  keeps the one whole copy there until the kernel reclaims it. Only a stored mark of what a pass recorded tells these
  shapes.
- **A log one generation back** (read from the code, not measured). Here the volume lost the writes of a log's new start
  and kept a later pass's writes of the main file, so the log of the generation before stands beside a newer main file.
  The index holds other salts than that log's header, so both counts read as 0, `index` is silent, and the step takes no
  second digest. Where that log is whole, fits the main file and no other read speaks, the engine makes its index from
  the log at the store's open and copies the older frames over the newer main file, with a cut by the step or without
  one. Events of the later generation are then lost, or stand beside older pages, with no line. The shape reaches the
  spool, a compartment file, and a record store whose later generation raised no version of a row that the log's frames
  hold. `tail` speaks only where frames of a still earlier generation stand in the log, and `rows` only over a later
  version of such a row. In state 1 the main file goes back with the log, so other salts or another digest alone are no
  ground for a refusal. The step of entry 386 meets the shape too.
- **A log that was short ahead of the first digest.** Where the last frames of the log left the cache ahead of the first
  digest and the volume lacks them, both digests read the same short log and agree. Where the index counts a positive
  number of copied frames and its admitted count exceeds the valid frame count, a silent first read cannot judge the pair:
  the step cuts nothing, and `read_pairs` refuses the store by `index` where the volume also lost the pass. The case S18
  tests both a whole pass and a partial pass. In the partial case a reader holds a snapshot while four later events commit.
  The pass copies every frame visible to the reader, but the volume lacks the four later commits. Both cases require refusal
  and compare every byte of the index before and after the start. The check cannot detect commits absent from both the log
  and the index's admitted count. See "What a read can show of the log".
- **State 2 behind a new mount, ahead of the first start,** is refused by `index`, as with the step of entry 386: 3 of 3 on
  the device. The text sends the operator to a whole copy, although the log there holds every frame: see "What a read can
  show of the log".
- **A main file whose pages left the cache ahead of the first read.** Where the kernel dropped a page of the main file whose
  write the volume lost, while newer pages of the log and the index stay, the first read judges a pair of two moments. In
  state 1 `tail` can speak there at a page that a left-over frame names, and in state 2 `index` at a page that a counted
  frame names. The first word ends the step with no advice, so each later start reads the same bytes and is refused, though
  the volume's own pair would come up, until the other cached pages leave. A dropped page that no judged frame names tells
  nothing. The case of S10 lays state 1 so.
- **A log that moved.** The step refuses a store whose last events' writes are lost with a pass inside the loss and the kill
  ahead of the next commit, though its pair is whole as of the moment the loss began: 12 of 12 on the rig of files. It
  cannot tell that store from one whose volume lost frames of the log and kept a later write of the main file. A step that
  drops both files with no read refuses it too. The step of entry 386 refuses it where a lost frame wrote a kept frame's
  page again; where none did, or where a log moved only behind its last valid frame beside a lost pass, that step comes
  up (read, not laid).

  On the device this is the kill inside a log's sync. The step that drops both files refused in 7 of 16 and was healthy
  over damaged events in 2, and the step of entry 386 was up in 3 of 7. The step of this entry comes up where the former
  did, and refuses where `index` speaks over a log that moved.

  A later start reads the files from the volume and is refused by `index`, whose text sends the operator to a whole copy.
  The rig of files laid what follows where the index is taken away all the same. Of 72 layings in which the
  volume kept a later write of the main file, 6 were healthy with two ages, 24 were a whole older store with no line, 18
  were refused by the store's own open and 24 by `tail`. Where the loss ran from a moment on, the store of that moment
  came up: 23 of 23.
- **A step that ends inside a store's turn** leaves the index's count beside the volume's main file. A failed advice of
  the log, a lost lease at the read back behind the advices, a failed cut, a refused lock on the index among them, and a
  failed read for the second digest end it so, and by reading a kill does. The step reads a store's leases back ahead of
  that store's first advice, so a lease that an open met during the digests, the first reads or an earlier store's turn
  ends the start with the cached pair as it stood, and the next start can come up. That check narrows the window and does
  not close it: a lease that is lost between it and the read back ahead of the cut ends the turn with the cached main
  file dropped. Behind the advices a lost pass is then refused by `index` at each later start; on the rig of files the
  next start was, 12 of 12 behind a lost lease and 12 of 12 behind the failed advice, in state 2. Between the two advices
  such an end also leaves a cached log there. In state 1's laying the next start then refuses a sound volume by `tail`,
  12 of 12, until those pages leave.
- **What the cut costs.** One engine file is written, only where the step has seen a lost pass, so a start refused behind a
  cut has changed that store's index. From the cut to that store's next engine open `index` has no count. A hand that then
  puts back an older main file alone is told by `cover`, `tail` or `rows`, or by none. Where that file is also older in a
  page that no valid frame names, at a kept size with no left-over frame, the engine makes a store of two ages and no read
  tells it (read, not laid).
- **The lock and the cut on other systems.** `lock_index` does not compile on 32-bit MIPS with glibc, which is none of
  the targets that the repository's guide names for its checks, and the later ticket on the index's lock holds a row for
  it. Off Linux the cut opens the index with no flags, where no start reaches a cut, since `sole` answers `Ok(None)` off
  Linux and without the feature `host-os`, while a caller that hands `stores::drop_logs` functions of its own could; the
  same ticket holds a row for this.
- **The advice** can leave pages that are dirty or under writeback. The start can still read such a main page beside
  a log from the volume. Two cached reads of a log can agree while the volume lacks a page of it, and the step then cuts
  the index over a log that the volume does not hold. This ticket builds no check of what the cache holds. The check is a
  row of a later ticket of the stores, measured on a device. Where a device reports
  its write errors, the advice drops a clean cached page that the volume lacks, so `rows` can refuse a record store whose log holds the frames.
- **A read that fails** gives no word, as in entry 482. The ticket's Scope item 9 says that behind a first read that
  could not read, a second read's `index` over a log that held earns a cut over a pair that no read judged. This entry
  replaces that sentence: the cut is a write, and a write follows a judged read, so the step cuts nothing there and
  `read_pairs` refuses the store by `index`. The trade: a first read that fails once over state 2 at a warm start now
  ends in a refusal that sends to a whole copy, where the form before cut the index and came up. A case of S12 holds it.
  Where both reads fail, as at the process's limit of descriptors, the step drops both files' pages with no judgment and
  no cut, and `read_pairs` then judges the volume's bytes: state 2 is refused by `index` (read, not laid). A24 makes a
  page fail under the fourth read through `read_held`, and a case of that read alone holds its error.
- **The time of a start.** Each log that holds bytes is read whole for its digest, and once more where the read behind the
  advices answers `index`. That holds for a log of any length, one of more than the 2^20 frames that the reads walk
  included. The step and `read_pairs` walk it three times, less where a word ends the start. Of the main file the reads
  load the header and the pages that they compare, behind the advice from the volume. Where the files' pages stand in the
  cache when the step begins, the digest and the first read come from there. Where none does, as behind a restart of the
  host, they come from the volume, and behind the advices the same pages come from it again. The pull request's description
  identifies the revisions timed with files in the cache. The original comparison used base `63383398` and draft
  `cc93a334`, before the per-store lease checks and index lock. It did not measure a cold start.

  The timed span ends at the opened stores. A page of the main file that the advice dropped and no read brought back comes
  from the volume when the service's later work asks for it, outside that span.

  A word on a stopped root holds the data directory's lock for the whole step. A start beside it asks for the lock again at
  most 2,000 times, with a pause of 1 ms ahead of each. No hold of a word was timed, so with long logs behind a kill a start
  can end that wait and be refused (read, not laid).
- **An earlier build.** A build with the step of entry 386 and the four reads that starts ahead of this one comes up
  over the cached pair of states 2 and 3. The same holds behind a refusal of this step ahead of a store's two advices,
  since the cached pair then stands. Behind a refusal by `tail` or for a log that moved the pages are dropped, so with
  the files unchanged that build meets the same bytes and refuses by `tail` or by `index`. A page that the advice left
  in the cache can leave later, and that build then meets other bytes. A build from before entry 482 has no such read.
  So behind a refusal by `index` or `tail`, or for a log that moved, no word and no start of a build older than the one
  that refused runs on that root. The rule names `index` since one start tells that a log moved and a later one is
  refused by `index`. `docs/runbook/a-start-refused-by-the-word-rows.md` holds the rule.

## The forms not taken

| Form | What ruled it out |
|---|---|
| The step of entry 386, which drops the log's pages alone | States 1 and 3 of the table above |
| A drop of both files' pages with no read ahead of it and no cut, the first built form of #529 | State 2 of the table: a whole store refused at every start in 12 of 12 |
| A cut at `index` whatever the log holds | The 72 layings of "A log that moved": 6 healthy with two ages and 24 a whole older store with no line |
| A cut at another word than `index` | State 3: 1,167 of 6,305 earlier events absent from the volume, with the count of the index the one thing that a cut takes away |
| A cut ahead of the leases | The case S16: the index of a store that a second handle holds would be cut |
| A cut with no lock on the index | The case S19: the index that another process has attached would be cut |
| A lock request that waits | S19: the start would wait for as long as the other process has the index attached |
| A cut without the read back ahead of it | `a_lease_lost_behind_the_advices_...`, and the leg of S12 that loses the lease there: the index would be cut where an open met a lease |
| A store's first advice without a read back of its leases ahead of it | The first leg of a lost lease in S12: the cached main file, the one whole copy of a lost pass, would be dropped for a start that is refused, and each later start would be refused by `index` |
| A cut behind a first read of a log that holds fewer valid frames than the index counts as copied | The case S18: the start came up with 60 of 64 events and no line |
| A cut behind a first read that could not judge the pair | The case `a_first_read_that_could_not_judge_...`: a write over a pair that no read judged |
| An act by hand on the `-shm` file in the text of `index`, under two conditions | The decision panel's ruling on finding C1, with the same 72 layings |
| The read by the main file's and the log's names | The read's own opens break the step's leases, so the read back refuses each start whose log holds bytes: the cases S8 and `alone_behind_a_kill_...` |

A stored mark of what a pass recorded, a repair of a lost pass from the page cache, and the runbook's steps for a log that
moved are no part of this change.

## The sentences of landed files

Each sentence stands whole, with what holds now. The four files keep their bytes.

**Entry 223, "Every start calls the connections writer, outside the build of data", ended:**

- Lines 85 to 87: "The cause as measured: at a start the service drops the cached pages of each log and keeps those of its
  main file, so on such a disk it pairs a main file of the cache with a log of the volume." A start now drops the cached
  pages of both files of each store whose log holds bytes, where the first read gives no word, and this change is the
  later ticket to which lines 88 and 89 leave the start's pairing.

**Entry 386, ended:**

- Lines 4 and 5: "A start obtains write leases before it asks the kernel to drop cached log pages." It asks for the main
  file's cached pages too, and reads each held pair ahead of the first advice.
- Lines 4 and 5: "After it advises the logs, it opens the stores only if every lease still reports a write lease." It also
  needs a first read that gives no word, a log that did not move where the later read answers `index`, and a cut that did not
  fail.
- Lines 27 to 29: "`stores::drop_logs(mains, sole, advise, leased)` takes the host's functions as plain function pointers,
  so `crates/tod/src/stores.rs` names no host crate; both callers reach it through `HostFns::drop_logs`, which hands in the
  value's own three members." It takes a fifth function, `read`, and a sixth, `lock`, for which `HostFns::drop_logs` hands
  in `tod_store_sqlite::read_held` and `tod_host_os::cache::lock_index`.
- Lines 36 and 37: "After obtaining both leases for every nonempty log, it calls `advise` on each log's descriptor in the
  same order, and an error ends it with `stores::Error::Log`." The digests, the first read and each store's own read back
  stand between, and it calls `advise` on each main file's descriptor and then on its log's.
- Lines 40 and 41: "The step reads no byte of a file, calls no sync and waits for no write." It reads the log, the main file
  and the index, and it can cut the index. It still calls no sync.
- Lines 133 and 134: "No case sees a read or a sync inside the step, which passes no seam." The read is now a function that
  the step takes, and the cases of the step see it. The digest passes no seam.

**Entry 386, widened:**

- Lines 18 to 20: "`leased` of `crates/tod/src/main.rs` runs it between `stores::lock` and `stores::open`, over
  `stores::main_files(root)`, on the road that opens the stores through `stores::open`, and maps both errors to
  `Unopened::Failed`, as it maps the open's." It maps `Moved` and `Uncut` so too, and `Told` to `Unopened::Refused`.
- Lines 37 and 38: "Then it calls `leased` on every descriptor it keeps, and `Ok(false)` or an error ends it with `Held`."
  It also calls `leased` on a store's two descriptors ahead of that store's first advice, and once more ahead of a cut,
  with the same end.
- Lines 38 and 39: "So a start that the proof refuses has advised no log, and a refused advice or a lost lease ends a start
  behind one or more advices." A start that the first read refuses has advised nothing either, nor has one that lost a
  lease ahead of the first store's turn. A refused advice, a lost lease, a log that moved or a failed cut can end a start
  behind the cut of an earlier store of the list.
- Lines 51 to 53: "If the starting process stalls past the break timeout, a waiting reader can enter before an advice.
  Readback then prevents Tod from opening the stores; it cannot undo advice already issued." Nor can it undo a cut. The
  lock on the index at the resize keeps a cut from an index that such a reader has attached through the engine.
- Lines 49 to 51: "The read back behind the last advice ends the start with the store's reason where any open met a lease
  during the step, and where the break time passed and the kernel removed or downgraded a lease." It holds where the step
  reaches that read back. A first word, a failed read or advice, a log that moved and a failed cut end the step ahead of
  it, each with a refusal of its own.
- Line 58: "The order is lease, advice, read back, release, open." The order is lease, digest, read, then for each store
  read back, advice, read and the cut where it is due, then read back, release, `read_pairs`, open.
- Lines 67 to 69: "The engine's index (`-shm`) is left out: it adds no engine connection, and behind a kill its lease is
  refused for a stretch, since the engine maps the index, so a lease on it would refuse the restart that the step is for."
  The step takes no lease on the index still. It reads the index, and can cut it behind a record lock on it.
- Lines 69 and 70: "The engine makes an index that no connection holds again at the store's open." This is what makes the
  cut a change of no stored event.
- Lines 70 and 71: "A compartment's log keeps its bytes until a call names that compartment, so each start and each word
  leases and advises it again until then." Each also reads that log for its digest and by the reads, and drops and reads
  that compartment's main file.
- Line 80: "`crates/tod-host-os` holds a module `cache` with three public functions." It has a fourth, `lock_index(index)`,
  which asks for the record lock of the cut with `F_SETLK`, answers the system's error where the call fails, and answers
  `Unsupported` on a system other than Linux. `HostFns` gains no member for it.
- Lines 124 to 126: "Behind any conflicting open of a leased main file or log between the grant of its lease and its read
  back, by any process and the start's own among them, a nonblocking open that failed included: the read back then answers
  no write lease, and the start ends behind its advices." A start reads a store's leases back ahead of that store's first
  advice too, so such an open ahead of it leaves that store unadvised. A start with a cut due reads them back once more
  ahead of it, so such an open ahead of that read back leaves that store's index as it stood. The time between grant and
  read back now holds a read of every held log and the reads of every held pair, from the volume behind the advices, so it
  grows with those files' bytes.
- Lines 147 to 149: "On Linux the advice itself starts the writeback of the log's dirty pages and waits for none of it, and a
  page that is dirty, under writeback, locked or held elsewhere by the kernel when the drop reaches it stays cached." It
  holds for the main file's pages too.
- Lines 150 and 151: "The step covers the kill inside or behind a refused sync, and no other." It also covers a pass whose
  writes to the main file the volume lost, where the log held.
- Lines 170 and 171: "Where the process's limit of descriptors ends an open, nothing is proven and nothing is dropped." It
  holds for the opens of `sole`. Each read of the step needs three descriptors more, for its clones of the two leased ones
  and for the index. At a limit that leaves fewer, each read of the step judges nothing, and the step drops the pages all
  the same and cuts nothing: see "A read that fails".

**Entry 482, ended:**

- Line 203: "At the first answer `judge` returns a `Refusal`, and so does `leased`." The step's first read can give that
  answer ahead of `read_pairs`.
- Lines 203 to 206: "`setup::reason` gives its reason on both roads, `spool` for the spool's main file and `stores` for every
  other; its entry is the main file's path, and its text is" and behind it the text
  `the main file and its log are not of one life (<read>); lay the whole directory of one copy`. The reason and the entry
  stand. The text stands for `cover` and `rows`, and `index` and `tail` have the texts above.
- Line 208: "`<read>` is the word that the function answers, and no caller matches on one by name." The step matches on
  `index`, and the text of a refusal is chosen by the word.
- Line 321, the row of the line: "a store's main file and log are of two lives" with "`stores:
  /r/var/tod/data/records/store.db: the main file and its log are not of one life (cover); lay the whole directory of one
  copy`; the same with `stores` and a compartment file's path, with `spool` and `/r/var/tod/data/spool/spool.db`, and with
  `index` or `tail` in the place of `cover`". The row stands for `cover`, and for `rows` by entry 493. With `index` or
  `tail` the line ends in that word's text.

Lines 215 and 216 stand: "The operator lays the whole data directory of one copy and starts again." The ticket counts this
sentence among those that the change ends. By the ruling on finding C1 every text sends the operator there.

**Entry 482, widened:**

- Lines 66 to 68: "A life's log names every page that the life adds past the main file's end, but the lock page. A pass
  raises the copied count only behind its writes of those frames' last images, and a later pass writes later images alone.
  A log starts anew only behind a whole pass." They hold for the pair as the page cache gives it. On a volume that lost a
  pass's writes the count is raised and the log can start anew over images that the volume lacks, so `index` and `tail` can
  speak over the volume's bytes of a pair that one life left.
- Lines 176 and 177: "The function opens each file read-only, reads at offsets and closes inside the call; it takes no lock
  and writes nothing." It holds for `read_pair`. `read_held` opens the index alone, takes no lock and writes nothing, and
  its clones of the two descriptors close inside the call.
- Lines 194 and 195: "`setup::judge` hands it over behind the release of `drop_logs` and ahead of `stores::open_on`." The
  same list goes to `drop_logs`, whose first read judges the held stores of it ahead of that release.
- Line 215: "A refusal opens no store and changes no file of the data directory." A start that is refused behind a cut has
  changed the index of the store that the step cut. A start that the first read refuses has changed no file.
- Lines 226 to 228: "`leased` of `crates/tod/src/main.rs` takes the start's list by a call of `setup::every_main_file`, and
  runs the reads behind the release of `drop_logs`, which leases the spool's files too, and ahead of `stores::open`." The
  reads also run inside `drop_logs`, on this road as on the start's.
- Lines 260 and 261: "At `judge` the order is lease, advice, read back, release, the three reads, open, and it is the same
  on the other road, `leased` of `crates/tod/src/main.rs`." The order is the one above, and it is the same on both roads.
- Lines 414 and 415: "On the roads of `setup::judge` and `leased` the step of issue 386 has just advised the system to drop
  those logs' cached pages, so the reads can come from the device; the drill's holder runs no such step." The main files'
  pages are advised too, and the step has run the reads twice over each held store by then.
- Lines 415 to 417: "A compartment's log keeps its bytes until a call names the compartment, and the spool's until the next
  start opens it, so each word on a stopped root can walk those logs again, and each start a compartment's, up to 256 MiB
  for each such compartment." Each now reads such a log once for its digest and walks it three times. Line 263 says it for
  one walk.
- Lines 425 and 426: "`leased` runs the reads inside its hold of the data directory's lease, so a word on a stopped root holds
  it longer by their time." It holds that lease for the digests and the step's own reads too. No hold of a word was
  measured beside a start.
- Lines 257 and 258: "Between the compartment files and the adapters' opens stand the step of issue 386 and then the three
  reads." The reads stand inside the step too. Lines 284 to 286 state the same order for the words, and there too.

**Entry 493, widened:**

- Lines 26 and 27: "`HostFns::read_pairs` lays the refusal of issue 482 around the word, so every road that runs the three
  reads runs this one ahead of the store's first open, and the line reads". `stores::Error::Told` now holds the text, for
  `read_pairs` and for the step's first read.
- Line 316: "An operator meets the refusal at each start, and it changes no file of the root." Line 344 says it again: "An
  operator meets the refusal at each start, and it changes no file of the root." So does line 361: "An operator meets the
  refusal at each start, and it changes no file of the root." Where the word comes from the step's first read, each
  stands. Where `rows` speaks behind the step's advices, the step can have cut the index of another store of the root.
- Lines 356 to 358: "Where the device refuses one of them, the kernel can hold that page clean and drop it later, as
  `347-the-first-use-step-compares-the-log-with-what-the-engine-adm.md` states of the log's pages." The step's own advice
  on the main file now drops such a page at the start.

## The cases

The cases of the states stand in `crates/tod/tests/serve.rs`, in the module `a_volume_that_loses_writes`. S10 to
S14 each keep the volume's bytes of an earlier moment for the files that they name, and their stand-in for `advise` writes
them in place over the advised file, with zeros up to the cached length. S15 lays the volume's main file ahead of the
binary's run. No hand can write a leased file, so the stand-in of S16 lays the later index alone. A pass is `PRAGMA main.wal_checkpoint(FULL)` on a second connection, and a
kill is an image of the three files, read while the store's handle stands and written back behind its drop. No case sleeps
or reads a clock.

| Case | What it holds |
|---|---|
| S10 | state 1: the start comes up, each event ahead of the moment reads by key as it was committed, each behind it is absent, and the engine's integrity check passes. Two cases more: with the volume's main file laid ahead of the first read, two starts are refused by `tail` with no advice; behind an advice that failed on the log, the next start is refused by `tail` |
| S11 | a log that moved: the start is refused with the text of `Moved`, whole, the next one with the text of `index`, and the index keeps its bytes |
| S12 | state 2: the start comes up, every event reads by key as it was committed, and the engine's integrity check passes. A lost lease has two legs, a case each. Lost ahead of the store's turn, it ends the start with `Held` and no advice, and the next start comes up with every event. Lost behind the advices, it ends the start with `Held` and no cut, and the next start is refused by `index`. One case more: where the first read could not judge the pair, since a link had the index's name until the advice, the same start is refused by `index`. In the three the refused start leaves the index's bytes |
| S13 | state 3, behind 1 commit and behind 3: two starts are refused with the text of `tail`, whole, and the index keeps its bytes |
| S14, two cases | the spool in state 2: `HostFns::drop_logs` and `read_pairs` over a word's list answer nothing and leave an index of three bytes, the start behind them reads every arrival as it was appended, and the engine's integrity check passes. With an index that the process cannot write, the start is refused with the text of `Uncut`, the reason `spool` and the spool's main file; where the process can write a file of mode 0400 that case fails unless `TOD_SERVE_WAIVED_ARMS` lists the key `uncut-index` |
| S15 | `pause` of the binary over the spool's files as the volume holds them in states 2 and 3: status 1 with the text of `index` and of `tail`, whole, and no file changed. One case more: with a link at a compartment's log name the step proves nothing, and `read_pairs` alone refuses the word by the record store's `cover`, ahead of the spool's `tail` |
| S16 | with the system's `sole` and `leased`: while a second handle on the spool's main file stands, `Held`, no advice and every byte kept; behind its close, where an open meets the main file's lease at its advice, `Held` and no cut; with no such open the index is cut |
| S17, three cases | a log whose valid frames are fewer than the index's admitted count, beside the main file of a whole pass, with no refusal for a log that moved ahead of it. It is met by the first read of a start, with no advice; by `read_pairs` in the binary's word `status`, behind a step that proves nothing; and by the start behind one that ended at the log's advice once the volume's bytes stood. Each is refused with the text of `index`, whole, and the index keeps its bytes |
| S18 | A log lost its last four commits before the first digest. With a full checkpoint or a partial checkpoint held back by a reader, `read_pair` is silent over the cached pair, the start makes both advices and refuses by `index`, and the log and index keep their bytes. |
| S19 | with a second process and with stand-ins under which each lease stands: a connection of the engine in a child has the index attached and holds its shared lock on byte 128, which the child reads in its own `fdinfo`. The step ends with `Uncut` and the index keeps its bytes. Behind the child's close, over the same files laid again, the step cuts the index and the start reads every event. The two processes wait for each other by the child's pipes, and `.config/nextest.toml` ends the case at 60 s |
| `a_log_of_one_byte_...` of `crates/tod/src/stores.rs` | the order of the step's calls, each of its ends, two of them behind the cut of an earlier store, and each index that the cut leaves |
| `a_first_read_that_could_not_judge_...` of `crates/tod/src/stores.rs` | of two held stores that `index` tells behind the advices over equal digests, the one whose first read could not judge the pair has no read back ahead of a cut, no cut and its index as it was, and the other is cut; over a log that moved such a store ends the step with `Moved`; a second read that could not judge earns no cut |
| `a_lease_lost_behind_the_advices_...` of `crates/tod/src/stores.rs` | a lease of the main file or of the log that stands at the read back ahead of the advices and is lost behind them ends the step with `Held`, and a lock on the index that fails ends it with `Uncut`; in each the index keeps its bytes |
| `lock_index_locks_...` of `crates/tod-host-os/tests/cache.rs` | by the descriptor's `fdinfo`, the lock is an exclusive record lock on byte 128 alone; a descriptor that is open to read alone answers the system's error. It shows nothing of another process |
| `the_cut_writes_...` of `crates/tod/src/stores.rs` | behind the look at the index, a link to it, a link to another file, another file and a pipe at its name each end the cut with an error; a second link and a shorter length leave it; the index back at its name is cut; an index of three bytes is not opened |
| `a_look_at_the_index_that_fails_...` of `crates/tod/src/stores.rs` | an index whose name is too long to look at ends the step with `Uncut`, the main file and the error's kind |
| `a_digest_tells_...` of `crates/tod/src/stores.rs` | the digest tells a change of the first and of the last byte of a log of two pieces |
| A22 of `crates/tod-store-sqlite/src/tests.rs` | `read_held` answers as `read_pair` does over a laying of each of the four words, over their sound pairs and over a log of 32 bytes, with both names taken away |
| A23 of `crates/tod-store-sqlite/src/tests.rs` | over a record store and over a store whose rows the fourth read does not know, `read_held` answers `Some(HeldRead::Silent)` where each file reads and where no index stands, and `None` where the main file or the log does not read and where a link has the index's name |
| A24 of `crates/tod-store-sqlite/src/tests.rs` | over a log of 32 bytes, `read_held` answers `Some(HeldRead::Silent)` beside a whole main file and `None` beside one of 2,048 bytes, of which the fourth read cannot load a page |
| A25 of `crates/tod-store-sqlite/src/tests.rs` | over a log of three valid frames beside their whole pass, `read_held` answers `Some(HeldRead::Silent)` at a copied count of three and `None` at four, and `read_pair` is silent at both |
| `a_page_that_the_rows_cannot_load_...` of `crates/tod-store-sqlite/src/tests.rs` | a page of the main file that does not load is an error of the fourth read |
