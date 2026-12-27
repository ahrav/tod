# Each store reads its log's length through a descriptor its handle holds
Area: SQLite record store

The record store reads its log's length once at a commit, the blob store once at a put that holds an unstored row,
and the intake spool once at an append or an advancing acknowledgement. Each of those reads was a metadata read by
the log's name, which also asks the operating system for the file's times. A search outside the repository, at
`42252c27a131` on one Linux 6.18 host with the service's loop running, read every sync of the record store's log as two
device writes beside those reads, and as one device write with the length read through a kept descriptor. This entry
gives each handle one
descriptor on its log and makes each of the three reads a seek to that descriptor's end. What a sync makes durable,
the bounds, the checkpoints and every stored record stay as they are. A build with this entry opens a root that a
build without it wrote, and the reverse, since no stored form changes; a reader and a writer of the two builds may
serve one after the other, since the descriptor lives in the handle and leaves nothing on the disk.

## The rule

**The held descriptor.** Each handle keeps one read-only descriptor on its log beside its connection. It is opened
once, by the log's name with the no-follow and no-wait flags, behind the engine's first read, which makes the log:

- the record store in `settle`, which `open`, `open_as_found`, `create` and `from_connection` share, behind the
  checks and ahead of the restore of the close checkpoint; the descriptor stands in `Inner`;
- the blob store in `install`, which the lazy open and `adopt` share, behind `admit`; the descriptor stands in the
  compartment's `Share`;
- the spool in `admit_as`, behind the check of the application id, the layout and the base; the descriptor stands in
  the connection's slot.

It is dropped with the connection: where the record store closes its connection behind a rollback that left the
transaction open, where the blob store retires a compartment, and where the spool empties its slot. The blob store,
which alone opens a connection anew, takes the descriptor anew with it. The engine keeps its log's file open for as
long as a connection of the handle is open, so the descriptor reads the log that the engine writes. The standard
library opens it close-on-exec, so no child process inherits it. The engine holds no record lock on its log, so the
descriptor's close ends none. Entry 386's sentence "no descriptor of the step outlives the step" stands: the service's
set-up takes its write leases ahead of every open of a store, so no held descriptor meets a lease.

**The read.** Each of the three reads is one seek to the held descriptor's end, and its answer is the length. A handle
with no descriptor (a connection with no path, a log absent at the open, a spool file in another journal mode) answers
0. The blob store's `adopt` refuses with `OtherFile` where its first metadata read of the compartment's file failed,
since no `Share` then stands to hold the descriptor.

**The kind is judged once, at the open.** The store judges the opened descriptor by the descriptor's own metadata and
keeps a regular file. A link, a directory, a named pipe, a socket or a device at the name is refused there:

| Store | The answer for an entry of another kind | The answer where a regular file's open fails |
|---|---|---|
| Record store | `OpenError::NotRegularFile` | `OpenError::Failed` at "check the log's length" with the system's code |
| Blob store | `OpenError::NotRegularFile`, and the call answers `Refused` | `OpenError::Failed` at "check the log's length" with the system's code, and the call answers `Unavailable` |
| Spool | `OpenError::Failed` at "find the spool's log as a regular file" with code 0 | `OpenError::Failed` at the same step with the system's code |

An open that the system refuses (a link, a socket, a process out of descriptors) is told apart by one metadata read of
the name. An absent name, and in the spool a name under an entry that is no directory, leaves the handle with no
descriptor. The landed checks of the name refuse each such entry ahead of the engine's open wherever a store opens
its own connection; the held open's judgement decides alone for a named pipe under a connection that a caller hands to
the blob store's `adopt`, which admitted it before this entry. The three length reads judge no kind, and none can hold a
commit.

**What each read does with an error.** The record store's read ahead of a commit and the blob store's read take a failed
seek as 0, as they took a failed metadata read. The spool's read refuses at its step "read the spool's metadata" and its
handle closes, as behind a failed metadata read before this entry.

**The reads that keep the name.** The record store's two reads at its open (`check_length` and the third and fourth
step's budget), the blob store's read in `install`, the first-use steps, and the spool's reads in `sound`,
`empty_log` and `header_page` keep their form.

**The flags.** The record store uses its own table, `READ_FLAGS`. The blob store and the spool each hold a private copy
in the short form of the sandbox unit's store and of the service's set-up. One table in the core crate was weighed and is
not taken: the core holds no operating system's constant.

## The sentences that read anew

The landed entries keep their bytes. Each sentence is quoted whole.

| Landed sentence | What holds now |
|---|---|
| `291-a-handle-runs-every-checkpoint-itself-and-each-copies-every.md`: "**Behind a commit.** `commit` reads the log's length once, by the log's name with no link followed, behind the landed answers for a quarantined handle and for an invalid transaction and ahead of the write transaction; a connection with no path, an absent entry, or one whose metadata cannot be read counts as 0." | `commit` reads the length once, at the same place, as a seek to the end of the handle's descriptor. A connection with no path, a log absent at the open and a failed seek count as 0. |
| The same entry: "The handle keeps the store file's path as `open` or `create` made it, bytes that need not be UTF-8, and the connection's path for an adopted connection (which `from_connection` admits only as text), since the binding answers no path for a name that is not UTF-8; a unit case runs the pass and the bound under such a path." | The handle keeps the descriptor and no path. `settle` opens the log by that same path, and the unit case passes unchanged. |
| `292-a-handle-runs-every-checkpoint-itself-and-each-copies-every.md`: "**Behind a put's commit.** A put that is no repeat reads the log's length once, by the log's name with no link followed, behind the probe and ahead of `BEGIN`; an absent entry, or one whose metadata cannot be read, counts as 0." | The put reads the length once, at the same place, as a seek to the end of the handle's descriptor. A log absent at the compartment's open and a failed seek count as 0. |
| The same entry: "A put that writes makes one metadata read more than before." | A put that writes makes one seek and no metadata read of the log. |
| `163-a-spool-at-its-size-budget-refuses-an-append-and-every-store.md`: "**The order of `append`'s answers** is: a closed handle; the two size refusals of an arrival; a write lock not free within the busy timeout; damage; `EXHAUSTED`; `FILE_FULL`, with an impossible free-list count at its step; a failed read of the log's metadata or header; `LOG_FULL`." | The order stands. The failed read is of the log's length, a seek, or of its header; the step's text "read the spool's metadata" stands. |
| The same entry: "`file_full_answers_ahead_of_a_failed_read_of_the_logs_metadata` points a hooked handle's log at a name too long to read, and then at a dangling link whose header cannot be opened: each cause answers `FILE_FULL` ahead of the metadata, the used pages ahead of the header, and with neither the append fails at that step and closes the handle." | The held read reads no path, so the case arms the metadata stand-in's failure at that log's name ahead of its rows. Its assertions stand. |
| `420-the-spool-s-acknowledgement-commits-with-no-sync-of-its-own.md`: "J plants a panic at the log's metadata read inside the lowered section of a handle that has appended: behind the unwind `lowered` stands, the lock is poisoned and the connection reads `NORMAL`, and the handle's next call answers the closed handle's text." | J keeps every byte. Its plant fires at the held read of the length, inside the lowered section, since that read runs the hooks of the metadata stand-in by the log's name. |
| The same entry: "J holds this for a panic planted at the log's metadata read inside the section." | J holds it for a panic planted at the held read of the length inside the section. |

## The cases

The three stores each gain a file `src/tests/held_log.rs`. Each case reads a read's answer by the pass that the read
starts, under a bound set to the log's length and to one unit above it: a byte in the two stores, a frame in the
spool. No case sleeps or asserts a bound in time. One helper lays the entries and reads the process's descriptor table
for the three, `crates/tod-store-sqlite/tests/support/log_entry.rs`. It binds a Unix socket's name as a fixture, as
`crates/tod-store-sqlite/tests/store_file.rs` does, and stands under `tests` with it, since the case
`one_bind_call_stands_in_the_workspaces_sources` holds the files under `src` to the product's own bind sites.

| Row | The case, in each store's file | What it holds |
|---|---|---|
| H1 | `an_open_takes_a_regular_log_or_none_and_refuses_each_other_kind_at_the_log_s_name` | The open comes up beside no log and beside a regular file and reads that log's length. A link to a file, a link to nothing, a directory, a named pipe with no writer and a socket are each refused by the line above, by the store's open and by the held open alone |
| H2 | `a_handle_opened_beside_no_log_reads_the_length_of_the_log_that_it_makes` | Each constructor holds one read-only descriptor on the log, with the no-follow, no-wait and close-on-exec flags, and each read answers the length read by the name. None stands behind the handle's drop, or behind the spool's emptied slot |
| H3 | `a_live_handle_reads_its_own_log_behind_each_entry_laid_at_the_name_and_the_next_open_judges_it` | With the log moved aside and another entry at its name, each read answers the held log's length and the call goes on; the next open judges the name anew |
| H4 | `a_retired_compartment_leaves_no_descriptor_of_its_log_and_the_next_read_opens_one`, the blob store's | Behind a put that leaves its transaction open no read-only descriptor stands on the log; behind the next read one does |

The record store holds one case more,
`a_connection_closed_behind_a_denied_rollback_leaves_no_descriptor_of_the_log`. Each store holds one for a failed seek
and for a handle with no descriptor: `a_commit_reads_0_where_the_seek_fails_or_the_handle_holds_no_log`,
`a_put_reads_0_where_the_seek_fails_or_the_handle_holds_no_log` and
`an_append_reads_0_where_the_handle_holds_no_log_and_refuses_where_the_seek_fails`.

Two landed cases change. `file_full_answers_ahead_of_a_failed_read_of_the_logs_metadata` gains the line named above.
`alone_behind_a_kill_a_start_leases_every_store_advises_reads_back_and_releases_ahead_of_the_first_open` of the package
`tod` asserted that behind the set-up the process holds no read-only descriptor of a store's main file or log. It now
asserts one on the record store's log, one on the spool's, and none on the compartment's log or on a main file. It reads
no index, before and behind this entry: the comparison of the first-use step keeps a read-only descriptor of the record
store's index and one of the spool's.

## The limits

- *A replaced name.* A name that another entry takes behind the open is seen at the store's next open.
- *The spool's header read.* `header_page` still opens the log by its name, with no no-wait flag, where the log's length
  counted in the smallest frames leaves no room for the write. Before this entry a named pipe at the name read as a
  length of 0 and never reached that open. Now the held log's length can reach it, and the open would wait for a writer
  under the write lock. With the frame bound a handle starts with, an append reaches it beside a log of about 144 GB.
- *Another journal mode.* A spool file that opens in another journal mode holds no descriptor for the handle's life, so
  its reads answer 0 also where a foreign client turns the file to a write-ahead log beside the live handle.
- *One descriptor more.* Each record store handle, open compartment and spool handle holds one descriptor more.
- *The tick.* Each log still pays a second device write in each kernel tick in which it is written.
- *The host.* A file whose times are read and then written makes the next sync of every other file on the host pay the
  second write.
- *Unproven.* That a write behind a read of the file's times takes a finer time, and that its sync then writes the inode
  through the journal, is a reading of the Linux v6.18 source and of counted device writes.
- *The other form*, a read by the name with the flags at each read, carries the same gain in the loop's passes and pays
  at a lengthening log: in another reading of the search, of the record store's first 260 syncs behind a start, 13 to 47
  percent were one device write, against 98.8 percent with the held descriptor and 99.6 percent without this entry. It
  would have shown a replaced name at the next read.
