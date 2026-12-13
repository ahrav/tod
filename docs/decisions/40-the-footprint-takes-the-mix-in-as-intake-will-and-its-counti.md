# The footprint takes the mix in as intake will, and its counting rule
Area: Measures

The module `footprint` of the library target of the package `tod` takes the mix, or its first events for a test,
in at seed 0 as intake will: the events in mix order, in chunks of 30 (the intake commit bound), each chunk one
commit of its events and the `SourceCursor` of the chunk's first event's source, after one `put` of each event's
payload. The routine makes its two stores itself, the record store in `records` and the blob store in `blobs`
under the directory it is given, the blob store with `NoSync`, since the wiring's `Full` syncs each new payload
and the reading counts bytes, not syncs. The directory, made with mode 0700 where it is absent, must hold neither
store path when the routine starts; the routine checks that once, before it makes the record store, and the
caller holds the directory alone from the call until the routine returns, so a failed take-in leaves no record
store beside another writer's blobs. It
writes events and source cursors only, and runs only the statements the two adapters run for a commit, a clock
reading and a put: none that rewrites or compacts a store. One stepped clock, at the start plus `i` while event
`i` goes in, is the record store's host clock, and the routine reads the store's clock before each commit, so
the commit raises the store's clock mark to the time of the chunk's last event; every time and id the routine
writes derives from the event's index and its keyed stream, so two runs write the same rows. An id that cannot
be minted, a text the record types refuse, a refused put, a failed clock reading and a refused commit are each an
error.

The take-in itself is `footprint::take_in(records, blobs, step, events)`, over any pair of the two ports: it
mints the ids, calls `step` with the time of each event before that event's put, and returns at the first error
with no later call. `footprint` calls it with its own two stores and a `step` that sets the stepped clock. The
case `mix::on_disk::take_in_puts_each_chunk_before_its_commit_and_stops_at_a_refusal` calls it with a pair that
records each call, and compares the whole order of steps, puts, clock readings and commits, and the last call
after a planted refusal of a put, a reading and a commit.

The routine returns its own tallies beside the footprint (`Footprint`): `events`, the events it committed;
`writes`, the puts whose pair of compartment and returned hash it had not seen before in the run, from its own
set of pairs, which is no count of the rows the store wrote; `distinct_bytes`, those payloads' summed length; and
`bytes`, the footprint below. They show that the whole mix went in. That a store keeps a repeat once is shown by
the blob store's acceptance case and by the row count of each compartment's file in
`mix::on_disk::footprint_of_2000_events_equals_a_walk_and_reads_back`.

**The counting rule.** After the mix is taken in and both stores are dropped, the footprint is the sum, over every
regular file under the two store directories, of the bytes the filesystem allocates to the file: its block count
times 512. Directories are not counted. The routine fails where a name ending in `-wal`, `-shm` or `-journal`
remains, where the directory or a store path is a link, and where a store directory holds an entry that is neither a regular file
nor a directory. `hot_bytes` is that sum; `bytes_per_event` is that sum divided by 100,000, printed exactly. Both
are read on a local filesystem with 4 KiB blocks that stores bytes as written. The case
`the_footprint_fails_where_an_engine_log_remains` plants each log name in a real footprint's directories after
the routine returned and checks `footprint::allocated`, the routine's count step, since the routine drops its
stores and counts in one call and a test reaches no point between the two.

**The line.** The pure function `measured_line` of the library returns a measure's line from the routine's result,
and only for 100,000 events, 75,000 writing puts, a distinct sum of at least 307,200,000 and a byte sum not
below the distinct sum; for any other result it returns none. Each of the two bench mains is one call of
`footprint::bench(measure, scratch)`, which prints the line `footprint::run(measure, scratch, 100,000)` returns,
or the failure it returns on standard error. `run` refuses a `measure` outside `MEASURED` before it touches the
disk, resolves `scratch` to an absolute path once, holds `stores::claim` on `scratch/<measure>` for the whole run
so a second run of the same measure fails at once, removes the stores' files in `scratch/<measure>` by name
before the take-in, and again after it unless the take-in stopped before it made a store (a refused directory),
and returns what `measured_line` returns for that run's own result. On any failure
the bench prints nothing to standard output, one line on standard error that names the failed step (with the
tallies where `measured_line` returns none), and exits with a failure; the take-in's error is the one reported
where the removal after it fails too. `scratch` is a directory the caller keeps for this use alone: the measure
allowlist confines the name, and the lock excludes only other runs that take it. The benches run at seed 0 and
read no environment variable. A reading stands for A10 only from a scratch directory on a local filesystem with
4 KiB allocation units and no compression; the operator who states a reading or a split verifies that
filesystem and records it beside the figures.

The ignored case `mix::footprint_split` takes the full mix in and prints the record store's bytes, the blob
store's bytes, the distinct payloads' summed length, the blob store's bytes beyond it and the count of distinct
payloads, each store figure from the case's own walk of its directory.
