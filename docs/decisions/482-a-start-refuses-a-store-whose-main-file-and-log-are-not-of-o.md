# A start refuses a store whose main file and log are not of one life
Area: Service

A start, and `tod status` on a stopped service's data directory, refuse a store whose main file and log were left
by two lives, by three plain reads of the files ahead of the first open of any store. The engine reads a log by the
log's own header and checksums, so a put-back that lays the main file of one copy beside the log of another was
taken with no word: in an outside measurement such a laying came up `healthy` with a handled event gone, 4 times of
4. The runbook's rule, that a put-back lays the whole data directory of one copy, was the one guard, and this check
stands behind it. In that measurement the three reads told 15 layings of 15, and 8 of 8 of a compartment's or the
spool's file, and refused none of 2,670 sound pairs. It read `tail` over every left-over frame; the form here leaves the
first of them out (below), and the outside seat runs its rows again on this form.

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
  Under a header that fails its own checksum no frame is valid.
- **The left-over frames.** Of the frames behind the valid ones, each that holds the header's first salt is skipped,
  wherever it stands. The frames of the generation before are the others, as long as their first salt is the header's
  less one (wrapping) and their salts are those of the first of them, up to the last commit frame among them. They are
  told by their salts alone. The left-over frames are these frames without the first of them. A whole pass and a log
  that then started anew leave them.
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
- **`tail`** speaks where the main file holds a page that a left-over frame names as neither that page's last
  left-over image nor the image of a valid frame that names it. A page that the main file does not hold is passed by.

**Why no sound pair meets one.** A life's log names every page that the life adds past the main file's end, but the
lock page. A pass raises the copied count only behind its writes of those frames' last images, and a later pass
writes later images alone. A log starts anew only behind a whole pass. The stores' own rule holds the second
sentence: every pass that a handle runs copies every frame or none
(`291-a-handle-runs-every-checkpoint-itself-and-each-copies-every.md` and
`161-every-checkpoint-a-handle-runs-copies-every-frame-or-none.md`).

**Why the first frame of the generation before is left out.** By a ruling of the lead of 22 December, on two grounds.
The first is a state that a kill can leave, by reading and not reproduced. The engine writes a frame's 24-byte header
with one call. At pages of 4,096 bytes the header of frame 170, and of every 512th frame behind it, starts 8 bytes
ahead of a 4,096-byte boundary of the log; at pages of 512 bytes it is frame 490 and every 512th. In a log that started
anew, a kill between the two parts of that write leaves a new page number and size ahead of the old salts and the old
image of another page. The engine drops that frame, and `tail` over it can refuse a sound pair at every start. The
log is overwritten from front to back, so only the first frame of the generation before can be cut this way. The second
ground holds without that state: this frame is the one whose link to the frame ahead of it cannot be checked, since the
new generation has overwritten that one, and a frame whose page number no check can tie to its image is no witness against the
main file. A refusal of a sound store costs more than a miss of a rare laying: it repeats at every start, and the
operator then lays an older copy over a store that had lost nothing.

**What is silence.** Every other state answers nothing, and the store's own open judges it as before:

- no log, or one shorter than its header; a log header without the magic or without the main file's page size;
- a main file shorter than its header, or with a page size that is none of the engine's;
- the main file's, the log's or the index's name holding another kind of file than a regular one;
- a log of more than 2^20 whole frames by its length, judged ahead of the walk;
- any read error, which ends the call.

With no valid commit frame `cover` and `index` are silent, and `tail` reads the left-over frames as elsewhere. That
covers a log of its header alone and a header that fails its checksum. No index, one shorter than 136 bytes or one
that fails its two conditions silences `index` alone.

**The bound.** 2^20 frames is the constant `PAIR_FRAMES`, and the walk takes its bound as an argument. A life of the
record store or of a compartment leaves fewer: at most about 500,800, by 256 MiB of log and one transaction at
512-byte pages.

**A name of another kind.** Behind the silence each store's own open refuses such a log or index. The record store's
open answers `NotRegularFile`. The spool's open answers `Failed` at the step that reads the log's entry, and `judge`
refuses an index of another kind ahead of it. The blob store answers `NotRegularFile` at the first call that names
the compartment: for the registered compartment that is the start's own read of the blob of no bytes, and for every
other compartment it is a later call, so such a start comes up. A main file's name of another kind is refused by
`judge` ahead of the reads.

**A log header that fails its checksum.** No frame is valid, and `tail` still reads the left-over frames. The first-use
step of `455-the-first-use-step-requires-a-whole-log-header-at-each-count.md` refuses such a header too. For the
record store, the spool and the registered compartment that step runs inside the start, so a silent `tail` would change
the line that an operator reads and not the end of the start. For every other compartment the step runs at the first
call that names it, so there `tail` refuses a start that would otherwise come up.

## Where the function stands

The blob store's and the spool's files are read by a function of the record store's adapter. The reads know the
engine's three file forms and no table or schema, so one function serves the three stores, and a copy in each
adapter would be the same code three times. `291-a-handle-runs-every-checkpoint-itself-and-each-copies-every.md`
says, at line 23, "adapters share no code". That stands: no adapter calls another, none gains a dependency, and the
service, which holds all three, hands each main file to the one reader. The service's crate gains no reader of the
engine's file format.

`read_pair` calls the adapter's landed `checksum`, `whole_header`, `sidecar` and `regular` as they stand and reads
the log in pieces of `PIECE`. Its walk of the log frame by frame, its read of the index by name and its reads of the
main file's pages are its own: `rewrite_prefix` checks no frame and writes each piece back, `index_header` reads
through a handle's registry entry, and `compare` writes the log back.

**It runs only where no connection of the process holds a store's file.** The function opens each file read-only,
reads at offsets and closes inside the call; it takes no lock and writes nothing. A close of any descriptor of a file
drops the process's record locks on that file, the engine's among them, which is the rule of
`386-a-start-drops-the-logs-cached-pages-under-a-sole-write-lease.md` for its own step. Both callers of `judge` meet
it. A test's process that holds a store's handle across a start meets it by the function it hands in: the two full
literals `fns()` of `crates/tod/tests/serve_parts.rs` and `crates/tod/tests/service/root.rs` answer nothing.

## The call and the refusal

`HostFns` gains the member `read_pair`, and `HostFns::system` gives the adapter's function. `setup::judge` calls it
for every compartment file, the record store's main file and the spool's, in that order, behind the release of
`drop_logs` and ahead of `stores::open_on`. `tod load concurrent` and `tod drill` hand the system's functions to the
set-up, so the reads run there too, on roots that those words made.

At the first answer `judge` returns a `Refusal`. Its reason is `spool` for the spool's main file and `stores` for
every other, its entry is the main file's path, and its text is

    the main file and its log are not of one life (<read>); lay the whole directory of one copy

`<read>` is the word that the function answers, and `judge` matches on none by name. A start then ends as every
refused start does: the health file reads `unhealthy` with the reason, standard error takes the line
`tod serve: <refusal>`, and the status is 1. `tod status` on a stopped service's data directory reaches the same
`judge` and prints `tod status: the stores did not open: <refusal>` at status 1. The spool's line for a log that
cannot be emptied (code 11) keeps its bytes: a laying that a read tells is refused ahead of the spool's open.

A refusal opens no store and changes no file of the data directory. The operator lays the whole data directory of one
copy and starts again.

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
  back, release, open." At `judge` the order is lease, advice, read back, release, the three reads, open. The other
  road, `leased` of `crates/tod/src/main.rs`, runs no read and keeps the order as written.
- `367-a-refused-start-and-a-loop-s-fault-print-one-line-that-names.md`, from line 43: "The lines, with the root
  `/r`, behind `tod serve: `:". Its table gains this row:

| Refusal | Line |
|---|---|
| a store's main file and log are of two lives | `stores: /r/var/tod/data/records/store.db: the main file and its log are not of one life (cover); lay the whole directory of one copy`; the same with `stores` and a compartment file's path, with `spool` and `/r/var/tod/data/spool/spool.db`, and with `index` or `tail` in the place of `cover` |

## The cases

Eight cases of `crates/tod-store-sqlite/src/tests.rs`, in the module `a_pair_of_two_lives`, and one of
`crates/tod/tests/serve.rs`. No case of these signals a process, sleeps or holds a lock in real time; each laying is
an image of whole files, read behind closes and written anew.

| Case | What it holds |
|---|---|
| A1 | `cover` tells a main file that lacks pages which its log's last commit counts |
| A2 | `index` tells a main file that lacks the frames which its index counts as copied |
| A3 | `tail` tells a main file that lacks the page of the left-over frames, also beside an index of 100 bytes, and behind a frame that holds the header's salts |
| A4 | nine sound pairs answer nothing: a kill at rest, between a pass and the next commit, inside a second pass, behind a log that started anew, inside the next pass, with a left-over frame that no commit covers, with a frame of a third pair of salts, with frames of two generations before, and a log that names every page past the main file's end |
| A5 | `cover` leaves the lock page out, at pages of 4,096 and of 512 bytes |
| A6 | a link at the log's name and a main file of 50 bytes answer nothing |
| A7 | a log of three frames is walked at a bound of 3 and not at a bound of 2 |
| A8 | `tail` answers nothing where the first frame of the generation before holds a new page number and size ahead of its old salts and image |
| S1 | a start and `wire::judged` refuse the record store, the registered compartment and the spool, each by `cover`, and the data directory holds the same files with the same bytes behind both |

## Limits

- **Two measured kinds of laying pass the three reads.** The last copy's record store file beside the log of a life
  killed between a pass and its next commit, with no left-over frame and the index file gone: the start comes up
  `healthy` with that life's event gone (2 layings of 2). A newer main file at a kept size beside a log with no
  left-over frame: the same (5 of 5).
- **A refusal with no loss measured.** The spool's main file of the last copy beside the standing log is refused; 2
  starts of 2 over that laying came up whole before this change.
- **Words that run no read.** `pause`, `resume` and `cancel` on a stopped root, and `status` on a root that is no
  service's data directory, open their stores by `stores::open` as before.
- **Behind a power cut,** by reading, `tail` can speak on a pair that the engine recovers: a main page torn under a
  left-over frame. The specification claims nothing for a power cut.
- **One frame of the generation before.** A laying whose log holds exactly one such frame passes `tail`, and so does a
  laying that only the first such frame would tell.
- **A main file that shrinks inside a log's generation,** as in a store with auto-vacuum set. Read from the code and
  not measured: `index` can speak on such a sound pair. No adapter of the repository sets that mode or vacuums.
- **A pass that a reader cuts short.** Read from the engine's source: such a pass skips a page whose last frame stands
  behind the reader's mark, also where an earlier frame below the mark names it, and still raises the copied count to
  the mark. `index` can speak on that sound pair. No handle of an adapter makes such a pass, by the rule of issues 161
  and 291. Another tool's automatic checkpoint beside a live reader could, and constraint C6 of issue 19 lets no other
  engine open a live store.

## What waits

A fourth read, over the record store's table, waits for a ticket of its own. It would tell the first kind of laying
that passes these three.
