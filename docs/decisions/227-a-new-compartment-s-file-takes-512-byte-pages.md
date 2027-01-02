# A new compartment's file takes 512-byte pages
Area: Local blob store

The build of a compartment's file sets a page size of 512 bytes, where it set 1,024, ahead of the switch to the
write-ahead log; behind that switch the engine accepts the statement and ignores it. A compartment's file built
from this change on has 512-byte pages. A file built with 1,024-byte pages keeps them: the page size belongs to the
file, and the store takes a file at the file's own page size, so a file of 1,024-byte or of 4,096-byte pages opens
by the lazy open and by `adopt`, takes puts and keeps its page size. No layout number changes, and no check of a
file's admission changes. The change is the first part of term F1 of the footprint pair, the unused bytes and
overflow pointers of the blob table's pages.

**The checkpoint threshold is a size.** The handle's pass on a compartment's log is due at 1,024,000 bytes counted
in the file's pages, rounded down, for every page size the engine takes: 2,000 frames at 512 bytes, 1,000 at 1,024, as
before, 500 at 2,048, 250 at 4,096, 125 at 8,192, and 62, 31 and 15 at 16,384, 32,768 and 65,536. The engine's
page sizes end there, so the count is never 0. With the 1,000 frames of the build before this entry, a log of
512-byte pages would be checkpointed at half the bytes. The ruling that keeps each store's checkpoint behavior
takes the open log's size at a checkpoint as its measure, so the count follows the page size.

The specification of this ticket set the engine's automatic checkpoint threshold by a statement at each open of a
connection the store opens itself. The base holds "A handle runs every checkpoint itself, and each copies every
frame or none" (`292-a-handle-runs-every-checkpoint-itself-and-each-copies-every.md`), which landed after the
specification was written: the lazy open sets `wal_autocheckpoint` to 0, and the handle runs its own full pass
behind a put's commit where the log holds `threshold` frames, 1,000 at a handle's start. The engine's threshold
stays 0 on a connection the store opens, so that entry's rule stands whole, and the size moves to the handle's
pass. Admission reads the file's page size ahead of the page cap, as it did, and keeps it in the compartment's
entry beside its connection. Behind a commit the handle's reading runs a full pass where the log holds at least
the handle's `threshold` frames of 1,024-byte pages counted in the file's own pages, rounded down, and more frames
than the mark. The byte gate ahead of that reading stays at `threshold` frames of the engine's smallest page,
536,000 bytes at the handle's start. The gate adds the put's new bytes to the log's length read ahead of the write,
so it estimates the frames a commit leaves and bounds none: a batch of many small rows, a repair that frees a very
long overflow chain or runs with `secure_delete` on, or a peer's frames can carry the log to the count with the gate
shut. At the starting threshold a
log that holds the count of any page size is longer than the gate, so the first later put that writes and reads the
log's length opens it; a length that cannot be read counts as 0, as that entry states, and that put runs the reading
only where its own bytes reach the gate. The function of the pass, the bound of 256 MiB, the first-use
step and every answer of that entry stay as they are. The handle's unit tests lower `threshold` on a live handle,
as before, in frames of 1,024-byte pages.

What the rule is and is not:

- The threshold belongs to the compartment's connection in the handle, which reads the page size at admission. It
  is no state of the file: no setting of the file and no byte of its header changes.
- It is no cap. A transaction larger than the threshold writes all its frames into the log before the pass, and a
  reader's snapshot holds a pass back as that entry states, so the log can grow past the count.
- `adopt` sets no checkpoint pragma. An adopted connection keeps its caller's automatic checkpoint threshold and
  its caller's log hook: the engine's statement that sets a threshold installs the engine's own log hook, and no
  statement of this change runs on an adopted connection. The handle's pass runs on an adopted connection at the
  size rule of that file's page size, as it ran at 1,000 frames before. A log that an adopted connection with its
  automatic checkpoint on, or another program's connection, commits into is checkpointed by that connection at that
  connection's own count as well. On a file of pages larger than 1,024 bytes the handle's first pass that the count
  makes due, behind a commit whose gate opens, can come at a smaller log than before; that pass restores the numeric
  busy timeout, which reads 0 on a connection with a busy handler of the caller's own, so the caller's handler is gone
  from then on, as ticket 292's entry states. A caller that needs lock retries past that pass sets a numeric busy
  timeout. The first-use step and the pass at the bound run as before at every page size, and the caller's log hook
  and automatic checkpoint setting stay as the caller set them.
- The handle's pass on a file of larger pages is now due at a smaller log than before: 250 frames at 4,096 bytes,
  the page size of the file that the case `the_page_cap_follows_the_files_page_size` builds, where it was due at
  1,000 frames.

**The cap.** A new file's cap stays 2^31 - 1 pages, so a file of 512-byte pages holds just under 1 TiB,
1,099,511,627,264 bytes, where a file of 1,024-byte pages holds about 2 TiB. The byte limb of the bound is
unchanged; at 512-byte pages the page limb binds, as the bound's entry already states.

**What the smaller page rests on.** The promise of a durable put rests on the landed sentence of
`38-two-durability-modes.md` that the storage's writes are powersafe: "on storage whose writes are powersafe",
under which the engine assumes that a power loss during a write changes no byte outside the bytes written. That
sentence holds for the log's frames and for the main file's pages alike, and the main file's case is a
checkpoint's write of one page. A block of 4,096 bytes of the file system holds eight pages where it held four, so
the assumption is the one the store already makes, and its reach doubles. The frames whose pages the handle's whole
pass writes stay in the log until that pass has synced the file; after a power loss the engine rebuilds the log's
index with its copied count at 0 and reads those pages from the log, and the next whole pass copies them again. A
passive checkpoint of an adopted connection or of a peer stands under limits 1 and 2 of ticket 292's entry. On
storage whose writes are not powersafe a torn write of a block can damage its other pages, which can stand in no
frame of the log: up to seven pages of 512 bytes where it was three of 1,024.
Under a killed process no write is torn, since the operating system's page cache keeps every write the process
made, so the smaller page changes nothing there. Limit 9 of ticket 292's entry, a kill inside the engine's restart
of the log beside a peer of another process that stays open, stands at every page size. The first deployment keeps
one owning process a root, a rule of the deployment that the adapter does not check, and that rule keeps the peer
out. A file of pages larger than 1,024 bytes can reach a restart at a smaller log than before, since its pass is
due at a smaller count, and so can a new file of 512-byte pages under an adopted connection whose caller kept the
engine's automatic checkpoint. With small commits, its 1,000-frame trigger can allow a restart at about half the
log bytes of a file of 1,024-byte pages. A transaction can commit more frames before the engine checks the count.

**The landed sentences this entry replaces.** The replaced entries keep their bytes, and a file of 1,024-byte pages
keeps what they say of it.

| Landed sentence | How it reads now |
|---|---|
| `38-a-payload-is-a-row-of-its-compartment-s-file.md`: "The page size is 1,024 bytes" | A file the store builds has 512-byte pages; a file built with 1,024-byte pages keeps them. The rest of that sentence stands. |
| `38-building-a-compartment-s-file-its-sync-points-and-the-hard-l.md`: "it sets the page size to 1,024" | It sets the page size to 512, ahead of the write-ahead log as before. |
| `38-the-cleared-chunk-size-and-the-page-cap-hold-the-length-boun.md`: "At the layout's 1,024-byte pages the byte limb binds as before" | At the layout's 512-byte pages the page limb binds at admission, at 2^31 pages, one tebibyte, and the cap stays 2^31 - 1 pages; at the 1,024-byte pages of an earlier file the byte limb binds as before. |
| `38-a-compartment-s-file-is-checked-as-the-record-store-s-file-i.md`: "A compartment's file of 1,024-byte pages reaches that length at about 2^31 pages" | A compartment's file of 512-byte pages that grows through the store's connections stops at its cap of 2^31 - 1 pages, just under 1 TiB, short of that length; admission takes such a file up to 2^31 pages, one tebibyte; a file of 1,024-byte pages reaches that length at about 2^31 pages. |
| `38-a-handle-s-lock-and-its-open-compartments.md`, for a connection the store opens itself: "the engine's default automatic checkpoint threshold of 1,000 frames, about 1 MiB at 1,024-byte pages" | The threshold is the handle's own, 1,024,000 bytes counted in the file's pages: 2,000 frames at 512 bytes and 1,000 at 1,024, about 1 MiB of pages at every page size. |
| The same entry: "a commit that leaves the log at 1,000 frames or more" | A commit that leaves the log at the handle's count for the file's page size or more, 2,000 frames at 512 bytes; with steady small puts a pass runs about once for each MiB of pages written, at 512-byte pages as at 1,024. |
| `292-a-handle-runs-every-checkpoint-itself-and-each-copies-every.md`, its row for the entry above: "The threshold is the handle's own, 1,000 frames" | The threshold is the handle's own, 1,000 frames of 1,024-byte pages counted in the file's own pages. The rest of the row stands. |
| The same entry, "Behind a put's commit": "at least `threshold` frames and more frames than the mark", and under "What changes for a caller": "at least 1,000 frames in total" | At least the handle's `threshold` frames of 1,024-byte pages counted in the file's pages, 2,000 at 512 bytes, and more frames than the mark. The byte gate, 536,000 bytes, stands. |
| The same entry, "Behind a put's commit": "at 512-byte pages a payload's frames with their headers can carry the log to 1,000 frames while the length and the payload stay under 536,000 bytes" | At 512-byte pages the count is 2,000 frames. The gate estimates the frames a commit leaves from the log's length and the put's new bytes, so a batch of many small rows, or a repair that frees a very long overflow chain or runs with `secure_delete` on, can carry the log to the count with the gate shut, and a peer's frames stay uncounted, so each handle can still run one more put behind a stale sample. |
| The same entry, under "What changes for a caller": "which can be one put that writes after the commit that reaches 1,000 frames" | Which can be one put that writes after the commit that reaches the handle's count for the file's page size, 2,000 frames at 512 bytes. |
| `226-a-chunk-s-new-payloads-are-stored-by-one-batch-put.md`: "join those that wait in the log under the handle's threshold of 1,000 frames" | Join those that wait in the log under the handle's count for the file's page size, 2,000 frames at 512 bytes and 1,000 at 1,024. |
| The same entry: "with 24 bytes of frame header for each 1,024-byte page" | With 24 bytes of frame header for each page of the file, 512 bytes on a file the store builds and 1,024 on an earlier file. |
| The same entry: "where that reading shows at least 1,000 frames and more frames than the mark it runs one full pass" | Where that reading shows at least the handle's count for the file's page size, 2,000 frames at 512 bytes, and more frames than the mark, it runs one full pass. The gate of 536,000 bytes stands. |
| `263-a-handle-s-first-use-empties-a-log-that-holds-bytes.md`: "a peer's checkpoint at the engine's default threshold of 1,000 frames writes about 1 MiB with the store's 1 KiB pages" | At the trigger, 1,000 frames hold 1,024,000 bytes of page images on a file of 1,024-byte pages and 512,000 bytes on a file of 512-byte pages. A commit can cross the trigger by any number of frames. A checkpoint copies only the latest eligible image of each page. |
| The same entry: "about 1 MiB at the engine's default threshold of 1,000 frames with the store's 1 KiB pages" | Behind the store's own handles, whose pass is due at 1,024,000 bytes of pages, a log the step finds holds about 1 MiB of page images at every page size: 2,000 frames at 512 bytes, 1,000 at 1,024 and 250 at 4,096. Behind a connection at the engine's default threshold of 1,000 frames it holds about 512,000 bytes at 512-byte pages, about 1 MiB at 1,024, and more on an admitted file of larger pages. Neither figure is a cap: the step copies what the index has not marked as copied, and the rest of that sentence stands. |

**The cases.** The case `a_built_file_holds_the_tickets_layout` reads a page size of 512 from the closed file of a
compartment the store built. The case `a_file_keeps_its_page_size_and_counts_its_threshold_in_its_pages` of
`tests::first_use::passes` opens four files on one handle under `Full`: a file the store builds, two files that the
unit tests' helper `plain_file` builds at 1,024 and at 4,096 bytes, each by the lazy open, and a second file of
4,096-byte pages through `adopt`, with the caller's connection at the engine's defaults. It admits all four before
it drives any log, so a count kept for the handle in place of each compartment fails it. Each file takes one put,
answers the payload, and reads back its page size, the synchronous level, `wal_autocheckpoint` (0 on the lazy opens
and the caller's 1,000 on the adopted connection) and the handle's count, 2,000, 1,000, 250 and 250. Puts then drive
each log to its count: puts of 260 KiB while the log stands more than 600 frames under it, then puts of 100 bytes,
and the case reads that the put that first reaches the count is one of 100 bytes in every leg; the 4,096-byte legs
put 100 bytes alone. Under the count the log stands uncopied with no full statement compiled, and the put that reaches it compiles one
full statement and runs a whole pass, in the landed case's form of that assertion. Behind that handle's close, a new
handle adopts the store-built file through a fresh caller's connection and reads the caller's threshold of 1,000 on
that connection before and behind `adopt`, with 512-byte pages and a count of 2,000. A fifth file, built by the store
under `NoSync` on a handle of its own, takes the same steps at 2,000 frames with the synchronous level of `NoSync`,
and then runs one truncating pass at a bound set to its log's length, as the landed case under `NoSync` does. The
case `the_count_is_1_024_000_bytes_of_the_files_pages_rounded_down` reads the count at the starting threshold for
each of the engine's eight page sizes, from 2,000 at 512 bytes to 15 at 65,536, by the function the write path
calls, and that a log of that count is longer than the byte gate the write path computes; it checks the rounding and
the gate's arithmetic and drives no checkpoint.

By the lead's rulings on the base that moved under this ticket, on the review's first round and on the forward merge
of the default branch, eight landed cases
that read figures of 1,024-byte pages rewrite their compartment's file at 1,024-byte pages through a plain connection
before their first open, in commits of their own, with every assertion kept; the helper `repaged` reads the page
size and the log's mode back.
Four are red as landed: on the tree with the page size at 512 and nothing else changed,
`a_read_within_less_than_a_payload_on_its_rows_page_projects_no_byte` and
`a_read_within_less_than_the_payload_loads_no_payload_in_the_engine` (a payload of 500 bytes lies on its row's page
at 1,024-byte pages and on overflow pages at 512) and `a_pass_runs_at_a_reading_of_exactly_the_thresholds_frames`
(its gate's precondition and its counts stand in frames of 1,024 bytes); at the ruled count,
`under_nosync_the_lazy_open_runs_no_automatic_checkpoint_and_the_passes_run` (its count of 1,000 frames stands in
frames of 1,024-byte pages, which its fourth put of 260 KiB reaches), whose full pass, synchronous level and
truncating pass at the bound the added case's leg under `NoSync` holds on a file the store builds. Two pass
unedited at the ruled count and take the edit all the same, so that no landed case passes by where its readings
fall: `a_pass_that_a_reader_holds_back_marks_no_frame`, whose assertion `full == usize::from(frames >= 1_000)` holds
1,000 as its file's count, and `a_failed_pass_is_the_answer_of_the_put_that_ran_it`, whose put of 600 KiB runs no
pass at 1,000 frames of 1,024-byte pages and leaves 1,212 frames, under 2,000, at 512. Each of the two reads its page
size as 1,024 on the handle's connection, and the case of the held-back pass reads that the store's last close left
no log ahead of the rewrite and again behind it. The seventh,
`a_second_chunked_connection_that_takes_no_page_keeps_the_file_under_the_bound`, passed at 512-byte pages with the
chunk clear of admission taken out: past 160 pages of 512 bytes its chunks round the file to 131,072 bytes, inside
the small bound. At 1,024-byte pages the second rounding reaches 262,144 bytes, past the bound, so the case fails
without the clear, as its figures assume; it rewrites its file behind the first handle's drop and ahead of the first
chunked `adopt`. The eighth is the acceptance case `a_flipped_byte_is_refused_and_repaired`, which the default
branch's restored check draws at a target of 200 to 900 bytes and which finds the payload as one contiguous run of
bytes in the closed file: at 512-byte pages a payload longer than about 440 bytes continues on overflow pages, so the
case rewrites its file behind the first store's drop and ahead of its read of the file, every draw kept. The case
`a_flipped_byte_on_the_stores_512_byte_pages_is_refused_and_repaired` holds that obligation on the store's own layout:
on a fresh store a payload of 200 to 400 bytes stands once, whole, on its row's page of a file of 512-byte pages; a
byte flipped in the file is refused, leaves the damaged bytes as they were and is repaired by a put; and a payload of
more than one page whose last byte is changed through the case's own connection is refused and repaired. The
512-byte case also checks all nine replacements of the landed case, including a long payload cut to one byte
and an empty payload replaced with nonempty data. A fresh handle reads each repaired row. No case
flips a byte of a continued page in the file itself at 512-byte pages: that leg changes it through the engine, and a
search that follows the continuation chain is a row for the stores' list. By the same rulings the two cases of the
read within a bound each
gain a row on a file the store builds at 512-byte pages: a payload of 400 bytes that lies on its row's page, and the
payload of 2,000 bytes on overflow pages with one of 400 bytes beside it, each read within less than its length with
the landed assertion on what the engine loads. The two kill cases, `a_kill_leaves_a_payload_whole_or_absent` and
`a_kill_leaves_a_batchs_new_payloads_all_stored_or_none`, adopt a connection with the caller's own hooks and pass
unedited, and so does `the_log_of_an_open_compartment_stays_near_the_engines_checkpoint_threshold` on a new file.
The landed cases that lower `threshold` to 2 on a live handle keep their figures. Eight run on files the store
builds, where a threshold of 2 counts 4 frames, and each passes there; `a_failed_pass_is_the_answer_of_the_put_that_ran_it`
lowers it on its rewritten file of 1,024-byte pages, where it counts 2.

**The burst's span.** A system-call trace of the burst bench, from a binary built as the measure gate builds it, reads
the span's sync calls, its syncs of blob logs that grow their file and its checkpoints of blob files as 340, 100 and
0 at the base, `f2858b2b`, as at `dc3b2627` and `7f628b97`, and at the head, `d4d484ad`: behind the batch put both
page sizes make the same syncs. A
build of the base with 512-byte pages and the count kept at 1,000 frames reads the same three counts, so in this
span the count by size neither adds nor removes a checkpoint. In that span no sync is added, removed or moved, and no
sync level changes anywhere. On a file of pages larger than 1,024 bytes, with steady small puts and passes that no
reader holds back, a pass with its sync of the log and of the file is now due about once for each 1 MiB of pages
written where it was due at 1,000 frames: about four times as often at 4,096 bytes. A transaction that already
crosses 1,000 frames runs one pass at either count.

**What the smaller page costs beside the span.** The burst's payloads are a few hundred bytes and its span holds no
pass, so timings for this workload cover small payloads alone. By the page layout, with zero reserved bytes
and a record of the payload and 37 bytes, a payload of 441 to 952 bytes, which lay on its row's page at 1,024-byte
pages, now gains overflow pages, and a payload past its row's page at both sizes takes about twice the overflow
pages at 512 bytes. A put of such a payload writes about twice the frames, and a pass that is due at 2,000 frames
where it was due at 1,000 copies about twice the pages where the log's frames are mostly distinct overflow pages;
the frames of small puts repeat leaf, index and header pages, which a pass writes once. A `get`, a read within a
bound that loads the payload, or a repeat put's comparison visits about twice the overflow pages of a long chain.
On the engine's direct overflow path, where the pager holds the page clean and no frame of the log holds it, each
such page is a read call on the main file, which the kernel's page cache serves while the file is resident and a
block read serves only on a cold file; the first overflow page of a payload can come through the pager's cache. A
read within a bound that answers `Longer` loads no overflow page. These are counts of the layout, and no reading of
this entry times them; a matched trace of `get` over checkpointed files of both page sizes would size the read
side. The log's bound of 256 MiB stays in bytes of the log's file, as ticket 292's entry rules, and is a check ahead
of a write. A log file at the bound has room for about twice the frames, about 500,000 of 536 bytes where it had
room for about 256,000 of 1,048; where every one is a live overflow frame with no reserved bytes, as beside a reader
that holds passes back, their overflow payload is about 2.6 percent less, since a 512-byte overflow page carries 508
bytes of payload where a 1,024-byte page carries 1,020, and each held-back pass, and any rebuild of the log's index,
handles about twice the frame entries. On a file of pages larger than 1,024 bytes, the held-back pass of that
entry's costs, with its build of the index and, where the reader leaves frames above the mark, its sync of the log,
runs behind each writing put whose gate opens below the bound from the smaller count on, 250 frames at 4,096 bytes,
where it ran from 1,000.

**The reading.** The footprint pair's derived limit is the one of "The footprint pair's derived limit is what the mix
stores once" (`224-the-footprint-pair-s-derived-limit-is-what-the-mix-stores-on.md`), 325,899,272 bytes, whose
byte counts are named at `140dd3a`. This entry replaces the readings of `bytes_per_event` and `hot_bytes` that
"Intake stamps the intake connection on every event" (`206-intake-stamps-the-intake-connection-on-every-event.md`)
records, 3828.57216 bytes an event and 382,857,216 bytes, with its sentence that the budget of 4,096 bytes an event
keeps 267.42784 bytes of room; at the head the budget keeps 314.04032 bytes of room. On the hardware class's file
system:

| | `hot_bytes` | `bytes_per_event` | Distance from the derived limit |
|---|---|---|---|
| The base, `f2858b2b`, as at `dc3b2627` and `7f628b97` | 382,857,216 | 3,828.57216 | 1.175 |
| The head, `d4d484ad` | 378,195,968 | 3,781.95968 | 1.160 |

The head prints 4,661,248 bytes fewer, 46.61248 an event. The pair reads `owed`: close would be 358,489,199 bytes or
less. The base holds two landings that lengthen every stored event, and it prints 1,613,824 bytes more than the
381,243,392 that `140dd3a` printed: stored-form level 2 of `Event` and `TraceEntry` (pull request 195) adds 503,808
of them, and the intake's stamp of its connection on every event it creates (pull request 208) adds 1,110,016.

**The terms that remain,** each with its size as the specification's term table measured it at `ee1c63a`, and what
it waits on; F1's figure is that table's 13,557,580 bytes less the 4,661,248 it assigns to 512-byte pages, a
remainder no reading of this entry measures apart. The base's added bytes are not split among them.

| Term | Bytes | What it waits on |
|---|---|---|
| F1, the rest of the unused bytes and overflow pointers of the blob table's pages | 8,896,332 | a pack file for payloads (ruling 3), which waits for the build plan's sealed segments behind their entry condition |
| F2, the engine's other framing of a payload row | 2,978,484 | the pack file |
| F3, the content hash stored twice | 4,800,051 | the pack file, whose index holds it once |
| F4, the record file's page and row framing | 9,766,289 | the record store's layout: narrower entries need fewer pages |
| F5, the indexed reads' keys, once in the indexes | 8,598,768 | a 16-byte digest of the delivery id removes 3,400,000 (ruling 4), which waits, with the page size of new record stores, for one ticket ahead of the first deployment's store |
| F6, the same keys again in the event rows | 8,598,768 | the same digest removes 3,400,000 |
| F7, the event id as row key and in each index entry | 7,011,463 | an integer row id was cut: in the one form that keeps each read's cost it adds bytes |
| F8, the file system's rounding and extent-map blocks | 32,717 | `infeasible`: nothing allocates less |

What changes for a caller:

- A new compartment's file holds just under 1 TiB, where it held about 2 TiB.
- A file of pages larger than 1,024 bytes checkpoints at a smaller log than before: the handle's pass is due at 250
  frames at 4,096 bytes.
- On a file of 512-byte pages the handle's pass is due at 2,000 frames, the same bytes of pages as 1,000 frames of
  1,024 bytes.
- An adopted connection that keeps the engine's default automatic checkpoint checks for at least 1,000 frames
  after commit. On a new file the trigger represents 512,000 bytes of pages, below the handle's 2,000-frame
  trigger. A single commit can cross both. Limits 1 and 2 of the entry of ticket 292 cover the automatic checkpoint,
  and no call reports its result.
