# A new compartment's file takes 512-byte pages
Area: Local blob store

The build of a compartment's file sets a page size of 512 bytes, where it set 1,024, ahead of the switch to the
write-ahead log; behind that switch the engine accepts the statement and ignores it. A compartment's file built
from this change on has 512-byte pages. A file built with 1,024-byte pages keeps them: the page size belongs to the
file, and the store takes a file at the file's own page size, so a file of 1,024-byte or of 4,096-byte pages opens
by the lazy open and by `adopt`, takes puts and keeps its page size. No layout number changes, and no check of a
file's admission changes. The change is the first part of term F1 of the footprint pair, the unused bytes and
overflow pointers of the blob table's pages.

**The checkpoint threshold is a size.** A compartment's log is checkpointed at 1,024,000 bytes counted in the
file's pages, rounded down, for every page size the engine takes: 2,000 frames at 512 bytes, 1,000 at 1,024, as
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
536,000 bytes at the handle's start; at that threshold a log that holds the count of any page size is longer than
that gate, so the first put that reads the log's length after the crossing opens it. One payload's frames reach the
count of 2,000 at 512-byte pages only with the gate open; a batch of many small rows, or a peer's frames, can carry
the log to the count with the gate shut, and the next put that writes then runs the reading, as that entry states of
a stale sample. The function of the pass, the bound of 256 MiB, the first-use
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
  connection's own count as well.
- A file of larger pages now checkpoints at a smaller log than before: 250 frames at 4,096 bytes, the page size of
  the file that the case `the_page_cap_follows_the_files_page_size` builds, where it checkpointed at 1,000 frames.

**The cap.** A new file's cap stays 2^31 - 1 pages, so a file of 512-byte pages holds just under 1 TiB,
1,099,511,627,264 bytes, where a file of 1,024-byte pages holds about 2 TiB. The byte limb of the bound is
unchanged; at 512-byte pages the page limb binds, as the bound's entry already states.

**What the smaller page rests on.** The promise of a durable put rests on the landed sentence of
`38-two-durability-modes.md` that the storage's writes are powersafe: "on storage whose writes are powersafe",
under which the engine assumes that a power loss during a write changes no byte outside the bytes written. That
sentence holds for the log's frames and for the main file's pages alike, and the main file's case is a
checkpoint's write of one page. A block of 4,096 bytes of the file system holds eight pages where it held four, so
the assumption is the one the store already makes, and its reach doubles. The pages a checkpoint writes stay in the
log until the pass syncs the file, so a recovery copies them again; on storage whose writes are not powersafe a torn
write of a block can damage its other pages, which can stand in no frame of the log: up to seven pages of 512 bytes
where it was three of 1,024.
Under a killed process nothing changes: the operating system's page cache keeps every write the process made.

**The landed sentences this entry replaces.** The replaced entries keep their bytes, and a file of 1,024-byte pages
keeps what they say of it.

| Landed sentence | How it reads now |
|---|---|
| `38-a-payload-is-a-row-of-its-compartment-s-file.md`: "The page size is 1,024 bytes" | A file the store builds has 512-byte pages; a file built with 1,024-byte pages keeps them. The rest of that sentence stands. |
| `38-building-a-compartment-s-file-its-sync-points-and-the-hard-l.md`: "it sets the page size to 1,024" | It sets the page size to 512, ahead of the write-ahead log as before. |
| `38-the-cleared-chunk-size-and-the-page-cap-hold-the-length-boun.md`: "At the layout's 1,024-byte pages the byte limb binds as before" | At the layout's 512-byte pages the page limb binds, at 2^31 - 1 pages; at the 1,024-byte pages of an earlier file the byte limb binds as before. |
| `38-a-compartment-s-file-is-checked-as-the-record-store-s-file-i.md`: "A compartment's file of 1,024-byte pages reaches that length at about 2^31 pages" | A compartment's file of 512-byte pages stops at its cap of 2^31 - 1 pages, just under 1 TiB, short of that length; a file of 1,024-byte pages reaches it at about 2^31 pages. |
| `38-a-handle-s-lock-and-its-open-compartments.md`, for a connection the store opens itself: "the engine's default automatic checkpoint threshold of 1,000 frames, about 1 MiB at 1,024-byte pages" | The threshold is the handle's own, 1,024,000 bytes counted in the file's pages: 2,000 frames at 512 bytes and 1,000 at 1,024, about 1 MiB of pages at every page size. |
| The same entry: "a commit that leaves the log at 1,000 frames or more" | A commit that leaves the log at the handle's count for the file's page size or more, 2,000 frames at 512 bytes; with steady small puts a pass runs about once for each MiB of pages written, at 512-byte pages as at 1,024. |
| `292-a-handle-runs-every-checkpoint-itself-and-each-copies-every.md`, its row for the entry above: "The threshold is the handle's own, 1,000 frames" | The threshold is the handle's own, 1,000 frames of 1,024-byte pages counted in the file's own pages. The rest of the row stands. |
| The same entry, "Behind a put's commit": "at least `threshold` frames and more frames than the mark", and under "What changes for a caller": "at least 1,000 frames in total" | At least the handle's `threshold` frames of 1,024-byte pages counted in the file's pages, 2,000 at 512 bytes, and more frames than the mark. The byte gate, 536,000 bytes, stands. |
| The same entry, "Behind a put's commit": "at 512-byte pages a payload's frames with their headers can carry the log to 1,000 frames while the length and the payload stay under 536,000 bytes" | At 512-byte pages the count is 2,000 frames, which one payload's frames reach only above the gate; a batch of many small rows can carry the log to the count with the gate shut, and a peer's frames stay uncounted, so each handle can still run one more put behind a stale sample. |

**The cases.** The case `a_built_file_holds_the_tickets_layout` reads a page size of 512 from the closed file of a
compartment the store built. The case `a_file_keeps_its_page_size_and_counts_its_threshold_in_its_pages` of
`tests::first_use::passes` runs one loop over a file the store builds, two files that the unit tests' helper
`plain_file` builds at 1,024 and at 4,096 bytes, and a file the store builds under `NoSync`: each opens by the lazy
open, takes one put, answers the payload, reads its page size back through the handle's connection and
`wal_autocheckpoint` as 0, and reads the handle's count back as 2,000, 1,000, 250 and 2,000. Puts of 260 KiB, then of
100 bytes near the count, then leave the log uncopied under that count with no full statement compiled, and the put
that reaches it compiles one full statement and runs a whole pass, in the landed case's form of that assertion.

By the lead's two rulings on the base that moved under this ticket, six landed cases that read figures of 1,024-byte
pages rewrite their compartment's file at 1,024-byte pages through a plain connection before their first open, in a
commit of their own, with every assertion kept. Four are red as landed: on the tree with the page size at 512 and
nothing else changed, `a_read_within_less_than_a_payload_on_its_rows_page_projects_no_byte` and
`a_read_within_less_than_the_payload_loads_no_payload_in_the_engine` (a payload of 500 bytes lies on its row's page
at 1,024-byte pages and on overflow pages at 512) and `a_pass_runs_at_a_reading_of_exactly_the_thresholds_frames`
(its gate's precondition and its counts stand in frames of 1,024 bytes); at the ruled count,
`under_nosync_the_lazy_open_runs_no_automatic_checkpoint_and_the_passes_run` (five puts of 260 KiB reach 1,000
frames at 1,024-byte pages), whose obligation on a file the store builds the added case's leg under `NoSync` holds.
Two pass unedited at the ruled count and take the edit all the same, since each holds the literal 1,000 as its
file's count and passes only by where its readings fall: `a_failed_pass_is_the_answer_of_the_put_that_ran_it` and
`a_pass_that_a_reader_holds_back_marks_no_frame`. By the same rulings the two cases of the read within a bound each
gain a row on a file the store builds at 512-byte pages: a payload of 400 bytes that lies on its row's page, and the
payload of 2,000 bytes on overflow pages with one of 400 bytes beside it, each read within less than its length with
the landed assertion on what the engine loads. The two kill cases, `a_kill_leaves_a_payload_whole_or_absent` and
`a_kill_leaves_a_batchs_new_payloads_all_stored_or_none`, adopt a connection with the caller's own hooks and pass
unedited, and so does `the_log_of_an_open_compartment_stays_near_the_engines_checkpoint_threshold` on a new file.

**The burst's span.** A system-call trace of the burst bench, from a binary built as the measure gate builds it, reads
the span's sync calls, its syncs of blob logs that grow their file and its checkpoints of blob files as 340, 100 and
0 at the base, `dc3b2627`, and at the head, `50bc03cb`: behind the batch put both page sizes make the same syncs. A
build of the base with 512-byte pages and the count kept at 1,000 frames reads the same three counts, so in this
span the count by size neither adds nor removes a checkpoint. In that span no sync is added, removed or moved, and no
sync level changes anywhere. On a file of pages larger than 1,024 bytes a pass, with its sync of the log and of the
file, now runs about once for each 1 MiB of log where it ran at 1,000 frames: four times as often at 4,096 bytes.

**The reading.** The footprint pair's derived limit is the one of "The footprint pair's derived limit is what the mix
stores once" (`224-the-footprint-pair-s-derived-limit-is-what-the-mix-stores-on.md`), 325,899,272 bytes, whose
byte counts are named at `140dd3a`. On the hardware class's file system:

| | `hot_bytes` | `bytes_per_event` | Distance from the derived limit |
|---|---|---|---|
| The base, `dc3b2627` | 382,857,216 | 3,828.57216 | 1.175 |
| The head, `50bc03cb` | 378,195,968 | 3,781.95968 | 1.160 |

The head prints 4,661,248 bytes fewer, 46.61248 an event. The pair reads `owed`: close would be 358,489,199 bytes or
less. The base holds two landings that lengthen every stored event, and it prints 1,613,824 bytes more than the
381,243,392 that `140dd3a` printed: stored-form level 2 of `Event` and `TraceEntry` (pull request 195) adds 503,808
of them, and the intake's stamp of its connection on every event it creates (pull request 208) adds 1,110,016.

**The terms that remain,** each with its size as the specification's term table measured it at `ee1c63a`, and what
it waits on. The base's added bytes are not split among them.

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
- A file of pages larger than 1,024 bytes checkpoints at a smaller log than before, 250 frames at 4,096 bytes.
- A file of 512-byte pages is checkpointed at 2,000 frames, the same bytes of pages as 1,000 frames of 1,024 bytes.
- An adopted connection that keeps the engine's default automatic checkpoint of 1,000 frames on a new file runs that
  checkpoint at 512,000 bytes of pages, ahead of the handle's pass at 2,000 frames; limits 1 and 2 of the entry of
  ticket 292 cover that checkpoint, and no call reports its result.
