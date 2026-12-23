# A start refuses a store whose main file and log are not of one life
Area: Service

A start, and `tod status` on a stopped service's data directory, refuse a store whose main file and log were left
by two lives, by three plain reads of the files ahead of the first open of any store. The words `pause`, `resume` and
`cancel` run the same reads ahead of their open, as each road of the binary does that opens a standing store of a data
directory (see "The roads of the binary"). The engine reads a log by the log's own header and checksums, so a put-back
that lays the main file of one copy beside the log of another was taken with no word: in an outside measurement such a
laying came up `healthy` with a handled event gone, 4 times of 4. The runbook's rule, that a put-back lays the whole
data directory of one copy, was the one guard, and this check stands behind it. In that measurement the three reads
told 15 layings of 15, and 8 of 8 of a compartment's or the spool's file, and refused none of 2,670 sound pairs. It
read `tail` over every frame of the generation before, by their salts alone. The form here takes fewer of those frames
as witnesses and accepts a page that a kill cut (below), and the outside seat runs its rows again on this form.

The words of this file. A *store* is the record store (`records/store.db`), a compartment file of the blob store
(under `blobs/`) or the spool (`spool/spool.db`). Its *main file*, its *log* (`-wal`) and the engine's *index*
(`-shm`) are a *pair*. A *life* is one process's hold of a store. A *pass* is a store's copy of its log's frames into
the main file. A *laying* is a pair whose files are of two lives. A *sound pair* is what one life left, by a clean
stop or by a kill at any point.

These three reads are named `cover`, `index` and `tail`. They are other reads than the "three reads" of
`218-a-start-reads-its-three-references-between-the-open-of-data.md` and
`367-a-refused-start-and-a-loop-s-fault-print-one-line-that-names.md`, which are a start's reads of its references
and of its registration.

## What the function reads

`tod_store_sqlite::read_pair` takes the path of a main file and answers the word of the first read that speaks, in
the order `cover`, `index`, `tail`, or nothing. It reads the engine's published file format by plain file reads.

- **The main file.** Its 100-byte header, with the page size at bytes 16 and 17 (1 reads as 65,536), its count of
  whole pages, and single pages at their offsets. A page is absent where its number is above that count.
- **The log, in pieces of whole frames.** Its 32-byte header holds the magic (`0x377f0682` or `0x377f0683`), the
  page size, two salts and a checksum. Each frame is a header of 24 bytes and a page. *The valid frames* run from
  the first frame, each with the header's salts, the running checksum and a page number above 0, up to the last
  *commit frame* among them, which is a frame whose size field is above 0. *The last commit's size* is that field.
  Under a header that fails its own checksum no frame is valid. The engine too ends its valid frames at page 0.
- **The left-over frames.** Of the frames behind the valid ones, each that holds the header's first salt is skipped,
  wherever it stands, and the frames of the generation before that stand ahead of it count for nothing. *The frames of
  the generation before* are the others, as long as their first salt is the header's less one (wrapping) and their
  salts are those of the first of them, up to the last commit frame among them. Each behind the first must carry the
  running checksum that continues the stored one of the frame ahead of it. Where one does not, no frame of the
  generation before counts. *The left-over frames* are the frames of the generation before without the first of them,
  and *the last older transaction* is those of them behind the last commit frame but one. A whole pass and a log that
  then started anew leave them.
- **The index.** Its first 136 bytes, used only where the two copies of its header (bytes 0 to 47 and 48 to 95) are
  equal and hold the log header's salts at bytes 32 to 39. *The copied count* is its word at byte 96, in the host's
  byte order, and at most the count of the valid frames.

## The three reads

- **`cover`** speaks where the last commit's size counts a page past the main file's end that no valid frame names.
  The engine's lock page is left out: the page that holds byte 2^30 of the file, which a commit's size counts and
  which stands in no file.
- **`index`** speaks where a page named by one of the first *copied count* valid frames is absent from the main file,
  or stands there as neither the image of the last of those frames that names it nor the image of a later valid
  frame that names it.
- **`tail`** speaks where the main file holds a page that a left-over frame ahead of the last older transaction names,
  as none of these: that page's last image among those frames, its images in the last older transaction, and the images
  of the valid frames that name it. A page that the main file does not hold is passed by.

Both `index` and `tail` also accept a page that holds parts of several of those images, where each part comes from an
image at least as new as the part behind it: the front of a later image ahead of the rest of an earlier one, at any byte
and any count of times. The paragraph "A page that a kill cut" says why.

**Why no sound pair meets one.** A life's log names every page that the life adds past the main file's end, but the
lock page. A pass raises the copied count only behind its writes of those frames' last images, and a later pass
writes later images alone. A log starts anew only behind a whole pass. The stores' own rule holds the second
sentence: every pass that a handle runs copies every frame or none
(`291-a-handle-runs-every-checkpoint-itself-and-each-copies-every.md` for the record store,
`292-a-handle-runs-every-checkpoint-itself-and-each-copies-every.md` for the blob store and
`161-every-checkpoint-a-handle-runs-copies-every-frame-or-none.md` for the spool). The argument holds for files that the
service's own connections left, since the service makes each by a store's `open` or `create`.

**A page that a kill cut.** A pass writes each page front to back with one call. Read from `fs/iomap/buffered-io.c` of
Linux v6.12 and v6.18, the buffered write of XFS, and not reproduced: the call copies the page into the system's cache
part by part, and a kill can end it between two parts. A part ends at a multiple of 4,096 bytes or more. It can also
end at any byte, where the copy from the process's memory stops short; the kernel then keeps the bytes copied so far. So
a page of any size can hold the front of the image that the pass was writing ahead of the rest of the image before. A
later life's pass can be cut in the same page nearer to its front, which leaves parts of three images. The compare takes
a page's images from the oldest to the newest, and each extends the matched end of the page toward its first byte. A
page that fits this form is one that kills can leave and no proof that one life left it: a laying with those bytes passes
too.

**Why a broken checksum silences `tail`.** A commit that fails behind its writes, as at a failed sync of the log, leaves
frames with the generation's salts and a commit's size that the engine never counted. A shorter commit then overwrites
the front of them, and a later pass and a log that started anew leave the rest behind the generation's true last
commit. Their salts tell nothing. The checksum tells them while the frame ahead of the break still stands: it continues
the overwritten frame's and not the standing one's. A frame whose image was partly replaced breaks the chain as well. A
run that ended ahead of the break could hold an earlier image as a page's last one, so the whole run counts for nothing.
The check covers a frame behind a frame of the same generation. The first one has no such neighbor and stands out for
that reason too.

**Why the last older transaction is no witness.** In two states a failed commit's frames continue the chain. No later
commit of that generation overwrote their front, so they follow the last frame that the engine counted; or the new
generation has overwritten the frame at the break, so they stand alone. No pass copied such a frame, and the main file
holds the image ahead of it. In both states these frames are the last transaction of the generation before, since the
next commit of that generation starts at the first of them. So `tail` judges no page by that transaction alone, and it
takes the transaction's images as later ones, since in the usual state the engine counted it and a pass copied it. The
states are read from the engine's source and not reproduced. They need a second handle on the store that commits and
passes behind the failed one. The three files do not tell them from a laying that lacks this one transaction, so such a
laying passes `tail`.

**Why the first frame of the generation before is left out.** By a ruling of the lead of 22 December, on two grounds.
The first is a state that a kill can leave, by reading and not reproduced. The engine writes a frame's 24-byte header
with one call. At pages of 4,096 bytes the header of frame 170, and of every 512th frame behind it, starts 8 bytes
ahead of a 4,096-byte boundary of the log; at pages of 512 bytes it is frame 490 and every 512th. In a log that started
anew, a kill between the two parts of that write leaves a new page number and size ahead of the old salts and the old
image of another page. The engine drops that frame, and `tail` over it can refuse a sound pair at every start. The
log is overwritten from front to back, so only the first frame of the generation before can be cut this way. The second
ground holds without that state: this frame is the one whose link to the frame ahead of it cannot be checked, since the
new generation has overwritten that one, and a frame whose page number no check can tie to its image is no witness
against the main file. A refusal of a sound store costs more than a miss of a rare laying: it repeats at every start, and
the operator then lays an older copy over a store that had lost nothing.

**Why the frames ahead of a skipped frame count for nothing.** A frame behind the valid ones whose first salt is the
header's stands in the place of a frame of the generation before. The frame behind it has no link that can be checked, so
it is a first frame of its run and is left out, and the replaced frame can have named a page with a later image than the
frames ahead of it hold. Those frames would then judge the main file by an image that is not the page's last, so the run
starts anew behind the skipped frame. A laying that only the frames ahead of it would tell passes `tail`. By reading and
not measured: the engine writes the new generation from the front without a gap, so older frames ahead of such a frame
need bytes that no write of the engine leaves. Scope item 1 of issue 482 skips that frame and counts all the others, so
this rule departs from it.

**What is silence.** Every other state answers nothing, and the store's own open judges it as before:

- no log, or one of at most 32 bytes, which ends the call ahead of any open, since a close of the main file would drop
  the process's locks on it for a log that holds no frame; a log header without the magic or without the main file's
  page size;
- a main file shorter than its header, or with a page size that is none of the engine's;
- the main file's, the log's or the index's name holding another kind of file than a regular one;
- a log of more than 2^20 whole frames by its length, judged ahead of the walk;
- any read error, a failed open among them, and a name that holds another file at the open than at its check, each of
  which ends the call.

With no valid commit frame `cover` and `index` are silent, and `tail` reads the left-over frames as elsewhere. That
covers a new log header ahead of older frames alone and a header that fails its checksum. No index, one shorter than
136 bytes or one that fails its two conditions silences `index` alone.

**The bound.** 2^20 frames is the constant `PAIR_FRAMES`, and the walk takes its bound as an argument. A life of the
record store or of a compartment leaves fewer: at most about 500,800, by 256 MiB of log and one transaction at
512-byte pages. The bound counts frames and states no time: "Limits" states what a walk costs.

**A name of another kind.** Behind the silence each store's own open refuses such a log or index. The record store's
open answers `NotRegularFile`. The spool's open answers `Failed` at the step that reads the log's entry, and `judge`
refuses an index of another kind ahead of it. The blob store answers `NotRegularFile` at the first call that names
the compartment: for the registered compartment that is the start's own read of the blob of no bytes, and for every
other compartment it is a later call, so such a start comes up. A main file's name of another kind is refused by
`judge` ahead of the reads. `leased` and the drill's holder take their list from `setup::every_main_file`, which judges
no file's kind, so there each of these names is left to the store's own open or to the call that names the compartment.
The words and the holder open no spool, so such a name in the spool's directory is left to the next start.

**A log header that fails its checksum.** No frame is valid, and `tail` still reads the left-over frames. The first-use
step of `455-the-first-use-step-requires-a-whole-log-header-at-each-count.md` refuses such a header too. For the
record store, the spool and the registered compartment that step runs inside the start, so a silent `tail` would change
the line that an operator reads and not the end of the start. For every other compartment the step runs at the first
call that names it, so there `tail` refuses a start that would otherwise come up. The words and the drill's holder open
the record store alone at their open, so there the same holds for each compartment, the registered one among them, and
for the spool.

## Where the function stands

The blob store's and the spool's files are read by a function of the record store's adapter. The reads know the
engine's three file forms and no table or schema, so one function serves the three stores, and a copy in each
adapter would be the same code three times. `291-a-handle-runs-every-checkpoint-itself-and-each-copies-every.md`
says, at line 23, "adapters share no code", and `292-a-handle-runs-every-checkpoint-itself-and-each-copies-every.md`
says the same of the blob store at line 20. That stands: no adapter calls another, none gains a dependency, and the
service, which holds all three, hands each main file to the one reader. The service's crate gains no reader of the
engine's file format.

`read_pair` calls the adapter's landed `checksum`, `whole_header`, `sidecar` and `regular` as they stand and reads
the log in pieces of `PIECE`. Its walk of the log frame by frame, its read of the index by name and its reads of the
main file's pages are its own: `rewrite_prefix` checks no frame and writes each piece back, `index_header` reads
through a handle's registry entry, and `compare` writes the log back.

**It runs only where no connection of the process holds a store's file.** The function opens each file read-only,
reads at offsets and closes inside the call; it takes no lock and writes nothing. On Linux it opens without following a
link and without waiting on a pipe, as the step of issue 386 does, and it reads a file only where the opened one has
the device and the inode of the entry that it checked: on the road of the words no check of the directories' owner and
mode stands ahead of the reads. A close of any descriptor of a file
drops the process's record locks on that file, the engine's among them, which is the rule of
`386-a-start-drops-the-logs-cached-pages-under-a-sole-write-lease.md` for its own step. Each caller
of `HostFns::read_pairs` meets it. A test's process that holds a store's handle meets it by the function it hands in:
the two full literals `fns()` of `crates/tod/tests/serve_parts.rs` and `crates/tod/tests/service/root.rs` answer nothing,
and so does the helper `holder` in the tests of `crates/tod/src/drill/kill.rs`. The rule is
the caller's for the whole call and for all three stores: `read_pair` takes no word on open connections, checks none,
and opens the main file, the log and the index outside the list `SHARES` of the adapter's handles.

## The call and the refusal

`HostFns` gains the member `read_pair`, and `HostFns::system` gives the adapter's function. `HostFns::read_pairs` calls
it for a list of main files in order and answers the first path that a read speaks for, with the refusal's text.
`setup::every_main_file` makes that list for each caller: every compartment file by name, the record store's main file
and the spool's, in that order. `setup::judge` hands it over behind the release of `drop_logs` and ahead of
`stores::open_on`. `tod load concurrent` and `tod drill` hand the system's functions to the set-up, so the reads run
there too, on roots that those words made.

The six benches of the measure gate call `tod::burst::bench`, `tod::footprint::bench`, `tod::recovery::bench` and
`tod::print_budget_line`, and none of them calls `HostFns::read_pairs`, so the measure gate's readings hold no figure of
the reads. The figure that the reads feed is the start's time to `healthy` under R5 of issue 209's specification, and
acceptance line 5 of issue 482 times the reads on their own.

At the first answer `judge` returns a `Refusal`, and so does `leased`. `setup::reason` gives its reason on both roads,
`spool` for the spool's main file and `stores` for every other; its entry is the main file's path, and its text is

    the main file and its log are not of one life (<read>); lay the whole directory of one copy

`<read>` is the word that the function answers, and no caller matches on one by name. A start then ends as every
refused start does: the health file reads `unhealthy` with the reason, standard error takes the line
`tod serve: <refusal>`, and the status is 1. `tod status` on a stopped service's data directory reaches the same
`judge` and prints `tod status: the stores did not open: <refusal>` at status 1. `pause`, `resume`, `cancel` and a
`tod status` on any other root print the same line behind their own word, at status 1. The spool's line for a log that
cannot be emptied (code 11) keeps its bytes: a laying that a read tells is refused ahead of the spool's open.

A refusal opens no store and changes no file of the data directory. The operator lays the whole data directory of one
copy and starts again.

**The roads of the binary.** Each road of `tod` that opens a standing store of a data directory, with the reads ahead
of it:

- a start, `tod load concurrent` and `tod drill`: `setup::judge` reads each compartment file, the record store's main
  file and the spool's, ahead of `stores::open_on` and of the spool's open. The start's second open of the spool, for
  its producer, stands behind those reads. `tod load concurrent` and `tod drill` read roots that they made;
- `tod status` on a stopped service's data directory: the same `judge`;
- `tod pause`, `tod resume` and `tod cancel` on a stopped root, and `tod status` on a root that is no service's data
  directory: each word on a stopped root reads every pair of the root that the start reads. `leased` of
  `crates/tod/src/main.rs` takes the start's list by a call of `setup::every_main_file`, and runs the reads behind the
  release of `drop_logs`, which leases the spool's files too, and ahead of `stores::open`. These words open no spool;
- the drill's holder, a second process that `tod drill kill-after-accept` starts by a word that no usage line names:
  `opened` of `crates/tod/src/drill/kill.rs` reads the same list, behind its checks of the root and ahead of
  `stores::open_on`. The drill's own process holds the stores then and waits for the holder's report.

Every other open of the binary is of a store that the same call has just made: the staging directory of a first start,
and the scratch directories of `tod load burst`, `growth` and `recovery`. Where a running service holds the root's
lease, the words open no store.

## The sentences of landed files

Each file below keeps its bytes. Each sentence stands whole, with what holds now.

- `420-the-spool-s-acknowledgement-commits-with-no-sync-of-its-own.md`, lines 369 to 371: "No case builds a spool
  whose tables span more pages than the log's frames hold; there the start either refuses by its read of the
  positions or passes over a mix of two lives." Such a start has a third end, a refusal by a read ahead of the spool's
  open: by `cover` where the older main file lacks a page that the log's last commit counts and no valid frame names,
  and at a kept size by `index` or `tail` where one of them speaks. Where none speaks the two older ends remain. The
  spool's row of the case S1 builds such a spool.
- `456-a-sole-owner-s-last-close-empties-the-spool-s-log.md`, line 344: "The last sentence holds for a log with
  frames." The last sentence is the one above, so for a log with frames the third end holds too.
- `455-the-first-use-step-requires-a-whole-log-header-at-each-count.md`, lines 138 and 139, under "What waits": "a
  start that refuses a store whose log is of another life than its main file: a row of the service's next round;".
  That item waits no longer.
- `304-a-start-refuses-four-states-of-a-root-and-the-set-up-s-syncs.md`, lines 25 to 29: "The order of a start: in
  the wiring, the state directories and then `starting`; in the set-up, first the mask, then `Layout::make` again,
  then on a root with no `data` the file system of `var/tod`, ahead of the count of leftovers and the build; then, in
  the open that every start runs and behind its sync of `var/tod`, the file system of `data` and of `records/`,
  `blobs/` and `spool/`, the checks of the seven parts, the spool's checks of its main file's write bit and of its
  index, the compartment files, and the adapters' opens." Between the compartment files and the adapters' opens stand
  the step of issue 386 and then the three reads.
- `386-a-start-drops-the-logs-cached-pages-under-a-sole-write-lease.md`, line 58: "The order is lease, advice, read
  back, release, open." At `judge` the order is lease, advice, read back, release, the three reads, open, and it
  is the same on the other road, `leased` of `crates/tod/src/main.rs`.
- The same file, lines 70 to 71: "A compartment's log keeps its bytes until a call names that compartment, so each start
  and each word leases and advises it again until then." Each start and each word on a stopped root now also walks
  that log, and the spool's, which it leases and advises as well.
- The same file, line 15: "over `stores::main_files(data)` and then the spool's main file". `setup::judge` now
  takes that list from `setup::every_main_file`. And lines 18 to 19: "`leased` of `crates/tod/src/main.rs` runs it
  between `stores::lock` and `stores::open`, over `stores::main_files(root)`". It runs it over the start's list, so a
  word on a stopped root whose spool's log holds bytes also ends with `no sole lease stood on` where another process
  holds the spool's main file or that log.
- `36-what-a-refusal-leaves-unchanged.md`, lines 12 to 13: "While a connection is open, the adapter opens no store
  file through the standard library, since closing such a descriptor drops the process's locks on that file." The entry
  of issue 347 reads it at its line 421 for the handles' step. `read_pair` opens the main file, the log and the index
  through the standard library and closes all three inside the call, so for it the sentence holds by its caller alone.
- `277-open-and-from-connection-empty-a-log-that-holds-bytes-before.md`, lines 180 to 182: "The landed rule that while
  a connection is open the adapter opens no store file through the standard library, "since closing such a descriptor
  drops the process's locks on that file", reads for the files on which the engine holds a lock: the store file and the
  index." `read_pair` opens those two files and the log, and the rule holds for it by its caller alone.
- `347-the-first-use-step-compares-the-log-with-what-the-engine-adm.md`, lines 140 to 141: "So the crate holds at most
  one descriptor on the index of each store file, shared among its handles on that file." And line 422, on the entry of
  issue 277: "It reads so still: the one close stands behind the last connection's." Both stand for the handles.
  `read_pair` opens the index by name once more and closes it inside the call.
- `370-tod-status-judges-a-service-s-data-directory-as-a-start-does.md`, line 34: "`pause`, `resume` and `cancel`, and
  `status` on a bare store root, open as before." Lines 185 and 186 say it again: "`pause`, `resume`, `cancel` and
  `status` on a bare store root open as before." They still open through `stores::open`. Ahead of it, and behind
  `stores::main_files` and `drop_logs`, which print their own causes first, they run the reads over each pair that a
  start reads, the spool's among them. Where a read speaks, the word prints its refusal at status 1 and opens no store.
- The same file, lines 158 and 159: "behind the fixed reason the line holds the clause of a newer store, or for `status`
  on a service's data directory the refusal, which names an entry." And lines 175 to 177: "behind the fixed line each of
  the four words prints the clause of a newer record store, and `status` on a service's data directory prints the
  judgment's refusal." Behind the fixed line the reads' refusal stands too, for each of the four words, and it names a
  main file.
- `429-a-word-finds-its-service-by-its-resolved-root-and-prints-the.md`, lines 52 and 53: "A word whose stores do not open
  prints one line on standard error, in one write, at status 1: `tod <word>: the stores did not open`, and behind it, by
  the first that applies:". Its four clauses are of an open that failed. A read's refusal comes ahead of the open and is
  a clause beside those four: the line `tod <word>: the stores did not open: <refusal>`, at status 1. The arm of `main`
  that prints it writes it with `writeln!`, as it did for `status`, so "in one write" is no statement on this line.
- The same file, lines 70 and 71: "The arm of a held root, the arm of `status`'s refusal and the two arms that run a word
  over opened stores keep their bytes." The second is now the arm of each word's refusal. And lines 198 to 201: "behind
  the fixed line a word prints the first clause of this entry's order that applies (the clause of a newer record store,
  under `status` the leftovers' clause, then the cause where an error is at hand), and `status` on a service's data
  directory prints the judgment's refusal." A read's refusal stands ahead of that order for every word.
- `222-the-holder-the-hidden-word-its-three-arguments-and-the-marke.md`, lines 73 to 75: "With the marker in place the
  holder opens the stores of the drill's world under the directory alone, at `var/tod/data`: the record store and the
  blob store through `stores::open_on`, with the record store on a clock fixed at the reading it was given, and the sink
  through the hooked form." Behind its checks of the root, and ahead of that open, the holder runs the reads over each
  pair that a start reads. Line 85 says "The holder opens no spool and reads no source." It stands: the reads take the
  spool's files as plain files. The holder runs no `drop_logs`. Where a read speaks it ends at status 1 with no output
  and opens no store.
- `305-a-root-has-one-owning-process.md`, line 52: "Free: the command runs as before, and the lease drops behind the
  command's ports." And line 95: "On a root whose lease is free each command runs as before". On a free root whose stores
  are laid each command now ends at status 1.
- `386-a-start-drops-the-logs-cached-pages-under-a-sole-write-lease.md`, lines 24 to 26: "the producer's
  `IntakeSpool::open` inside it, the drill's `holder` and the recovery driver's `drive` do not run it: each is a second
  handle beside a live one." It stands for the step of that issue. The drill's holder, whose function is now named
  `opened`, runs the three reads, since it is a process of its own with no connection open.
- `367-a-refused-start-and-a-loop-s-fault-print-one-line-that-names.md`, from line 43: "The lines, with the root
  `/r`, behind `tod serve: `:". Its table gains this row:

| Refusal | Line |
|---|---|
| a store's main file and log are of two lives | `stores: /r/var/tod/data/records/store.db: the main file and its log are not of one life (cover); lay the whole directory of one copy`; the same with `stores` and a compartment file's path, with `spool` and `/r/var/tod/data/spool/spool.db`, and with `index` or `tail` in the place of `cover` |

## The cases

Twenty-one cases of `crates/tod-store-sqlite/src/tests.rs`, in the module `a_pair_of_two_lives`, eight of
`crates/tod/tests/serve.rs`, and one in the tests of `crates/tod/src/drill/kill.rs`. S3, S4, S5, S7 and S8 start the
built binary in the form of that file's landed cases, and A21 starts `mkfifo`. No other case of these starts a process,
sends a signal or sleeps. Each laying is an image of whole files, read behind closes and written anew. The three cases of
the log's size limit stand under "Limits". A16 alone keeps a connection open across the call. S5 keeps a descriptor of the
case's own on the log across two words, and S7 across one.

| Case | What it holds |
|---|---|
| A1 | `cover` tells a main file that lacks pages which its log's last commit counts, also with no index file, and one whose last page lacks one byte where no frame names that page |
| A2 | `index` tells a main file that lacks the frames which its index counts as copied, also where the log ends inside a frame; with a count of 0 such a log answers nothing |
| A3 | `tail` tells a main file that lacks the page of the left-over frames, also beside an index of 100 bytes, with no index file, ahead of a frame of other salts (an older first one, another second one), behind a frame that holds the header's salts, and with frames of the generation before on both sides of such a frame; a cut header behind such a frame, and older frames ahead of it alone, answer nothing |
| A4 | sound pairs answer nothing: a kill at rest, between a pass and the next commit, inside a second pass, behind a log that started anew, behind a new log header or a new frame header alone, inside and behind the next pass, with a frame of the generation before behind its last commit frame, with frames of a third pair of salts, with frames of two generations before, a log that names every page past the main file's end, and the pass over those pages. Told are the older main file beside a new header alone, a main file with the image behind the last commit frame, and the last pair without its last page |
| A5 | `cover` leaves the lock page out and counts its two neighbors, at pages of 4,096 and of 512 bytes |
| A6 | a link at the log's name and a main file of 50 bytes answer nothing |
| A7 | a log of three frames is walked at a bound of 3 and not at a bound of 2 |
| A8 | `tail` answers nothing where the first frame of the generation before holds a new page number and size ahead of its old salts and image |
| A9 | `index` judges the frames that its count covers, at counts of 1, 2 and 3 over one main file and at one above the valid frames; an index whose header copies differ, or of other salts, answers nothing |
| A10 | `index` and `tail` each judge a log of 300 frames, two pieces and two pages: the sound pairs answer nothing, and an older image of the higher page or the lower page's image in its place is told; a failed commit's frames that begin with the second piece silence `tail`; behind a pass over the new generation an older image of page 1 is told |
| A11 | `tail` passes a page by that the main file does not hold |
| A12 | the valid frames end at a frame of another checksum, salt, image or page 0, and at the last commit frame; a header that fails its checksum leaves none, and one of another magic or page size gives no walk |
| A13 | at pages of 8,192 bytes `index` and `tail` answer nothing where a kill cut the page, and tell a front ahead of a rest that no such kill leaves |
| A14 | `tail` answers nothing behind the frames of one failed commit or of two that a shorter commit cut, behind a failed commit that continues the chain, beside the end of a failed commit alone, and behind a frame whose image was partly replaced, the page's last or an inner one; the engine's recovery reads the same mark in each pair of the last three states as in the sound pair |
| A15 | the answer is the first word that speaks, where two or three of the reads speak |
| A16 | a log of 0, 31 or 32 bytes beside a live connection answers nothing, and the connection's locks stand |
| A17 | a log of 2^20 whole frames by its length is read, and `cover` tells its laying; a log of one frame more answers nothing |
| A18 | at pages of 65,536 bytes, which the main file's header names by the word 1, the sound pairs answer nothing, one of them with a page cut at byte 61,440, and `index` tells its laying and a page with a byte that no image holds |
| A19 | at pages of 4,096, 8,192 and 16,384 bytes `index` and `tail` answer nothing where one kill or two cut the page at its quarters, also where the pass skipped an image, and the engine recovers the newest image; each tells an earlier front ahead of a later part, and a byte that no image holds |
| A20 | an index of mode 0000 ends the call, over a pair at rest and over a laying that `tail` tells; a user whom the mode does not bind reads the laying as told |
| A21 | a name that holds a link to the checked file, another file of the same bytes or a pipe at the open answers nothing |
| S1 | a start and `wire::judged` refuse the record store, the registered compartment and the spool, each by `cover`, and the data directory holds the same files with the same bytes behind both |
| S2 | over a root with all three laid, the refusal names the compartment, then the record store, then the spool, as each log ahead is taken away |
| S3 | `status`, `pause`, `resume` and `cancel` of the binary each refuse the record store and the registered compartment by `cover` with one line at status 1, and the data directory holds the same files with the same bytes behind each word; over a sound root whose record store's log holds frames each word answers as before |
| S4 | the drill's holder over a marked root whose record store is laid ends at status 1 with no output, and the data directory holds the same files with the same bytes |
| S5 | over a laid record store whose log the case holds open, `status` and `pause` of the binary each answer the line of `drop_logs`, `no sole lease stood on`, and change no file; behind the close of that descriptor each answers the reads' refusal by `cover` |
| S6 | `setup::judge` over a sound root, with a function in the place of `read_pair` that answers `index` for the record store's main file or `tail` for the spool's, answers the refusal with that word, that file's path and the reason `stores` or `spool` |
| S7 | over a root whose spool alone is laid and whose record store's log holds frames, `pause`, `resume` and `cancel` of the binary each end at status 1 with the refusal of `wire::judged` over the same root, also for the root's relative path, and the data directory holds the same files with the same bytes behind each word; while the case holds the spool's log open, `pause` answers the line of `drop_logs` for the spool |
| S8 | over a sound root whose spool's log holds frames each of the three words answers as before and keeps the spool's bytes, and `wire::judged` then takes the root |
| `the_holder_opens_no_store_where_a_read_speaks_for_a_compartment_file_or_the_spool` | the drill's holder refuses where the read speaks for a compartment file alone or for the spool's main file alone, and holds its task over the same root where no read speaks |

## Limits

- **Two measured kinds of laying pass the three reads.** The last copy's record store file beside the log of a life
  killed between a pass and its next commit, with no left-over frame and the index file gone: the start comes up
  `healthy` with that life's event gone (2 layings of 2). A newer main file at a kept size beside a log with no
  left-over frame: the same (5 of 5).
- **Two measured layings of a newer record store file pass the three reads.** An outside measurement of 22 December on
  this change's production code laid, twice, a newer record store file beside the logs of the copy before the last.
  Every one of the three reads passed each laying: `tod status` ended at status 0 and the start came up `healthy`, with
  9 of 17 and 21 of 41 handled events gone. The put-back's rule forbids the laying. This change adds no further read: a
  read over the record store's table, in a ticket of its own, tells both (see "What waits").
- **One measured laying beside a log with exactly one left-over frame passes the three reads.** An outside measurement
  of 22 December on this change's production code laid a newer record store file alone beside the last copy's log with
  exactly one left-over frame. It passed the three reads in 3 runs of 3, and one of the three starts came up `healthy`
  over a record store whose own check fails. A read over the record store's table, in a ticket of its own, tells it.
- **What the narrower rules of `tail` and `index` no longer tell.** Each count here comes from one run of a scratch
  harness of a session of this change. None is an acceptance row, and none is a detection rate, since some of the
  layings are pairs that a sound life leaves too.
  - The chain of checksums and the cut page, as round 1's fix built them, against the draft. Behind a writer that rolls
    back a third of its spilled transactions: of 1,963 layings behind a kill the draft told 644 and that fix 575; of
    8,606 copied layings, 4,270 and 4,092. With no rollback each told 4,591 of 8,614. The frames of a rolled-back
    transaction behind the last commit of the generation before break the chain, which silences `tail`.
  - The compare by bytes and the last older transaction, as round 2's fix built them, against the head before it. The
    same writer: of 1,953 layings behind a kill that head told 617 and this form 533; of 11,505 copied layings, 5,574
    and 5,146; with no rollback, of 11,500, 6,370 and 5,890. A second writer of short lives and large transactions: of
    9,166 layings, 1,781 and 1,058. That writer's logs often hold few transactions of the generation before, and the last
    of them is no witness here. The compare by bytes alone, in two runs of its own, told each laying that the head before
    told: 597 behind a kill and 5,574 copied ones. So the misses come from that transaction.
- **A refusal with no loss measured.** The spool's main file of the last copy beside the standing log is refused; 2
  starts of 2 over that laying came up whole before this change.
- **Behind a power cut,** by reading and not measured, `tail` and `index` can speak on a pair that the engine recovers. The
  parts of a page that a pass wrote can reach the device in any order, so a main page can hold a later image behind an
  earlier one, which no kill of a process leaves: the rule of "A page that a kill cut" covers the system's cache alone.
  `tail` then judges the page under a left-over frame. `index` judges it where the index file stands on the device with a
  copied count above 0 under the log's salts, which the engine never syncs; an absent index or an unusable one silences
  it. A damaged salt can also end the frames of the generation before ahead of a page's last image, which no checksum
  tells. The specification claims nothing for a power cut.
- **What a checksum tells.** A left-over frame that continues the chain is whole behind the frame ahead of it. That is no
  proof that the engine counted it or that a pass copied it, which is why the last older transaction is no witness.
- **A log that `journal_size_limit` cut.** Read from the engine's source and not measured: with that limit at 0 or above
  on the connection that makes the first commit of a log that starts anew, that commit can cut the log's end. An
  earlier image of a page can then stand as its last one while the main file holds the later image, and `tail` can speak
  on that sound pair. A cut at the end of that commit leaves no frame for `tail`. No adapter sets the limit, and the
  service's own connections keep the engine's default of none, which reads as -1. One case of each store pins that value
  on the store's own connections, so a change of the setting turns a case red whose message names `tail`:
  `each_handles_log_has_no_size_limit_as_the_tail_read_of_read_pair_takes_it` in `crates/tod-store-sqlite/src/tests.rs`,
  `each_handles_log_has_no_size_limit_as_the_tail_read_of_a_start_takes_it` in `crates/tod-intake-spool/src/tests.rs` and
  `each_compartments_log_has_no_size_limit_as_the_tail_read_of_a_start_takes_it` in `crates/tod-blob-fs/src/tests.rs`. A
  connection that a caller hands to a store with a limit of its own, or another program, can still set it.
- **A transaction that rewrites a page it spilled.** The engine then writes the frames behind it with zeros in place of
  the salts and the checksum until the commit fills them in. A kill or a rollback ahead of that leaves such frames in
  the log. The walk ends at the first of them, unless the header's first salt is 0 or 1, so the frames of the
  generation before behind it go unread and `tail` passes a laying that they would tell. A zero alone does not say
  which generation wrote the frame, so the walk does not skip it.
- **One transaction of the generation before.** A laying that only the first frame of the generation before or its last
  transaction would tell passes `tail`. So does each laying whose log holds one frame or one transaction of that
  generation.
- **A broken checksum among the frames of the generation before.** It silences `tail`, so a laying beside such a log
  passes that read.
- **What the reads cost.** A store with no log, or with an empty one, costs a few metadata calls. Every other log within
  the bound is read from its first frame, up to its last whole one, and `index` and `tail` then read the pages and the
  images that they compare. The time grows with the bytes of the root's logs and with the count of stores that have
  one. On the roads of `setup::judge` and `leased` the step of issue 386 has just advised the system to drop those logs'
  cached pages, so the reads can come from the device; the drill's holder runs no such step. A compartment's log keeps
  its bytes until a call names the compartment, and the spool's until the next start opens it, so each word on a stopped
  root can walk those logs again, and each start a compartment's, up to 256 MiB for each such compartment.
- **What acceptance line 5 of issue 482 times.** One call of `HostFns::read_pairs` with the system's functions over a
  root's main files, from the return of `drop_logs` to its own return, on a root that a stop of a fed service left. The
  row is the greatest of the timed starts and names their count, the head, the kind of stop, each store that had a log,
  that log's bytes and its valid, copied and older frames, and how much of the main files and of the logs was cached
  ahead of the reads: the advice of `drop_logs` is no proof that a page left the cache. A root with every file out of the
  cache, a repeated read and a root with no log are rows of their own. The time of this call is no statement on the time
  to `healthy`. No figure stands here: the pull request's description holds them.
- **A word's hold of the root's lease.** `leased` runs the reads inside its hold of the data directory's lease, so a word
  on a stopped root holds it longer by their time. A start waits for that lease by `LEASE_TRIES` requested pauses of
  `LEASE_PAUSE`, with no place in a queue, and the figures behind those two constants in
  `382-a-start-waits-for-the-lease-of-its-data-directory.md` were taken ahead of these reads. No hold of a word with the
  reads was measured beside a start, so this file states no size of a log that the wait still covers.
- **A main file that shrinks inside a log's generation,** as in a store with auto-vacuum set. Read from the code and
  not measured: `index` can speak on such a sound pair. No adapter of the repository sets that mode or vacuums.
- **A pass that a reader cuts short.** Read from the engine's source: such a pass skips a page whose last frame stands
  behind the reader's mark, also where an earlier frame below the mark names it, and still raises the copied count to
  the mark. `index` can speak on that sound pair. No handle that a store's own `open` or `create` makes runs such a pass,
  by the rule of issues 161, 291 and 292. A connection that a caller hands to the record store or the blob store keeps
  its caller's automatic checkpoint and can; the service hands none. Another tool's automatic checkpoint beside a live
  reader could too, and constraint C6 of issue 19 lets no other engine open a live store.
- **A copied count that outlives its log.** A writer killed inside the engine's restart of the log, while a peer process
  keeps the index, can leave the old count under the new salts, as the entry of issue 291 states in its limit 9. `index`
  can then speak on that sound pair once the peer has committed frames under that count. The first deployment keeps one
  process a store, so a kill of the service leaves no such peer. The drill's root has two processes, the drill's own and
  its holder. The scripted drill kills the holder behind its report, where it waits outside the engine's restart, and
  opens no store behind that kill. A kill from outside inside that restart, with a later read of that root by a word or
  by the holder's own, can still reach the state.

## What waits

A fourth read, over the record store's table, waits for a ticket of its own. It would tell the first kind of laying
that passes these three, and the measured layings of a newer record store file.
