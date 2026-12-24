# A start refuses a record store whose log and main file hold rows of two lives
Area: Service

A start, `tod status` and each word on a stopped root refuse a record store whose main file and log are not of one
life also where a row of its table shows it and the three plain reads of
`482-a-start-refuses-a-store-whose-main-file-and-log-are-not-of-o.md` are silent. That entry states two kinds of laying
that pass its reads: a newer main file beside an older log, and an older main file beside a later log. In an outside
measurement of 22 December both came up `healthy` with handled events gone. A fourth read, `rows`, compares the rows of
the store's table `record` in the log with the rows of the main file.

*Main file*, *log*, *index*, *pair*, *life*, *pass*, *laying* and *sound pair* are that entry's words, and the pair here
is the record store's (`records/store.db`). *The valid frames* are the log's frames that its walk admits, up to their last
commit frame. *The first commit* is the valid frames up to and with the first commit frame. *The last image* of a page
among some frames is the image of the last of them that names it. The main file *holds* an image where its page of that
number has the image's bytes. Of a page past the main file's end `Pair::strays` answers that it does not differ; the read
takes that answer, and no row is read through such a page. *The table* is `record`, and *a row* is its rowid with the
record's three leading values, `kind`, `key` and `version`. The measurement is the outside one above.

A state that the read does not know is silence. A refusal of a sound root repeats at every start and costs more than a
miss of a rare laying.

## Where the read runs

`tod_store_sqlite::read_pair` runs it behind `tail`, where `cover`, `index` and `tail` are silent, and answers `rows` where
an arm refuses. The read takes the main file and the log by the handles that `read_pair` already holds. It makes no copy,
opens no connection, takes no lock and writes no byte. `HostFns::read_pairs` lays the refusal of issue 482 around the
word, so every road that runs the three reads runs this one ahead of the store's first open, and the line reads

    the main file and its log are not of one life (rows); lay the whole directory of one copy

The reader stands in `crates/tod-store-sqlite/src/rows.rs`, a private module of the adapter. Nothing in the adapter read a
b-tree page before: `layout::schema_rows` and `store.rs` read through a connection, which this read may not open. It takes
the main file's header, the valid frames and `Pair` from `read_pair`, and `Run` gains one count, `first`, its frames
through the first commit frame. No rule of the three reads changes.

## What the read knows

The forms are those of the engine's document, https://www.sqlite.org/fileformat2.html.

- **Ahead of any row** the main file's header holds a page size of 4,096 bytes, the text encoding 1 (UTF-8, bytes 56 to
  59) and the layout number 4 (the user version, bytes 60 to 63), which is the adapter's `LAYOUT`. At that layout the table
  is a rowid table whose rows open with `kind`, `key` and `version`. A constant assertion ties the read to the number 4, so
  a later layout step does not compile until this read is looked at again.
- **A leaf reads** where it is a table leaf (type byte 13) and each cell's pointer and its two varints, the payload's size
  and the rowid, lie inside the page.
- **A row of the table** is a cell of a leaf that reads whose record opens with an integer (serial types 1 to 6, 8 and 9),
  a blob (an even type from 12) and an integer. The record's header and these three values lie inside the payload, inside
  its first 489 bytes and inside the page. The format keeps that many bytes of a spilling payload in a leaf of this size,
  and the longest key is a source's name of at most 256 bytes, so the read follows no overflow chain. The rows of the
  schema table and of `meta` open otherwise and are passed by.
- **The log's rows** over some frames are the rows of the last image of each page that is a table leaf. Where two such
  images hold one rowid, the row is taken once, at its higher version: a balance can move a row to another page and leave
  the page that it left standing in the log.
- **The main file's row of a rowid.** Page 1 is the schema table's leaf, with its b-tree header behind the file's 100-byte
  header. Its row whose first value is the text `table` and whose second is the text `record` holds the table's root page
  as its fourth value. From the root the read goes down at most 16 pages (`LEVELS`): on an interior page (type byte 5) into
  the left child of the first cell whose key is not below the rowid, else into the right-most child; on a leaf to the
  cell of that rowid. The row is *found* where the leaf reads and that cell is a row of the table. It is *absent* where the
  leaf reads and no cell holds the rowid. It is *unread* in every other case: a page that the file does not hold whole, a
  page that is no table page, an interior page with a cell outside the page, more pages than the bound, a leaf that does
  not read, a cell at the rowid that is no row of the table.
- **The pages read for a row** are page 1 and the pages from the root to the leaf.

## The two arms

**The first arm** takes the log's rows over all valid frames. It refuses where the main file holds one of them, found with
the same `kind` and `key`, at a higher version. Its ground: a pass copies images of the log into the main file and nothing
else writes the main file, so a sound main file holds no row ahead of its log.

**The second arm** takes the log's rows over the first commit. A row is *odd* where it is found with the same `kind` and
`key` at a version more than one below its own, where it is found under another `(kind, key)`, or where it is absent and
its own version is above 1. An odd row is *judged* where no page read for it holds an image of the valid frames or is the
edge; else it has *no verdict*. *The edge* is the lowest page above page 1 that the valid frames name and whose page in
the main file holds none of its images. The arm refuses where a row is judged and no row of the first commit is unread. A
row with no verdict leaves the arm free to refuse on another row. An unread row silences the arm, also where a page read
for it is the edge. The edge and a page's images are looked at only where a row is odd.

Its ground: the store deletes no row and names no rowid, and a commit raises a row's version by one (`INSERT`, `UPDATE` and
`UPDATE_KEPT` of `crates/tod-store-sqlite/src/store.rs`; the port admits one put of a key in a transaction). So a row of the
first commit stands at most one version above the state ahead of the log, or is new at version 1.

The edge binds the second arm alone. The first arm reads a row through whatever page stands ("Limits" names the states
in which that can speak on a sound root).

`rows::read` answers five counts, taken over every row, and `read_pair` makes the word from them: the rows found by the
first arm under their own `kind` and `key` (`found`), the rows ahead (`ahead`), the odd rows (`odd`), the odd rows with no
verdict (`unjudged`), and the unread rows of the first commit (`unread`).

## The grounds of the bound

Inside a pass the main file is a mix of two states, and the compare of rows is exact only where nothing of the log is
copied. In the measurement, kills aimed at a write of a pass left sound roots on which a row of the first commit reads odd.
Each ground below is worded as read or as seen on another engine, and none was run here.

- **The order of a pass.** Read in the checkpoint loop of the bundled engine, SQLite 3.54.1: a pass copies each page's last
  image in rising page number, with one write a page.
- **Every pass is whole.** Read in `291-a-handle-runs-every-checkpoint-itself-and-each-copies-every.md`: every pass of a
  handle copies every frame or none. So the pages that a pass reached hold an image, up to the one that its kill may
  have cut. Where that one lies above page 1 it is the edge, but on the roads of "A second cut page" under "Limits".
- **Every image counts.** Read in `validate` of the adapter: a raise of the form level commits ahead of the pass over the
  log that the open found, and so does a pending layout step of a store below layout 2. A page that an earlier pass copied
  can then stand under a later image, so the bound counts every image of a page and not its last one alone. Issue 493 says
  this of every pending layout step. For a store at layout 2 or 3 it does not hold: there `validate` empties a filled log
  ahead of the step.
- **The pages read, and not the whole log.** Read in the engine's `balance_nonroot`, and seen on another engine: a balance
  can write a sibling leaf back with the bytes that it had. A sound main file at rest can then hold images of its log, and
  so can an older main file under a laying. A bound over the whole log would let one such page silence every row, so the
  bound is taken over the pages read for the row.

## The fact by which the first arm tells

A check that reads a source and ends well commits that source's row, an empty check too. So a service that ended one
such check behind the copy has written the row of its source again, and the newer main file holds it ahead of an older
log that names the row's leaf. The landed case `health_tells_a_checked_quiet_source_from_a_stale_or_unreadable_one` of
`crates/tod-kernel/tests/verbs.rs` is red where an empty check stops writing the row.

## States the read does not know

Each is silence, and the store's own open judges the pair as before.

- **At the header:** another page size, another text encoding, another layout number. The number is the main file's, so a
  store that a pending layout step has yet to reach is passed. A compartment's file and the spool's hold the layout number
  1 and no table `record`, so they stay under the three reads.
- **No root:** page 1 is no table leaf, does not read, or holds no row of the table `record`.
- **An unread row of the main file:** the first arm passes it by, and the second arm is silent.
- **A leaf image of the log that does not read** holds no row.
- **A read error** ends the read. A case of this form cannot lay one.
- **A log with no valid commit frame** holds no row for either arm. No plant can turn a row of it, so it has no case.

A child pointer to a page past the main file's end leaves the row unread. In a laying with one row ahead that has no case:
with the check of the page's number taken out, the read meets a read error, which is silence too, so both builds answer the
same. Beside a second row ahead the two builds differ, and R6 holds that.

## Two forms that are no part of the read

- **The first arm by the engine's own reads.** The engine would open the log over a copy of its main file and give the rows
  by a query. It needs a copy of the files and a connection ahead of the store's open, and this read has neither.
- **The engine over the pair as laid, as a judge.** Its own check of the opened pair would answer. By reading and not
  run, a laying whose pages fit each other can pass such a check with rows gone, and the open would run over the files
  that the refusal must leave as they are.

The measurement's rows for both forms stand in the description of the pull request. The case J1 uses the engine as the
judge of the read's counts, over scratch copies and in test code alone.

## The sentences of issue 482's entry

`482-a-start-refuses-a-store-whose-main-file-and-log-are-not-of-o.md` keeps its bytes. Each sentence below stands whole,
with what holds now.

- Under "What the function reads": "`tod_store_sqlite::read_pair` takes the path of a main file and answers the word of the
  first read that speaks, in the order `cover`, `index`, `tail`, or nothing." The order now ends with `rows`.
- Under "The three reads": "Every other state answers nothing, and the store's own open judges it as before:". For the
  record store `rows` stands between: a state on which the three reads are silent answers nothing where `rows` is silent
  too.
- Under "Limits": "Two measured kinds of laying pass the three reads. The last copy's record store file beside the log of a
  life killed between a pass and its next commit, with no left-over frame and the index file gone: the start comes up
  `healthy` with that life's event gone (2 layings of 2). A newer main file at a kept size beside a log with no left-over
  frame: the same (5 of 5)." They still pass the three reads. The second arm refuses the first kind where a row of the
  log's first commit is judged and none is unread. The first arm refuses the second kind where the newer file holds a row
  ahead.
- Under "Limits": "Two measured layings of a newer record store file pass the three reads. An outside measurement of 22
  December on this change's production code laid, twice, a newer record store file beside the logs of the copy before the
  last. Every one of the three reads passed each laying: `tod status` ended at status 0 and the start came up `healthy`,
  with 9 of 17 and 21 of 41 handled events gone. The put-back's rule forbids the laying. This change adds no further read:
  a read over the record store's table, in a ticket of its own, tells both (see "What waits")." That read is the first arm,
  and the refusal's word is `rows`. The put-back's rule stands.
- Under "Limits": "One measured laying beside a log with exactly one left-over frame passes the three reads. An outside
  measurement of 22 December on this change's production code laid a newer record store file alone beside the last copy's
  log with exactly one left-over frame. It passed the three reads in 3 runs of 3, and one of the three starts came up
  `healthy` over a record store whose own check fails. A read over the record store's table, in a ticket of its own, tells
  it." The first arm is that read.
- Under "What waits": "A fourth read, over the record store's table, waits for a ticket of its own. It would tell the first
  kind of laying that passes these three, and the measured layings of a newer record store file." It waits no longer. The
  second arm is for the first kind, and the first arm for the measured layings.
- Under "Where the function stands": "The reads know the engine's three file forms and no table or schema, so one function
  serves the three stores, and a copy in each adapter would be the same code three times." It holds for `cover`, `index` and
  `tail`. `rows` knows the record store's table at the layout number 4 and is silent on the two other stores, so one
  function still serves the three.

## The cases

R1 to R8, J1 and one case of the order stand in `crates/tod-store-sqlite/src/tests.rs`, in the module
`the_rows_of_the_table` inside `a_pair_of_two_lives`. S9 stands in `crates/tod/tests/serve.rs`.

| Case | What it holds |
|---|---|
| R1 | the first arm refuses a newer main file beside each of three older logs, by a row in its leaf, by a row that overflows and by a row with a key of 256 bytes, at versions of two bytes; each older pair answers nothing at rest and behind a whole pass |
| R2 | the second arm refuses by one judged row: two versions above the main file's, absent from the main file at version 2, or under another key or another kind at the rowid; a new row at version 1 answers nothing |
| R3 | no state of a pass is refused, over a log whose later commit spreads a leaf's rows over its siblings, also where page 1 keeps its old image; in one state at least a row reads odd with no verdict |
| R4 | a row read through an earlier image of its leaf has no verdict, and the arm still refuses by a judged row beside it; behind an image of page 1 no row has a verdict |
| R5 | a leaf that a kill cut behind its cell pointers, in a pass over two commits, is the edge, and the row that reads absent through it has no verdict |
| R6 | each state that the read does not know is silence, one edit a state, and so is a tree of 17 pages from the root to the leaf where one of 16 is read; an unread row leaves the first arm to another row and silences the second arm, also where its leaf is the edge |
| R7 | a store of 8,192-byte pages is passed |
| R8 | a rowid in two leaf images of a log is taken once, at its higher version, on whichever page that stands |
| J1 | over 8 seeds of three lives and twelve pairs each, the read and the engine count the same rows found, ahead and odd, and no sound pair is refused |
| `the_answer_of_tail_stands_ahead_of_rows` | over a pair that `tail` and the first arm both tell, the answer is `tail` |
| S9 | a start, `tod status` and `tod pause` refuse a newer record store file beside the log of an earlier write of the source's row, each by `rows`, and change no file of the data directory |

## Limits

- **The first arm** tells a laying only where some row of the log's leaf images was written again behind the copy. It
  reads through the edge, so through a page that a kill cut it can speak on a sound root, as read in the engine's source
  and run by nobody. The cut falls at or inside the bytes of one row's version, and the old bytes there make a higher
  number. Two such states: a cut at one byte position at a version's carry, with the cell in place; and a cut at the
  first byte of the version of a cell that an update moved back inside its old slot, where the old byte is another
  column's. A cell that a balance brought into the leaf has the second state as well. An operator meets the refusal at
  each start, and it changes no file of the root. The edge does not bind this arm, by a ruling of the lead of 24
  December: it would give up every laying whose log names no page below the row's own leaf. The outside rows on the
  change's head are the measure of these states.
- **The second arm** passes a laying whose first commit holds no odd row. It also passes one where each odd row is read
  through a page of the main file that holds an image of the log, by a pass of its own life or by equal bytes, or through
  the edge. So it passes a log that names no page below the odd row's own leaf.
- **A second cut page.** A sound main file can hold a cut page above the edge on two roads, each read and not run: two
  kills, each inside a pass's write of a page, with a commit of `open` between them; or a failed commit's frames that no
  pass copied and one such kill. On a third road, read and not run, the second kill needs no write of a page: the first
  life's log names no leaf of `meta`, since its clock stood behind the stored mark, and the commit of `open` between the
  kills writes that leaf, which is then the edge below the cut page. The second arm can then speak on that sound root.
  An operator meets the refusal at each start, and it changes no file of the root.
- **A cut inside page 1.** Page 1 is never the edge. By inference and not run: a pass over the pages of a layout step can be
  cut inside the schema's row of the table, ahead of the root page's number. An old byte can then name another page as the
  root, and a row can read absent through it.
- **A log of a later layout.** The layout number is the main file's alone. By inference and not run: a later binary that is
  killed behind the commit of a layout step and ahead of its pass leaves the number 4 in the main file and a later one in
  the log. Where that step gives the rows new rowids, this read can refuse the root. The open of this binary refuses it as
  well, for its newer layout, so the operator reads another line and not another end.
- **The ground of both arms** holds while a store has one writing connection and a root one owning process, which the first
  deployment's conditions state.
- **What the read holds and costs.** It holds the rows of the log's leaves in memory with their keys, and the pages
  from the root to one leaf. By estimate and not measured, that is about the size of the log's own leaves or a few times it
  where the bodies are short. For its rows it reads at most two images of each named page, one for each arm; where a
  row is odd it also compares images with the main file's pages. The rows are looked up in rising rowid order, so
  neighbors share the pages of one path. This file states no time: the pull request's description reports the read
  beside the three plain reads of the same start.

## What waits

- A read for the blob store and the spool beyond the three.
- A stored mark of a life in both files.
- The runbook's lines on the refusal.
