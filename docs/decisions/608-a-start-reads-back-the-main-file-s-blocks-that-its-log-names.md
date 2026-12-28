# A start reads back the main file's blocks that its log names
Area: Service

This entry adds one read to the start of "A start keeps a whole store and tells a lost pass"
(`564-a-start-keeps-a-whole-store-and-tells-a-lost-pass.md`), behind that entry's last judgment. Entry 564 keeps its
bytes. "The sentences of entry 564" quotes each of its sentences that this entry narrows, with what holds now.

*The step* is `stores::drop_logs`. The step's files are those of the compartments, the record store and the spool; the
read back serves the compartments' alone. *An advised store* is a store whose main file and log the step advised: every
store that it held, where it ends with no refusal. *A named block* is a block of 4,096 bytes of a main file, by offset,
that begins below the file's end and holds a page that a frame of the log names. *The read back* is this entry's read;
entry 564's words "read back" mean the second look at a lease.

## The reason

Behind a kill, the step asks the kernel to drop the cached pages of each store whose log holds bytes, and the reads
judge the pair from the volume, but for a page that the advice left in the cache (entry 564, "The advice"). The same
start then needs blocks of those main files one by one. A compartment's first use copies its log's frames of 512 bytes
into blocks of 4,096 bytes, and the kernel reads each such block ahead of the first write into it: a single read of 0.38
to 0.57 ms, for about 112 blocks in each 1,000 events of 512 bytes. No store loses a byte by it. The start waits.

**First figures, of one host** (aarch64, Linux 6.18, one XFS volume on a network block device, one to three runs a cell,
measured outside the repository at `1336a6f62aa1`): the time from the spawn to the first healthy line, in ms. *A whole
read* is a scratch form that reads each advised main file whole at the step's end. No row is of the form of this entry.
Another scratch form, which puts the copy off, left the logs above 1.1 MB in these rows. It shares the column of the
build before this entry, since the two start alike on equal bytes.

| State behind a kill, by the compartment's log | The build before this entry | A whole read |
|---|---|---|
| 1.1 MB, main files of 81.8 and 107.9 MB | 1,140; 1,147 | 724 |
| 16 MB | 2,128 | 511; 555 |
| 250 MB | 6,587 to 7,051 | 5,220; 5,210 |
| 250 MB, a compartment file of 834.5 MB | 8,065 | 11,456 |

On the same files, the build before this entry takes 370 ms at 1.1 MB (647 reads) for the copy into blocks that the file
held, 1,810 ms at 16 MB, about 3,000 ms at 250 MB and 3,800 ms on the long file (7,068 reads). The health board's first
figures take 30 to 670 ms.

**A second case,** at `c68eefe9b67e` on a scratch form whose log starts anew at a mark, on a root of 50,000 events:

| Frames, and the compartment file they lie on | The scratch form | With a whole read |
|---|---|---|
| 15 MB, thinly on 48 MB | 2,105; 2,742 | 1,180; 1,127 |
| 62 MB, densely on 58 MB | 1,375; 1,401 | 1,771; 1,726, with 98 MB more read |
| 22 MB on 58 MB, densely too | 1,105 | 1,232 |

By arithmetic on these rows, and not by a measurement, a named block that stands in no cache costs the read back at most
about what the copy pays for it, on a kernel with pages of 4,096 bytes. The bound leaves out the blocks between two named
ones; "Limits" says where they cost a read for nothing.

The rows of the built form on a device (box 6 of #608) are read outside the repository, on the head and on its base, and
were owed when this entry was written. Where they stand before this change lands, this entry holds them in a table of
their own, with the two commits measured and the runs and the spread of each cell, and the pull request's description
holds them too. Without them the gain of this form in the time of a start is unmeasured.

## The read back

1. **The place.** `judge_with` of `crates/tod/src/serve/setup.rs` runs it behind a `HostFns::read_pairs` that answers
   nothing and ahead of the stores' open. `read_pairs` is the last judgment, so every read that judges a pair has ended.
   Two reasons put it ahead of the open and of the engine's own recovery there:
   - A read behind the advice loads from the volume each page that the advice dropped. A page that the advice left in the
     cache (dirty, under writeback, locked or held elsewhere), or that a judging read brought back, is taken from the
     cache and stays as it is. So each later read of a main file sees the same bytes with the read back as without it.
     Nothing here checks what the cache holds.
   - The place behind the open costs a guarantee. The read back's descriptors would close while the engine holds the
     record store and the spool, and a close of any descriptor of a file drops the process's record locks on that file.

   Inside the step, a word that takes the step alone would run the read back too, and `read_pairs` would read the pages
   that it brought.
2. **The stores.** `stores::drop_logs_advised` and `HostFns::drop_logs_advised` are the step with a list for an answer:
   at `Ok`, the main file of each advised store, and an empty list where `sole` answered `Ok(None)` or no store was held.
   `stores::drop_logs` and `HostFns::drop_logs` keep their signatures and their answers and drop the list. A start that
   the step or `read_pairs` refuses reads nothing back.
3. **The blocks.** `stores::read_named_blocks` opens each advised main file and its log by name with
   `tod_store_sqlite::READ_FLAGS` and reads the log's header: the page size at bytes 8 to 11 and the salts at bytes 16 to
   23. Where the page size is 512, it walks the log from byte 32 in pieces of whole frames, each of at most 1 MiB. A
   whole frame of 536 bytes whose bytes 8 to 15 equal the header's salts names the page of its bytes 0 to 3. The first
   frame of other salts ends the walk. A page above 0 names the block `(page - 1) / 8`, and a block at or behind the main
   file's end is left. The named blocks, sorted and without doubles, make runs: a block joins the run ahead of it where
   at most 16 blocks lie between. The walk checks no checksum, since a frame that the engine would not copy costs one
   read.
4. **The read.** `HostFns` gains the member `read_range`, a function of a file, an offset and a length that answers the
   bytes it read. The system's reads the range by offset in pieces of at most 1 MiB and ends at the file's end. The
   member gets each run of each advised store by rising offset, and both descriptors close ahead of the open.
5. **A failed read back** (an open, a read of the log, the member's error) ends that store's read back and nothing else.
   The start goes on to the next store and to the open. No line tells of it, since the set-up speaks only to refuse.

The read back judges nothing, refuses nothing and writes no file. The record store's and the spool's pages are 4,096
bytes long and fill their blocks, so their copy reads no block ahead of its write, and they get no read back.

The words `status` and `replace-spool` on a served root pass `judge_with` through `wire::judged` and read back as a start
does, under the data directory's lock. *The other branch of `leased`* of `crates/tod/src/main.rs` calls
`HostFns::drop_logs` and reads nothing back: `pause`, `resume` and `cancel` on every root, and `status` and
`replace-spool` on a root that is not served.

**Thin and dense** (expected, not measured). No share of the file ends the read back: at 250 MB, with 59% of the blocks
named, the copy read each block alone. Where the frames name most blocks, the runs are nearly the file, read once by
rising offset. The 98 MB more of the whole read in the second case fit the record store's main file; that is a reading of
the byte counts and no measurement, and this form reads no block of that file. The rows do not tell whether the judging
reads or the copy's own reads bring the main file in at the dense starts. For a named block the form holds under both:
one that stands in the cache costs a copy in memory, and one that does not is a block that the copy would wait for. It
does not hold for the blocks between two named ones; see "Gaps read for nothing" under "Limits".

## The sentences of entry 564

Each sentence stands whole, with what holds now.

- "The order of a start stays the landed one on both roads: the step, `HostFns::read_pairs`, the open." On the road of
  `judge_with` the read back now stands between `read_pairs` and the open. The other branch of `leased` keeps the order
  as quoted. Two sentences of entry 564 on landed files restate that order, and each now holds on that branch alone:
  "The order is lease, digest, read, then for each store read back, advice, read and the cut where it is due, then read
  back, release, `read_pairs`, open." and "The order is the one above, and it is the same on both roads."
- "The timed span ends at the opened stores. A page of the main file that the advice dropped and no read brought back
  comes from the volume when the service's later work asks for it, outside that span." The second sentence still holds
  for the pages of the record store and the spool, and for a compartment's page in no run. A page of a compartment's runs
  that stands in no cache now comes from the volume ahead of the open, inside that span. The figures above end at the
  first healthy line, behind the open.
- "It did not measure a cold start." The rows above measure a start whose step has advised the kernel to drop the main
  files' pages. A start behind a restart of the host, where the files' pages stand in no cache when the step begins,
  stays unmeasured.
- "Each now reads such a log once for its digest and walks it three times." A start, and `status` and `replace-spool` on
  a served root, now walk a compartment's log once more, for its frames' page numbers. A word on the other branch of
  `leased` walks it as quoted.

What the drop serves, in entry 564's words: "The reads then judged a cached main file beside the volume's log: starts
were refused, and earlier events were damaged (#529)." The reads are to judge the volume's main file. They have ended
where the read back begins, so nothing needs the file out of the cache from there on.

## Limits

- **Near 1 MB,** the length that a compartment's log has where no copy is put off, the gain is at most the copy's reads,
  370 of the 1,140 ms. About a tenth of a start is expected, since the judging reads and the health board's count stay.
  Before the step of entry 564 such a start took 101 and 108 ms. The gain is not measured; boxes 6(a) and 6(b) of #608
  hold the rows that settle it. The seconds come with the put-off of a compartment's copy (#600), which has not landed;
  that is a projection from the rows above.
- **The health board's first figures** stay: 30 to 670 ms in the states above. A backlog ten times as long was not
  measured; by the rate of those rows it would cost about 6.6 s.
- **Thin logs** (expected, not measured). Named blocks with more than 16 blocks between them are read one by one. There
  the read back moves the time and saves none. On a kernel of longer pages it can add time.
- **Gaps read for nothing** (by reading, not measured). Where the log's index counts every frame as copied, as behind a
  kill between a whole copy and the next commit, the judging reads can have brought every named block into the cache. The
  copy then waits for no read, and the read back can still read the blocks between two named ones, up to 16 in a gap,
  from the volume. Such a start gains nothing and can be slower. Near 1 MB, where a whole copy runs, a kill can leave
  that state.
- **One walk more.** The read back reads each piece through the first one containing a frame with different salts. If
  every whole frame has the header's salts, the walk reads to the end of the log.
- **Dense logs.** The read back waits for its own reads ahead of the open, where a read ahead by the kernel runs beside
  other work. It can lose that wait.
- **Another page size.** A store whose page is not 512 bytes is not read back. On a file system of blocks longer than
  4,096 bytes its copy pays as before.
- **Another page size of the kernel** (by reading, not measured). The page cache fills by whole pages of the kernel. On a
  kernel of longer pages over a file system of blocks of 4,096 bytes, a named block that stands alone and in no cache
  brings in a whole page, where the copy's write reads one block of the file system. There the read back can cost more
  than the copy pays.
- **A target with no flags.** `READ_FLAGS` is 0 off Linux and on a Linux architecture outside its table. Off Linux no
  start reads back, since `sole` answers `Ok(None)` there. On such a Linux architecture the read back's opens follow a
  link and wait at a named pipe that has no writer. Each start there is refused at the sink, which has no open flags
  either, and that refusal comes behind the read back. On every target the read back opens the names behind the end of
  the leases, and nothing proves that the files are those that the step held.
- **A compartment that no call names.** Its log keeps its bytes, so each start reads its named blocks back again, and no
  copy of that start uses them.
- **Cache pressure** (by arithmetic, not measured). With gaps of 16 blocks throughout, the 7,068 blocks of the long file
  would bring in about 490 MB. Where the runs do not fit in the memory left for the page cache, the kernel can drop
  blocks again ahead of the copy, and the start pays for both.
- **One host.** The figures are of one host and one volume, and the gap of 16 blocks rests on them: at the volume's
  sustained 130 MB a second, 64 KB pass in 0.5 ms, the time of one single read.

## The forms not taken

| Form | What ruled it out |
|---|---|
| A whole read of each advised main file | It loses 3.4 s on the long file and 0.1 to 0.4 s in the dense states of the second case. It costs by the file's bytes and saves by the named blocks, 3.5% of the long file, so no bound on a file's length mends it |
| A whole read of the record store's file alone | About 1.1 s at the sustained rate, for the health board's 0.66 s at 250 MB |
| The kernel's read-ahead advice, `POSIX_FADV_WILLNEED` | It asks the kernel to start the reads and answers no count of bytes, so pages can still be on their way at the open. The form of this entry waits for each run ahead of the next, where the advice could let reads of blocks far apart overlap. On Linux 6.18 one call covers at most the larger of the device's largest request and its read-ahead window: a short run fits in one call, and a longer one takes several, as `read_range` takes one for each 1 MiB. Neither form has a row on a device. Where a row of this form fails its line, the advice over the same runs is the form to weigh next |
| The read back inside the step | `read_pairs` would read the pages that it brought, and every word that takes the step would pay for it |
| The read back behind the open | Its closes would drop the process's record locks on the open stores |

A rule for a dense log, another form of the health board's first figures, a read back on the other branch of `leased` and
a check of what the cache holds behind the advice are no part of this change.

## The cases

| Case | What it holds |
|---|---|
| `a_start_reads_back_the_blocks_that_...` of `crates/tod/tests/serve_parts.rs` | behind a killed child, over its compartment and a copy of it under a second name: the first call of `read_range` stands behind every call of `advise`, `leased` and `read_pair`; the calls name the two main files, one behind the other; the ranges of each hold every block that the case's own walk of the log names |
| `a_start_that_advised_no_store_...` of `crates/tod/tests/serve_parts.rs` | no call where `read_pair` tells a word, where `sole` proves nothing for the last store alone, or where a lease is lost, with the landed refusal of the first and the last; a failed call ends no start; a call that takes the record store's main file away ends the start at the open, with the reason `stores` |
| `the_read_back_takes_the_runs_...` of `crates/tod/src/stores.rs` | over logs laid by hand: the gaps of 16 and 17, a frame of another first salt and of another second salt, a page 0, a double, the main file's end, a falling order, blocks named in two pieces, a frame of other salts ahead of a second piece, a cut frame, a page of 4,096 bytes, a short log, an absent main file ahead of a store that is read, two stores that are both read, one call a store where the call fails, and no call where the log or the main file is absent, a link or a named pipe |
| `the_step_lists_each_advised_store_...` of `crates/tod/src/stores.rs` | the list of two held stores, the empty list where the last log's `sole` answers `Ok(None)`, the one held store where the other's log is empty, and the empty list where both logs are |
| `the_hosts_own_range_read_...` of `crates/tod/tests/serve_parts.rs` | the system's read counts its bytes to the range's end or the file's, over a file longer than one piece, and a range of no bytes makes no read |
