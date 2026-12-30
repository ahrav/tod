# What the mutation runs of ticket 646 added
Area: Invariant tests

The mutation run of 29 December 2026 at `c68eefe9b67e` left 44 missed and 7 timed-out mutants in four files of
`tod-store-sqlite`: `src/layout.rs`, `src/lib.rs`, `src/rows.rs` and `src/store.rs`. This ticket gives each an end by
tests and this entry, and changes no production line. The tool is cargo-mutants 27.1.0 under `.cargo/mutants.toml`. A
row reads `line:column: change` in the file of `src/` that its table or its sentence names, at `aa7b66c22`, where the
tool lists 1,150 mutants of the four files. The four files hold the same bytes at `0202098278b6`, a later commit of the
default branch that this change took in. Each of the 51 rows stands at both commits with its text: in `lib.rs` 2 to 59
lines lower than at the run's commit, in `store.rs` 1 or 2 lines lower, and in the other two files in place. The seven
timed-out rows of the 51 are those of that run. Two rows more, `lib.rs:1430:23` and `1430:47`, are of a line that
landed behind its commit with issue 598.

**Counts.** Before: 44 missed and 7 timed out, by that run. The run at `c68eefe9b67e` is recorded for these files by its
44 missed and 7 timed-out mutants alone, so its caught and unviable counts are not stated. The run at `7fcdff5f946f`, by
a session that built none of the cases, read 1,150 mutants: 1,009 caught, 26 missed, 4 timed out and 111 that did not
compile. In its form a mutant's cases end at the first failure. The earlier run, at `d2d57cc0d01d`,
read 1,150 mutants: 1,007 caught, 26 missed, 6 timed out and 111 that did not compile. It was made in two halves: that
of `lib.rs` in nextest's default form, which starts no further case behind a failure and waits for the cases that still
run, and that of the three other files in the form that ends at the first failure. In both runs the missed mutants are
the 23 equal builds and the 3 limits of this entry and no other, and each of the 18 rows with a case is caught.

**Cases, 18 missed rows.** Each case passes on the unchanged code and failed with its row laid by hand. The unit tests
hold all of them: `repair.rs` those of `index_owner_only` and `repair_mode`, `src/tests/trees.rs` the landed one, and
`src/tests.rs` the others.

| File | Function | Row | Case |
|---|---|---|---|
| `lib.rs` | `admit` | `1153:28: replace && with \|\|` | `from_connection_refuses_a_connection_of_no_file_at_its_locking_mode` |
| `lib.rs` | `migrate` | `1053:34: replace < with <=` | `the_fourth_step_sets_no_page_limit_where_the_connection_s_own_limit_equals_it` |
| `lib.rs` | `migrate` | `1061:27: replace < with <=` | `the_fourth_step_at_the_present_form_level_runs_no_raise` |
| `lib.rs` | `rewrite_prefix` | `1546:33: replace \|\| with &&` | `the_rewrite_refuses_other_salts_and_a_header_that_fails_its_checksum_ahead_of_its_write` |
| `lib.rs` | `read_files` | `1639:32: replace \|\| with &&`; `1639:40: replace < with <=` and `with ==` | `a_held_pair_is_judged_at_a_page_of_512_bytes_and_at_no_smaller_or_uneven_one` |
| `lib.rs` | `walk` | `1825:25: replace & with ^` and `with \|` | `the_valid_frames_of_a_log_in_either_checksum_order_are_walked` |
| `lib.rs` | `walk` | `1823:23: replace / with %` | `the_walk_reads_a_log_once_for_its_header_and_once_for_each_piece` |
| `lib.rs` | `preflight` | `1946:20: replace match guard log.is_file() with true` | `a_link_at_the_log_s_name_passes_the_preflight_at_a_text_past_the_frame_bound` |
| `lib.rs` | `index_owner_only` | `2169:23: replace match guard absent(&error) with true` | `an_index_whose_metadata_cannot_be_read_fails_the_repair` |
| `lib.rs` | `repair_mode` | `2181:33: replace \|\| with &&` | `the_repair_refuses_a_pipe` |
| `lib.rs` | `repair_mode` | `2181:56: replace \|\| with &&` | `the_repair_refuses_a_file_whose_owner_changed_between_the_two_reads` |
| `rows.rs` | `logged` | `207:55: replace < with <=` | `r8_a_rowid_in_two_leaf_images_at_one_version_takes_the_row_of_the_lower_page` |
| `rows.rs` | `row` | `338:13: replace < with <=` | `r1_a_row_with_a_key_of_no_byte_is_read` |
| `rows.rs` | `integer` | `371:9: delete match arm 8` | the landed `a_row_with_an_integer_of_each_width_passes` |
| `store.rs` | `Inner::copy` | `423:27: replace match guard primary(&error) == SQLITE_BUSY with false` | `a_busy_reading_behind_a_commit_leaves_the_handle_usable` |

Five of these cases need a sentence beside their text.

- `lib.rs:1053:34` of `migrate`: the function lowers a connection's page limit to the fourth step's where its own stands
  above it. The case refuses each later set of `max_page_count` by an authorizer and holds the boundary as the code has
  it. Its refused leg shows that the authorizer acts, and promises nothing of a connection whose authorizer refuses the
  pragma where the step's limit stands below the connection's own.
- `lib.rs:1061:27` of `migrate`: ticket 190's entry reads this row as equal, since a raise at the present form level
  changes no row. That reading ends here. `from_connection` keeps a caller's hooks, and a progress handler that
  interrupts the raise parts the two answers.
- `lib.rs:1823:23` of `walk`: the count of the reads comes from `syscr` of `/proc/thread-self/io`, through the landed
  helper `thread_io`. The case judges the row wherever that file is readable. Where it is not, the case fails on the
  unchanged code unless `TOD_NO_PROC_IO` is set, and under that variable the tool lists the row as missed.
- `lib.rs:2181:56` of `repair_mode`: the case reads one file under two owners. Linux gives root the files of
  `/proc/<pid>` once the process has no memory left, so the status file of a child that ends between the two reads
  changes its owner, and a handle held across the reads keeps its inode. An ending process drops its memory ahead of its
  open files, so the end of the child's output orders the second read behind the change. The case stands under
  `cfg(target_os = "linux")`. Where both reads show the owner of `/proc`, as in a run as root, the case prints a line
  and passes over the check of two owners, and the tool lists the row as missed.
- `store.rs:423:27` of `Inner::copy`: the case meets an engine error of the busy family. `PRAGMA wal_checkpoint` answers
  a held lock in its row, also beside the fixture `peer_checkpoint_lock`, whose NOOP reading answered `(0, 2, 0)`. The
  error comes from the statement's compilation, which loads the schema of each attached file that the connection holds
  none of. The schema of the case's second file loads once, at the attach. The case then edits that schema so that it
  loads no more, and reads a missing table of the file: by that read the connection drops the loaded schema, and without
  it the reading behind the commit meets no lock. `BEGIN IMMEDIATE` locks each attached file until the commit ends, so a
  peer locks that file from the authorizer's call for the reading, which stands ahead of the schema's load. The
  case clears the connection's busy handler ahead of that commit, so the reading ends with no call of `poll`.

Under `lib.rs:2181:33` of `repair_mode` the earlier run read `the_repair_refuses_a_pipe` red beside
`the_repair_refuses_a_file_whose_owner_changed_between_the_two_reads`, and in the later run the case of the two owners
failed first.

**Equal builds, 23 missed rows.** No caller that the code or its contract admits tells the two builds apart. The
configuration takes no entry and no skip attribute for them, by "Report equivalent mutants in the raw count", so the
tool lists each as missed. Each row was laid by hand and both builds gave the same answers on the inputs named here. For
the first four functions the reason is the sentence of `190-what-the-mutation-runs-of-ticket-190-added.md`, which holds
at `aa7b66c22`; that entry reads `compare` under its earlier name `holds`. The rows of `compare` are equal by its
production callers, which pass the rows of the scratch layout, text or null: a call that passed a number would part the
builds.

| File | Function | Rows | Count | Reason | Inputs compared |
|---|---|---|---|---|---|
| `layout.rs` | `compare` | `195:67` and `196:64: replace == with !=` | 2 | ticket 190's entry | the catalogs of a table `abcdefgh` and of a table `abcddcba`, whose 8 bytes read alike from both ends, each with the cell `name` stored as a number of the same bytes |
| `lib.rs` | `SqliteStore::adopt` | `723:26: replace match guard !dir.as_os_str().is_empty() with true` | 1 | ticket 190's entry | a connection to a store file; a connection of no file |
| `lib.rs` | `open_file` | `1990:9`, `1991:9` and `1992:9: replace \| with ^` | 3 | ticket 190's entry | a store file; a link to it |
| `store.rs` | `records_due` | `1084:43: replace < with <=` | 1 | ticket 190's entry | a cursor key of an earlier kind than the index's; one of a later kind |
| `lib.rs` | `READ_FLAGS` | `130:12`, `137:11`, `139:14` and `150:12: replace \| with ^` | 4 | the two operands of each arm share no bit | the constant takes no input: each arm's operands under both operators, `0o104000`, `0o400200`, `0o440000` and `0o404000`, and the constant on this target, `0o104000` |
| `lib.rs` | `READ_FLAGS` | `137:11`, `139:14` and `150:12: replace \| with &` | 3 | the constant takes its arm by the build's target; the run built for Linux on `aarch64`, whose arm is that of line 130, and these three arms give that build no value | with each arm changed, the constant on this target, `0o104000`: a read through `same_file` of a store file, which opens; one of a link to it, which does not |
| `rows.rs` | `integer` | `375:61: replace \| with ^` | 1 | `value << 8` holds no bit of the byte | the bytes `01 02`, 258; the bytes `ff 80`, -128 |
| `rows.rs` | `varint` | `386:39` and `388:30: replace \| with ^` | 2 | `value << 8` and `value << 7` hold no bit of the byte and of its low 7 bits | the bytes `81 00`, 128; nine bytes `ff`, `u64::MAX` |
| `lib.rs` | `migration_page_limit` | `2104:52: replace - with +` and `with /` | 2 | a frame is a page size plus 24 bytes, an even number with an odd factor above 1, so it divides neither 4,095 nor 4,096, and 4,095, 4,096 and 4,097 bytes round up to one count of frames; the same holds by arithmetic, with no build compared, for 65,535, 65,536 and 65,537 bytes under the sector of QNX | with the sector of 4,096 bytes: pages of 512 bytes, 8 frames; pages of 4,096 bytes, 1 frame |
| `rows.rs` | the compile-time block of `rows.rs` | `37:14: replace < with ==` and `with >` | 2 | the loop then checks no kind; the block's value is `()`, and the unchanged block passes, so the built code is the same | the row reads of `r1_a_row_with_a_key_of_no_byte_is_read` and of `r8_a_rowid_in_two_leaf_images_at_one_version_takes_the_row_of_the_lower_page` |
| `rows.rs` | `longest_key` | `47:5: replace longest_key -> usize with 0` and `with 1` | 2 | that block is its one caller, and 64 or 65 bytes stay within `LOCAL`, 489 | the same two row reads |

On a Linux target of another arm the `&` row of that arm of `READ_FLAGS` is live, and `lib.rs:130:12: replace | with &`
is equal in its place. Both runs were made on `aarch64` and none on another target, where such a change is a mutant like
any other and is not judged here.

**Limits, 3 missed rows.** No seam of the code lets a case lay the fault.

| File | Function | Row | Fault | Absent seam |
|---|---|---|---|---|
| `lib.rs` | `preflight` | `1947:23: replace match guard !absent(&error) with false` | a file system that fails the metadata read of the log's name and of no neighbour's | a read of that name that a case can fail: `preflight` reads the metadata itself. A name too long for the log's metadata is too long for the journal's, whose error is then the answer. In a mount namespace, a FUSE mount at the log's name whose connection is closed answers `ENOTCONN` there, and the journal's name reads as absent. Both reads were run once by hand on one host, and no case holds them: they need `/dev/fuse`, which no check of the repository asks of a host |
| `store.rs` | `poll` | `136:39: replace < with <=` | a clock reading equal to the wait | `poll` takes its wait as a value and reads the system's clock inside its handler; a wait of zero parts the builds only where two readings are equal |
| `store.rs` | `checkpoint` | `332:54: replace < with <=` | a clock reading equal to the wait | `checkpoint` reads the system's clock at its entry and in its handler, as `poll` does |

**Timed out, 9 rows.** Seven are those of the run at `c68eefe9b67e`, and the two of `not_as_written` are of the line
that landed behind that commit with issue 598. A timeout stands outside the missed count, as "What the mutation runs of
ticket 215 added" counts it, and no case is written for one: nextest bounds no case of this package, so in a form that
waits for the cases that still run, a landed case that has started and waits runs to the tool's bound whatever a new
case answers. A run that ends at the first failure ends such a mutant where a case fails ahead of the loop. Each of the
seven rows was laid by hand, and the cases named here still ran behind 120 seconds.

| File | Function | Row | The loop that the change leaves open |
|---|---|---|---|
| `layout.rs` | `fill` | `326:17: replace < with ==` | the page loop of `fill`: it ends behind a page of 64 rows alone, so the third step of each new store reads empty pages without end |
| `layout.rs` | `fill` | `326:17: replace < with >` | the same loop, which then ends behind no page |
| `lib.rs` | `MAX_FRAMES` | `95:50: replace - with +` | the piece loop of `later_commit`. `a_log_past_the_frame_bound_is_refused_ahead_of_the_directory_handle` makes a sparse log of 143,863,823,112 bytes, which the raised bound admits; `past_zeros` reads it to its end, and `later_commit` then takes the checksum of each frame |
| `lib.rs` | `MAX_FRAMES` | `95:55: replace + with *` | the same loop, in the same case |
| `lib.rs` | `SqliteStore::enter_by` | `540:22: replace \|= with &=` | the same loop, in the same case: the log's group bit no longer refuses the open, and the log of one byte less is read |
| `lib.rs` | `not_as_written` | `1430:23: replace - with /` | the frame loop of `not_as_written`: behind a run of zero frames the changed line sets the place of the next read near the log's start, at byte 1 where the frames start at byte 32, so the loop reads the same part of the log again |
| `lib.rs` | `not_as_written` | `1430:47: replace % with +` | the same loop: the next read stands one frame behind the start of the frames that the function reads, near the log's start where the engine admits none, so the loop reads the same frames again |
| `store.rs` | `poll` | `133:18: replace == with !=` | the engine's retry of a held lock: each call of the handler behind the first starts the wait anew, so `an_as_found_open_of_an_old_store_beside_a_filled_log_under_a_held_write_lock_fails_busy` waits without end |
| `store.rs` | `checkpoint` | `332:35: replace && with \|\|` | the engine's retry of a held lock and, beside it, the loop of `checkpoint` over an uncounted answer: a patient pass never gives up, as in `a_busy_step_answers_busy_leaves_the_store_usable_and_runs_again` |

The forms read these rows as follows. `layout.rs:326:17`, both rows, `lib.rs:95:50` and `lib.rs:1430:23` timed out in
both runs. `lib.rs:540:22` and `lib.rs:1430:47` timed out in the earlier run and are caught in the later one, by a case
that fails first. `store.rs:133:18` and `332:35` are caught in both, by the landed
`a_handle_of_create_or_open_waits_for_a_held_lock_and_answers_busy_at_its_wait`. `lib.rs:95:55` is caught in both, by
`the_fourth_step_sets_no_page_limit_where_the_connection_s_own_limit_equals_it`, a case of this ticket; with every case
run it reaches the bound.

**What the tool generates no mutant for.** cargo-mutants 27.1.0 replaces a function's body, an operator, and a match arm
or guard. On the group's lines it changes no number, such as the 512 of `read_files` and the 4,062 of `MAX_FRAMES` in
`lib.rs` and the 12 of `row` in `rows.rs`, and it drops no statement, such as the reset of `began` in `poll` of
`store.rs`.
