# The holder, the hidden word, its three arguments and the marker file
Area: Drills and loads

The holder of `kill-after-accept` is a child process of the drill: the same binary, started under the hidden word
`drill-holder` (`cli::HOLDER`) with three arguments, `tod drill-holder <directory> <store clock ms> <seed>`. The
directory is the drill's run directory, the store clock's reading is the drill's store time when it starts the
holder, in milliseconds, and the seed is the drill's seed, each number in decimal digits alone. The holder is a
second process, so the reading and the seed reach it as arguments: the holder's lease is judged by a time the drill
chose, and a replay by seed draws the same holder, where a reading of the host's clock in their place would rest
the successor's `LeaseHeld` and the replay on a wall clock.

The marker file is a regular file named `drill` (`drill::kill::MARKER`), made with mode 0600 by a call that fails
where the name exists. The drill writes it into its run directory before it starts the holder, and a passing
drill removes it by name before `load::removed` removes the rest; the world removes that name only where its own
`mark` made the file. `World::build` opens the run directory once,
as soon as it is made, and keeps that handle. On Linux `World::mark` creates the marker through the handle's
entry under `/proc/self/fd`, so the name resolves in the directory the world built and in no directory put under
its name; where `/proc` is not mounted the marker is not made and the drill reads `invalid`. On a target other
than Linux the standard library holds no call that creates a name in an open directory, so there the marker is
created by its path. The case `the_marker_stands_in_the_directory_the_world_built_whatever_its_name_holds`
renames the run directory away, places another directory under its name and reads the marker in the directory
the world built, with no entry in the other. The hidden word requires the marker and the drill's
private layout. Before it opens a store or the sink, `drill::kill::hold` reads by name, without following a link
at the last component, that `<directory>/drill`, the record store's file and the sink are regular files of the
run's user with one link and no group or other bits, that the data, records and blobs directories are private
directories of the run's user, and that each directory from `<directory>` down to the data directory is a
directory of the run's user that no group or other user can write (`stores::refused`). The check holds the record
store's log, `store.db-wal`, to the rule of the store's file, a regular file of the run's user with one link and no
group or other bits, since the byte check behind it reads the log's length through its name and follows a link
there; the case `the_hidden_word_refuses_a_marked_directory_whose_record_log_is_a_link` reads exit 1 from a marked
wired root with its own log, and status 2 with the usage line and no open under the root once a link stands at
the log's name. Behind its first read of
the marker the holder resolves `<directory>` once to an absolute path and uses that one root for the layout and
for this check, so a directory inside the root is judged as inside it however the caller spelled the root: the
exceptions of `stores::refused` for a directory of the system's first user or one with the sticky bit hold above
the root alone. The case
`the_hidden_word_refuses_a_relative_marked_root_whose_chain_holds_a_sticky_writable_directory` gives the built
binary the marked run directory of a world that the case holds open, by its absolute path and by its name from
the directory above it. With `var` at mode 0700 both spellings pass the layout check and exit 1, since the store
holds no task. With `var` at mode 1777, which any user can write under the sticky bit, both read status 2 and the
usage line, with the run directory unopened. The
holder then reads that the
record store's file and its log together hold at most 8 MiB, `drill::world::STORE_BUDGET`, by
`drill::world::budgeted`, the check that the world's snapshot runs ahead of its scan: the holder scans the task
kind to find its one task through a handle of its own, which the budget on the world's handle does not guard. The
case `a_store_past_the_byte_budget_makes_the_holder_refuse_ahead_of_any_scan` gives the holder a marked run
directory whose log reaches the budget, where it opens the stores and finds the one task, and the same directory
with one byte more, where it answers as for a layout it refuses; every failure from the first open on answers the
other way, with status 1, so that answer comes from ahead of the opens and of any scan. On any other answer of
these reads, a store past the budget among them, it
returns at once and opens nothing, so the binary prints the existing usage line, `cli::USAGE`, on standard error
and exits 2, as it does for an unknown word. These reads are by name: they hold for a layout whose names stay in
place from the check through the opens, and a rename by the run's user between the two stands outside them.
Every malformed form of the hidden word (a missing or extra argument,
a number with a sign or another character, a number past `u64`) reads the same. The holder asks for the marker in
two places. Its first step reads `<directory>/drill` as a regular file, ahead of the read of the run's user and
of the resolution of the directory's path, so an unmarked directory reads status 2 with the usage line also where
one of those two steps fails; a failure of either behind a marker exits 1. The layout check then requires the
marker again, as a private file of the run's user. The case
`the_hidden_word_given_an_unmarked_directory_whose_path_does_not_resolve_reads_status_2` holds the first place: a
relative directory given from a working directory that was removed reads status 2 and the usage line, where the
layout check alone would exit 1 with no line. No usage line names the hidden
word. The case `the_hidden_word_given_a_directory_with_no_marker_reads_status_2_and_opens_nothing` gives it a root
that the service's wiring set up and that root's data directory, neither of which holds a marker, and reads each
name, size and inode of the root unchanged. The case
`the_hidden_word_refuses_a_marked_directory_whose_stores_or_sink_stand_behind_a_link` gives it a marked directory
whose `var` is a link to a wired root, and a marked wired root whose sink is a link to another file, and reads
status 2 with the wired root's names, sizes and inodes and the other file's bytes unchanged. The case holds the
wired root's stores open through both rows, as a drill's world holds its own: a record store that no process
holds open has no log file, which the byte check refuses by itself, and the rows would then pass with the layout
check taken out.

With the marker in place the holder opens the stores of the drill's world under the directory alone, at
`var/tod/data`: the record store and the blob store through `stores::open_on`, with the record store on a clock
fixed at the reading it was given, and the sink through the hooked form. Its closure prints `accepted` and one
line end on standard output where the record it is handed is that write's `Deliver` and `Synced` alone, so the
report stands for one send of the holder; it then waits on standard input with one read of one byte, so the
holder ends with its parent, and exits with status 3. The wait ends on the end of the stream, on a byte or on a
failed read and reads no clock: the drill sends nothing on that pipe and holds it open up to the kill, and the
case `a_byte_on_the_holders_pipe_ends_its_wait_as_the_end_of_the_stream_does` starts the built holder on a
world's marked run directory and reads status 3 and the report from a pipe at its end and from a pipe that holds
two bytes, of which the holder leaves the second. The run directory is the drill's own and no root of a service:
the world's process holds the lease on its data directory from the world's build to `World::remove`, as
`305-a-root-has-one-owning-process.md` states for each caller of the set-up, and the holder opens the stores
beside that lease through `stores::open_on`, which takes no lock. The holder opens no spool and reads no source. Its ids draw from `InMemoryEntropy`
seeded by the seed itself, where the world's draw from its complement, so the holder's worker id differs from the
successor's; it mints its worker id before it opens the stores, and a reading past the worker id's range exits 1.
It claims the one task of the store, requests one effect to `test` and dispatches it. A holder whose
dispatch returns exits 0 having printed no report, and any failure of a step exits 1 with nothing on standard
error; `main` releases its lock of standard output before it calls `drill::kill::hold`.

`drill::world::run`, `judge` and `play` take the path of the binary that they start as the holder. `main` passes
its own path as `drill::kill::image` gives it, and a case passes the built binary's, `CARGO_BIN_EXE_tod`. On
Linux `image` gives `/proc/self/exe` itself, the running image's entry, so the holder is the image that runs the
drill whatever file stands at the binary's path by then, and `main` reads no file name through
`std::env::current_exe`; where `/proc` is not mounted the holder does not start and the drill reads `invalid`. On
another target `image` gives the path that `std::env::current_exe` reads. The ticket's sentence that the binary
passes its own path is read so: its own path is the running image's entry. The case
`the_holder_is_the_running_image_whatever_stands_at_the_binarys_path` runs the drill from a copy of the built
binary whose name is removed before its start, with a planted program at the path that `std::env::current_exe`
reads for that process, and reads `pass` and no start of the planted program. The drill
starts the holder with standard input and standard output on pipes and standard error on the null device, reads
at most the report's nine bytes, up to the first line end, kills the holder with `SIGKILL` and waits for its exit.
The holder discards the byte it reads of standard input. A drill waits on the holder's line and on its exit alone:
it reads no wall clock and sleeps nowhere.
