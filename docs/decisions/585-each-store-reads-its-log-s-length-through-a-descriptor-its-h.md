# Each store reads its log's length through a descriptor its handle holds
Area: SQLite record store

The record store reads its log's length once at a commit, the blob store once at a put that holds an unstored row,
and the intake spool once at an append or an advancing acknowledgement. Each of those reads was a metadata read by
the log's name, which also asks the operating system for the file's times. A search outside the repository ran a
scratch form of this change at `42252c27a131`, on one Linux 6.18 host with the service's loop running. It counted two
device writes at every sync of the record store's log beside those reads, and one with the length read through a kept
descriptor. This entry holds no count of device writes at its own revision: the readings made there stand in the
description of its pull request, where `tod load burst` and `tod load recovery` read no difference between the two
builds beyond the spread of their runs. This entry gives each handle one descriptor on its log and makes each of the
three reads a seek to that descriptor's end. What a sync makes durable, the bounds, the checkpoints and every stored
record stay as they are. A build with this entry opens a root that a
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
long as a connection of the handle is open, so the descriptor reads the log that the engine writes. That rests on the
duty each store's documentation gives its caller, to keep the directory's entries in place across the open: the held
open finds the log by its name, and it compares no identity and reads no link count. The standard library opens it
close-on-exec, so no child process inherits it. Under the same duty the descriptor stands on the log, on which the
engine holds no record lock, so its close ends none. Entry 386's sentence "no descriptor of the step outlives the step"
stands: the service's set-up takes its write leases ahead of every open of a store, so no held descriptor meets a lease.

**The read.** Each of the three reads is one seek to the held descriptor's end, and its answer is the length. A handle
with no descriptor (a connection with no path, a log absent at the open, a spool file in another journal mode) answers
0. No `Share` stands to hold the descriptor where the first metadata read of the compartment's file fails in the blob
store's `adopt`. Where every check of `admit` and the held open then pass, `adopt` answers that read's own error,
`OpenError::Failed` at "read a compartment file's metadata" with the system's code, and installs nothing.

**The kind is judged once, at the open.** The store judges the opened descriptor by the descriptor's own metadata and
keeps a regular file. A link, a directory, a named pipe, a socket or a device at the name is refused there:

| Store | The answer for an entry of another kind | The answer where a regular file's open fails |
|---|---|---|
| Record store | `OpenError::NotRegularFile` | `OpenError::Failed` at "check the log's length" with the system's code |
| Blob store | `OpenError::NotRegularFile`, and the call answers `Refused` | `OpenError::Failed` at "check the log's length" with the system's code, and the call answers `Unavailable` |
| Spool | `OpenError::Failed` at "find the spool's log as a regular file" with code 0 | `OpenError::Failed` at the same step with the system's code |

An open that the system refuses (a link, a socket, a process out of descriptors) is told apart by one metadata read of
the name. An absent name leaves the handle with no descriptor, and so does a name under an entry that is no directory in
the record store and in the spool. Where that metadata read fails for another cause, the answer is `OpenError::Failed`
with that read's code at "read a store file's metadata" (the record store), "read a compartment file's metadata" (the
blob store) or "read the spool's metadata" (the spool); in the blob store a name under an entry that is no directory is
such a cause. The landed checks of the name refuse each such entry ahead of the engine's open wherever a store opens
its own connection; the held open's judgement decides alone for a named pipe under a connection that a caller hands to
the blob store's `adopt`, which admitted it before this entry. The three length reads judge no kind, and none can hold a
commit.

**What each read does with an error.** The record store's read ahead of a commit and the blob store's read take a failed
seek as 0, as they took a failed metadata read. The spool's read refuses at its step "read the spool's metadata" and its
handle closes, as behind a failed metadata read before this entry.

**The reads that keep the name.** The record store's two reads at its open (`check_length` and the third and fourth
step's budget), the blob store's read in `install`, the first-use steps, and the spool's reads in `sound` and
`empty_log` keep their form. `header_page` still opens the log by its name, now with the spool's `READ_FLAGS`. The open
of the spool's last close as a sole owner, which syncs the log behind a truncating checkpoint that reports complete
(entry 470), keeps its form too. `header_page` under `room` and that last close are the two uses of the name on a live
spool handle.

**The flags.** The record store uses its own table, `READ_FLAGS`. The blob store and the spool each hold a private copy
with the values of the sandbox unit's store and of the service's set-up. Where those two tables hold no value and their
opens refuse, the copies hold 0, as the record store's table does, and the open goes on (the limits). One table in the
core crate was weighed and is not taken: the core holds no operating system's constant.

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
| The same entry, the first cell of a row on the answers of an acknowledgement: "A statement of the write fails, damage is found, or the log's metadata or header cannot be read" | The row stands. What can fail is the seek for the log's length, or the read of its header. |
| `67-the-spool-s-writes-keep-the-log-within-the-frame-bound.md`: "`room` reads `PRAGMA page_size`, `PRAGMA page_count` and the log's length by name, and asks `within`, the function that the frame guard of `open` counts with, whether the log with the file's page count and 8,192 frames more stays within `u32::MAX - 4096` frames." | `room` reads the length as a seek to the end of the handle's descriptor, and as 0 where the handle holds none. `within` still opens the log by its name where it reads the header. The bound and the reserve are those of the later entries. |
| The same entry: "No type of the frozen contract gains a variant; the crate's private `Fault` gains `Open`, which answers a failed read of the log's metadata or header as `Unavailable` and fails the handle, as an engine error does." | `Open` answers a failed seek for the length, or a failed read of the header, in the same way. |
| `67-log-full-answers-unavailable-and-keeps-the-handle.md`: "A failed read of the log's metadata or header still fails the handle." | A failed seek for the length, or a failed read of the header, fails the handle. |
| `348-a-handle-s-first-use-compares-the-log-with-the-engine-s-inde.md`: "A call that can take no share goes on, and its step refuses." | An `adopt` that can take no share runs its checks and the held open. Where they pass, it answers the error of its first metadata read and installs nothing, so no step of it runs. |
| The same entry: "So does a later handle's close beside a compartment admitted with no share." | No compartment is admitted with no share. The sentence ahead of it, on a caller's connection that no handle owns, stands. |

## The cases

The three stores each gain a file `src/tests/held_log.rs`. The cases of H1 to H3 read a read's answer by the pass that
the read starts, under a bound set to the log's length and to one unit above it: a byte in the two stores, a frame in
the spool. No case sleeps or asserts a bound in time. One helper lays the entries and reads the process's descriptor
table for the three, `crates/tod-store-sqlite/tests/support/log_entry.rs`. It binds a Unix socket's name as a fixture, as
`crates/tod-store-sqlite/tests/store_file.rs` does, and stands under `tests` with it, since the case
`one_bind_call_stands_in_the_workspaces_sources` holds the files under `src` to the product's own bind sites.

| Row | The case, in each store's file | What it holds |
|---|---|---|
| H1 | `an_open_takes_a_regular_log_or_none_and_refuses_each_other_kind_at_the_log_s_name` | The open comes up beside no log and beside a regular file and reads that log's length. A link to a file, a link to nothing, a directory, a named pipe and a socket are each refused by the line above. The store's open meets the pipe with no writer, and the landed check of the name answers there. The held open called alone meets it while the case holds it open for reading and writing. That shows how the kind is judged and leaves a wait unread; the no-wait flag is read in H2. The blob store's `adopt` and the spool's `adopt` meet it behind the engine's own open of it. A regular log with no mode bit answers the line's third column with code 13 where the runner's plain open of it is refused |
| H2 | `a_handle_opened_beside_no_log_reads_the_length_of_the_log_that_it_makes` | `create`, `open` and `from_connection` of the record store, the lazy open and `adopt` of the blob store, and `create`, `open` and `open_sole` of the spool each hold one read-only descriptor on the log. Its flags in the process's descriptor table read no-follow, no-wait and close-on-exec, and each read answers the length read by the name. None stands behind the handle's drop, or behind the spool's emptied slot |
| H3 | `a_live_handle_reads_its_own_log_behind_each_entry_laid_at_the_name_and_the_next_open_judges_it` | With the log moved aside and another entry at its name, each read answers the held log's length and the call goes on; the next open judges the name anew. On the spool's header branch the call does not wait and the handle closes, as `a_pipe_at_the_log_s_name_holds_no_append_and_no_acknowledgement` holds for a named pipe with no writer |
| H4 | `a_retired_compartment_leaves_no_descriptor_of_its_log_and_the_next_read_opens_one`, the blob store's | Behind a put that leaves its transaction open no read-only descriptor stands on the log; behind the next read one does |

The record store holds two cases more:
`a_connection_closed_behind_a_denied_rollback_leaves_no_descriptor_of_the_log`, and
`settle_answers_the_held_open_s_refusal_and_leaves_the_entry_and_the_file`, which lays a directory at the log's name
and calls `settle` as behind checks that passed. The blob store holds one more,
`an_adopt_whose_first_metadata_read_fails_answers_its_error_and_leaves_no_log_of_its_own`. Each store holds one for a
failed seek and for a handle with no descriptor:
`a_commit_reads_0_where_the_seek_fails_or_the_handle_holds_no_log`,
`a_put_reads_0_where_the_seek_fails_or_the_handle_holds_no_log` and
`an_append_reads_0_where_the_handle_holds_no_log_and_refuses_where_the_seek_fails`.

Two landed cases change. `file_full_answers_ahead_of_a_failed_read_of_the_logs_metadata` gains the line named above.
`alone_behind_a_kill_a_start_leases_every_store_advises_reads_back_and_releases_ahead_of_the_first_open` of the package
`tod` asserted that behind the set-up the process holds no read-only descriptor of a store's main file or log. It now
counts read-only descriptors on all three stores' main files, logs and indexes. The record store and the spool each
hold one on their log and one on their index. The compartment holds none, and no main file has a read-only descriptor.

## The limits

- *A replaced name.* The three length reads do not see a name that another entry takes behind the open; the store's next
  open does. On a live spool handle the two uses of the name remain. Where the log's length counted in the smallest
  frames leaves no room for the write and the reservation alone fits, `header_page` reads 32 bytes from the file at
  the name. An absent file or a short read fails at "read the log's header" and closes the handle. If all 32 bytes are
  read but the file's length differs from the held log's length, the write returns `LOG_FULL` and the handle stays open.
  The sole owner's last close syncs the file that stands at the name.
- *The spool's header read.* Where the log's length counted in the smallest frames leaves no room for the write and the
  reservation alone fits, `header_page` opens the log by its name with the spool's `READ_FLAGS`. With a named pipe that
  has no writer, a link, a directory or a socket at the name, that open returns at once and the call answers at the step
  "read the log's header" with the write lock released, and the handle closes. So the call does not wait, and the write
  is not made. Where `READ_FLAGS` is 0 the open waits on such a pipe under the write lock. Before this entry a named
  pipe at the name read as a length of 0 and never reached that open; now the held log's length can reach it. With the
  frame bound a handle starts with, an append reaches it beside a log of about 144 GB.
- *Another journal mode.* A spool file that opens in another journal mode holds no descriptor for the handle's life, so
  its reads answer 0 also where a foreign client turns the file to a write-ahead log beside the live handle.
- *One descriptor more.* Each record store handle, open compartment and spool handle holds one descriptor more.
- *The tick*, as the search states it for the binary and the host it read: each log still pays a second device write in
  each kernel tick in which it is written.
- *The host*, as the search states it: a file whose times are read and then written makes the next sync of every other
  file on the host pay the second write.
- *Unproven.* That a write behind a read of the file's times takes a finer time, and that its sync then writes the inode
  through the journal, is a reading of the Linux v6.18 source and of counted device writes. Entry 225 builds the
  workspace's engine to call `fdatasync`. By its reading of the same source, an `fdatasync` on XFS, on a mount without
  `lazytime`, forces no journal write where time stamps alone changed. This entry leaves that statement standing for the
  workspace's build: a changed time alone does not explain the second write that the search counted, and its cause is
  not known here. No trace of this entry names the sync call of the search's binary or what its second device write was.
- *The other form*, a read by the name with the flags at each read, carries the same gain in the loop's passes by the
  search's reading of scratch forms, and pays at a lengthening log: of the record store's first 260 syncs behind a start,
  13 to 47 percent were one device write, against 98.8 percent with the held descriptor and 99.6 percent without this
  entry. Those shares are of a log that lengthens behind a start, and the two device writes at every sync are of the
  service's running loop; no cause of the difference is known here. The other form would have shown a replaced name at
  the next read.
- *A target with no flags.* The two copies of `READ_FLAGS` are 0 off Linux and on a Linux processor other than arm,
  aarch64, x86, x86_64 and riscv64. The record store's table names more processors and is 0 elsewhere too. On such a
  target the held open carries neither flag: an entry laid at the log's name between the engine's open of its log and
  the held open is followed where it is a link, and a named pipe with no writer holds the open. The stores open on those
  targets, as they did before this entry.
