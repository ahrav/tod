# The cleared chunk size and the page cap hold the length bound
Area: Local blob store

This entry stood as "The page cap leaves a chunk's slack under the length bound" until the seventh delta
round, and the eighth delta round, which read the merges of the base and the commits after them, corrected it
in place again. It replaces the page limit of the fifth delta round's C8 in "A compartment's file is checked as the
record store's file is", which set `max_page_count` once at admission to the length bound in pages and read
it back (the sixth delta round's C1, which the decision panel held). The rule: no sequence of acknowledged
puts through a connection the store opened or adopted leaves a compartment's file that a later lazy open or
`adopt` refuses with `Length`. A connection's chunk size (`SQLITE_FCNTL_CHUNK_SIZE`), which `adopt` kept from
the caller, makes the engine round the file up to a whole chunk when a checkpoint truncates or extends it, and
a connection that opens a file with an empty log takes the file's length as its size and commits that size
at its next write, so a rounded tail carries into the next commit and the next connection's chunk rounds it up
again. The sixth delta round's fix left a slack of 2^31 bytes, the largest chunk a C `int` holds, under the
bound and set the cap inside each put's write transaction; the seventh delta round's C3 showed that this
holds for one rounding alone: two store connections in turn, with chunks of 40 KiB and 64 KiB, left 262,144
bytes past the small bound of 261,632 through a second put that takes no page.

The lazy open and `adopt` now clear the main file's chunk size, through rusqlite's safe
`Connection::file_control`, and set `mmap_size` to 0 and read it back, on each connection they check, directly
after the transaction, attachment, file and length checks and before they read whether a log, an index or a journal stands
beside the file (`made`); both are settings `adopt` changes on the caller's connection. A store connection
then rounds the file to no chunk, and the file's length is its page count times its page size. The eighth
delta round's C5 found that the clear, which then ran after the checks, left every refusal between `made` and
the clear, and the refusal at the cap, to give the close checkpoint back on a connection with the caller's
chunk size or memory map: the close's checkpoint sends its size hint (`SQLITE_FCNTL_SIZE_HINT`) before it
reads the interrupt, and the hint rounds the file up to a whole chunk, or under a memory map extends it to the
log's committed size, so a refused `adopt` changed the file's length. The two settings follow the four checks
that refuse before `made`, which keep the close checkpoint held and every other setting as the caller gave it:
the attachment check runs directly after the transaction check, from the connection's database slots with
no statement (the ninth delta round's C5, its place stated by the tenth delta round's C14), so that every connection a refusal releases holds the main file alone, and the file check runs
before any setting, as "A compartment's file is checked as the record store's file is"
states, and the engine answers the chunk control on a memory database with `SQLITE_NOTFOUND`. `mmap_size` is
set by its pragma, which loads no schema, so that the pager's own limit is 0 as well: the pager hands its
limit to the file again when it opens the log or changes the page size, which would undo a limit set through
the file control alone. The case `a_refused_adopt_beside_a_peers_frames_keeps_the_files_length` in
`tests/adopt.rs` adopts a connection with a chunk of 64 KiB, and one with a memory map of 1 MiB, that
`query_only` refuses after a peer's put left frames in the log; on its parent the file of 4,096 bytes stood at
65,536 and at 23,552 bytes after the refusal, and it now keeps its length and bytes.

Admission then refuses as `Length`, after the checks, a file whose length, rounded up to whole pages of its
page size, counts more pages than the lower of 2^31, the bound's page limb, and its byte limb of 2^41 - 512
bytes in whole pages (the ninth delta round's C19, critical; both limbs in whole pages by the tenth delta
round's C5). It then sets `max_page_count` once to the page cap, the byte limb in whole
pages of the file's page size or the page limb less one page, whichever is lower, or to an adopted
connection's own limit where that is lower, and reads the engine's answer: an answer under the cap, or no row,
which an authorizer that ignores the assignment gives, refuses the connection as `Unsupported` at the step
"bound the file's pages" (the seventh delta round's C5). It then reads `max_page_count` back in a fresh
statement and refuses as `Length` an answer past the same bound in whole pages (the tenth delta round's C15),
as the reading below states. The cap is 2^31 - 1 pages at 512-byte and at
1,024-byte pages, 2^29 - 1 at 4,096-byte pages and 2^25 - 1 at 65,536-byte pages. At the layout's 1,024-byte
pages the byte limb binds as before; at 512-byte pages the page limb binds, at one tebibyte. The one page the
page limb's cap keeps free is the one the byte limb's 512 bytes keep free at 1,024-byte pages. The page limb is
checked after the checks because it needs the file's page size, which a statement that loads the schema reads,
and it reads the file's length by its metadata a second time; the byte limb, checked by metadata before that
load, already keeps the engine's count of the file's pages away from 0 at every page size.

The page limb replaces the clamp of the cap to 0xFFFFFFFE of the eighth delta round's C3. The ninth delta
round's C19 found that the byte limb alone left a loss open at that edge: a file of 512-byte pages at
0xFFFFFFFF physical pages, which the byte limb admits, raised a connection's limit back to 0xFFFFFFFF at each
read that found the log empty, a put could then allocate page 0xFFFFFFFF, and the engine's log iterator reads
that page number as its end marker, so the checkpoint skipped the page and marked the log backfilled, and the
last close deleted the log with an acknowledged payload in it. The three fixes before this one each closed one
path at the same edge, a file of 512-byte pages at the engine's 32-bit page limits; the page limb takes the
edge away. With the cap at most 2^31 - 1 pages, the clamp to 0xFFFFFFFE is dead code, and it is gone: the
constant and its `min` in the cap, one code line.

Why the bound holds, read on the bundled engine 3.54.1. A connection is admitted only where the engine's
committed page count for the file is at or under the bound in whole pages, the lower of the page limb and the
byte limb in whole pages of the file's page size, and no statement of a store connection raises that count
past it. Admission reads `max_page_count` back in a fresh statement after it assigns the cap; that
statement's read transaction runs `pagerPagecount`, which raises the connection's limit to the committed page
count, the page count of the log's last commit or, where the log holds none, the file's length with a partial
last page counted, so the answer is the larger of the cap and that count, and an answer past the bound is
`Length`. The pager refuses with `SQLITE_FULL` a page past its limit (`getPageNormal`), so a store commit holds
at most its connection's limit, and three places raise that limit: an assignment of `max_page_count`, which
the store makes once, at the cap, and whose answer is the larger of the cap and the image's last page
(`OP_MaxPgcnt`); the playback of a hot rollback journal, which a compartment's file never runs, since the
lazy open refuses a journal and a file in write-ahead mode keeps none; and `pagerPagecount` at each read, to
a count already committed. A store checkpoint, with the chunk size cleared and the memory map off, sets the
file's length to the log's committed page count in whole pages. So from admission on, every limit, every
commit and every length a store connection leaves stays at or under the bound, for a file whose other
writers keep the duties below. This paragraph replaces the pages step's reading, which bounded the file's
physical page count by admission's metadata read alone: the tenth delta round's C15 found an image in the log
past the page limb behind a main file inside both limbs, which a store checkpoint copied into the file, and
its C5 a file with a partial last page at the byte limb, which the engine counts as a page past the byte limb
in whole pages and a put then grew past the byte limb. Each of the last four rounds found one more way in
which the engine's count differs from a count computed from the file's length, and the read-back takes the
engine's own count. `Bound::holds` compares whole pages on both limbs, the length rounded up to a page
against the lower of the page limb and the byte limb in whole pages, and serves both the metadata check
after the file checks and the read-back; the byte limb's check by raw length still runs ahead of the first
schema load. The bound at 512-byte pages still admits 2^31 pages, one tebibyte.

The case `both_limbs_of_the_bound_at_four_page_sizes` gives the cap and the longest admitted file of both
bounds at 512, 1,024, 4,096 and 65,536-byte pages as literal values; on its parent the cap at 512-byte pages
read 0xFFFFFFFE. The case `a_file_at_the_page_limb_refuses_the_next_allocating_put` builds, under the unit
tests' small pair of 256 KiB less 512 bytes and 256 pages, a file of 512-byte pages extended to 256 pages,
whose reads raise the connection's limit to 256 past the cap of 255; the put that needs page 257 fails as a
full file ahead of its commit, and a new handle reads every earlier payload. On its parent, with the byte limb
alone, the puts filled the file to 510 pages. It replaces `a_file_of_512_byte_pages_at_the_bound_opens`, which
needed a sparse file near 2 TiB and failed on a file system that holds no such file (the ninth delta round's
C17); it now reads the connection's `max_page_count` and bounds the page count by it, at or under the page
limb (the tenth delta round's C10).

The read-back and the whole pages have three cases in `src/tests.rs`, each refused with `Length` through the
lazy open and through `adopt`, with no quarantine and the main file and its log byte for byte as they were.
`committed_growth_in_the_log_past_the_page_limb_is_refused` builds a main file of 512-byte pages inside both
limbs of the small pair whose log's last commit counts more than 256 pages; on its parent the lazy open
admitted it. `a_partial_last_page_past_the_byte_limb_is_refused` builds a file of 1,024-byte pages at 261,632
bytes, 255.5 pages; on its parent both opens admitted it. `a_file_past_the_page_limb_is_refused_at_admission`
pads a file of 512-byte pages to 257 pages (the tenth delta round's C9); the page limb stood on its parent, so
it passed there, and it fails where the page limb is taken out of `holds`. The endpoints of
`both_limbs_of_the_bound_at_four_page_sizes` at 1,024, 4,096 and 65,536-byte pages are the largest whole-page
length under the byte limb, 261,120, 258,048 and 196,608 bytes under the small pair; on its parent one byte
past each was admitted.

The cap is set once at admission, and the engine raises a connection's limit at a read to the file's page
count, so an adopted connection's own lower limit can stand raised after `adopt` returns by two routes: a read
after a peer grew the file's image and shrank it again, and a read that counts a padded tail past the image's
last page. The store's bound holds, since both counts stand under the page limb (the eighth delta round's C4
and the ninth delta round's C6, disputed).

Measured under the unit tests' small bound with the chunk size cleared, over the crate's 66 cases: (a) with
the cap at the bound in whole pages and no slack, every case that checks the length bound and the reads
passes, and two assertions of the slack's own value fail, the oracle of
`a_put_past_the_page_limit_fails_and_the_compartment_reopens` (2^31 - 2^21 - 1 pages) and the check of
`a_put_refused_at_the_cap_leaves_the_compartment_and_a_smaller_put_fits` that the file leaves the slack free
(250,880 bytes used of 261,632); (b) with the cap set once at admission in place of each writing put, every
case passes, the chunked cases included; (a) and (b) together fail the same two assertions and no other.
No case of the rule needs either part, so neither stays: the slack and the per-put statement are gone, and
those two assertions now name the cap at 2^31 - 1 pages and the file at or under the bound. The case that
needs the cleared chunk size is `a_second_chunked_connection_that_takes_no_page_keeps_the_file_under_the_bound`
(with the round's C8), red on its parent at 262,144 bytes; the case that needs the read of the answer is
`a_page_cap_the_engine_skips_is_refused` in `tests/adopt.rs`, red on its parent, where `adopt` installed the
connection.

The bound is `Bound` in `src/file.rs`, private to the crate: production uses 2^41 - 512 bytes and 2^31 pages,
and the unit tests give a handle 256 KiB - 512 bytes and 256 pages. The tests set a real chunk size through `Connection::file_control`,
so no test stands in for the engine's rounding. `a_file_filled_to_the_cap_through_a_chunked_connection_reopens`
fills a compartment through an adopted connection with a chunk of 64 KiB until a put is refused, checkpoints,
finds the file's length equal to its pages, and then a lazy open and an `adopt` each read every acknowledged
payload; `chunked_connections_in_turn_keep_the_file_under_the_bound` fills it through a chunk of 40 KiB and
then one of 64 KiB; `a_put_refused_at_the_cap_leaves_the_compartment_and_a_smaller_put_fits` shows the refused
put's answer; `the_page_cap_follows_the_files_page_size` builds a file of 4,096-byte pages through a plain
connection and reads the cap at 63 pages of the small bound through a lazy open and an `adopt`, where a cap
divided by 1,024 reads 255, and fills it to the cap (the seventh delta round's C9).

The duties of a writer that is no store connection, another program's connection or a peer inside this
process, stated once here and in the crate's durability section: it keeps the file's length and the log's
committed size within both limbs of the bound, in whole pages, at admission and after it. The bound's promise
holds for a file whose other writers keep them. A store connection takes the file's size in whole pages from
the log's last commit, or from the file's length rounded up to a page where the log is empty, commits that
size at its next write and truncates the file to it at a checkpoint, so a size such a writer leaves past the
bound after admission would reach the file through a store checkpoint, and the next admission refuses the
file. With the chunk size cleared a store checkpoint rounds only to a whole page, so the duty in whole pages
is enough (the seventh delta round's C4, widened to every such connection by the eighth delta round's C11,
and to both limbs in whole pages, at admission and after it, by the tenth delta round's C3).

Each return of `admit` and of `release` in `src/file.rs`, with the state of the connection there and what its
close can do to any file: the compartment's file, its log and index, and every database attached to the
connection. A close with its checkpoint held runs no checkpoint on any database of the connection, so it copies
no frame, changes no length and removes no log or index. The attachment check comes second, so from it on the
connection holds the main file alone.

- `InTransaction`, for a transaction or an active statement: the checkpoint is held and every other setting is
  the caller's. The close runs no checkpoint on any database, and a transaction of the caller's that it ends is
  rolled back, which leaves every file's committed pages as they were. A lazy open's connection stands in no
  transaction there.
- `Unsupported` for an attached database: held, with the caller's settings. The close runs no checkpoint on the
  main file or on any attached one, so an attached file in write-ahead mode keeps its length, its bytes and its
  log, whatever chunk size or memory map the caller gave it (the ninth delta round's C5).
- An engine or filesystem error of the file-name read, and `OtherFile`: held, with the caller's settings, and
  the main file alone. The close runs no checkpoint on the file the connection names, this root's or another.
- The length check's metadata error, `ApplicationId { found: 0 }` and `Length`: held, with the caller's
  settings. The close runs no checkpoint, and the log beside a file of 0 or 1 bytes stays.
- A failed clear of the chunk size (`Failed`): held, the chunk size as the engine left it, the memory map the
  caller's. The close runs no checkpoint.
- A failed assignment of `mmap_size`, or a read-back other than 0 (`Failed` or `Unsupported`): held, the chunk
  size 0, the memory map as the engine left it. The close runs no checkpoint.
- A failed metadata read for `made`: `made` stays false and the checkpoint stays held, with the chunk size and
  the memory map at 0. The close runs no checkpoint.
- Every return after `made` is read, from the synchronous level to the cap's answer (the two settings and
  their read-backs, the write check, the locking mode, `temp`, the check transaction, the file checks from
  `ApplicationId` to `Meta` and the engine's errors inside them, the end of the checks, the page size, the
  page limb's metadata read and its `Length`, the connection's own limit, the cap's assignment and answer, and
  the read-back of `max_page_count` and its `Length`):
  the connection holds the main file alone, and its chunk size and memory map are 0. Where `made` is false the
  checkpoint is held and the close runs no checkpoint. Where `made` is true, `release` interrupts the
  connection and gives the checkpoint back; a close that is not the file's last runs no checkpoint. Where
  frames wait, the file's last close syncs the log, sends its size hint where the log's committed size passes
  the file's length, which with no chunk size and no memory map changes nothing, and stops before it copies a
  frame's first page, keeping the log and index; where none wait, it removes the idle log and index, or, where
  the caller set the engine's persistent log (`SQLITE_FCNTL_PERSIST_WAL`) on the connection, or where the
  engine opened the connection read-only, which the write check refuses, leaves both (the ninth delta round's
  C4 and the tenth delta round's C8). The file's length and bytes stay as they were, and no other file is open on the
  connection.
- `admit` returns `Ok`: `install` gives the caller's checkpoint on close back, or the engine's default for the
  lazy open, and installs the connection, with the chunk size and the memory map at 0; a failure of that step
  returns `Failed` with the checkpoint held, and the close runs no checkpoint.
- Ahead of `admit`, `adopt` returns `AlreadyOpen` with the checkpoint held and every other setting the
  caller's, so the close runs no checkpoint; its read and its setting of the checkpoint on close fail for no
  option the engine knows, and a failure there returns `Failed` before the store changed any setting, the
  caller's connection closing as the caller configured it. The lazy open's own connection holds the engine's
  defaults, no chunk size and no memory map, when its setting of the checkpoint on close returns.
- `release` has no early return. Where giving the checkpoint back fails, its result is dropped and the
  checkpoint stays held, so the close runs no checkpoint and an idle log and index stay; otherwise the close
  does what the return after `made` above states, on the main file alone.
