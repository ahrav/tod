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
drill removes it by name before `load::removed` removes the rest. The hidden word requires it: `drill::kill::hold`
reads the type of `<directory>/drill`, without following a link, and on any other answer than a regular file it
returns at once and opens nothing, so the binary prints the existing usage line, `cli::USAGE`, on standard error
and exits 2, as it does for an unknown word. Every malformed form of the hidden word (a missing or extra argument,
a number with a sign or another character, a number past `u64`) reads the same. No usage line names the hidden
word. The case `the_hidden_word_given_a_directory_with_no_marker_reads_status_2_and_opens_nothing` gives it a root
that the service's wiring set up and that root's data directory, neither of which holds a marker, and reads each
name, size and inode of the root unchanged.

With the marker in place the holder opens the stores of the drill's world under the directory alone, at
`var/tod/data`: the record store and the blob store through `stores::open_on`, with the record store on a clock
fixed at the reading it was given, and the sink through the hooked form. Its closure prints `accepted` and one
line end on standard output where the record it is handed is that write's `Deliver` and `Synced` alone, so the
report stands for one send of the holder; it then reads standard input to its end, so the holder ends with its
parent, and exits with status 3. The holder opens no spool and reads no source. Its ids draw from `InMemoryEntropy`
seeded by the seed itself, where the world's draw from its complement, so the holder's worker id differs from the
successor's. It claims the one task of the store, requests one effect to `test` and dispatches it. A holder whose
dispatch returns exits 0 having printed no report, and any failure of a step exits 1 with nothing on standard
error; `main` releases its lock of standard output before it calls `drill::kill::hold`.

`drill::world::run`, `judge` and `play` take the path of the binary that they start as the holder. `main` passes
its own path, from `std::env::current_exe`, and a case passes the built binary's, `CARGO_BIN_EXE_tod`. The drill
starts the holder with standard input and standard output on pipes and standard error on the null device, reads
one line, kills the holder with `SIGKILL` and waits for its exit. A drill waits on the holder's line and on its exit alone:
it reads no wall clock and sleeps nowhere.
