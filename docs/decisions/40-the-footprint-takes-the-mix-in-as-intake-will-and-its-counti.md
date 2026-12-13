# The footprint takes the mix in as intake will, and its counting rule
Area: Measures

The module `footprint` of the library target of the package `tod` takes the mix, or its first events for a test,
in at seed 0 as intake will: the events in mix order, in chunks of 30 (the intake commit bound), each chunk one
commit of its events and the `SourceCursor` of the chunk's first event's source, after one `put` of each event's
payload. The routine makes its two stores itself, the record store in `records` and the blob store in `blobs`
under the directory it is given, the blob store with `NoSync`, since the wiring's `Full` syncs each new payload
and the reading counts bytes, not syncs. It writes events and source cursors only, and runs only the statements
the two adapters run for a commit and a put: none that rewrites or compacts a store. One stepped clock, at the
start plus `i` while event `i` goes in, is the record store's host clock, and every time and id the routine
writes derives from the event's index and its keyed stream, so two runs write the same rows. An id that cannot
be minted, a text the record types refuse, a refused put and a refused commit are each an error.

The routine returns its own tallies beside the footprint: the events it committed, the puts whose pair of
compartment and returned hash it had not seen before in the run, and those payloads' summed length. They show
that the whole mix went in. That a store keeps a repeat once is shown by the blob store's acceptance case and
by the row count of each compartment's file in `mix::on_disk::footprint_of_2000_events_equals_a_walk_and_reads_back`.

**The counting rule.** After the mix is taken in and both stores are dropped, the footprint is the sum, over every
regular file under the two store directories, of the bytes the filesystem allocates to the file: its block count
times 512. Directories are not counted, and the routine fails where a name ending in `-wal` or `-shm` remains.
`hot_bytes` is that sum; `bytes_per_event` is that sum divided by 100,000, printed exactly. Both are read on a
local filesystem with 4 KiB blocks that stores bytes as written.

**The line.** The pure function `measured_line` of the library returns a measure's line from the routine's result,
and only for 100,000 events, 75,000 writing puts, a distinct sum of at least 307,200,000 and a byte sum not
below the distinct sum; for any other result it returns none. Each of the two bench mains is one call of
`footprint::bench`, which takes the whole mix in under `CARGO_TARGET_TMPDIR`, removes its directory by name
before and after, and prints what `measured_line` returns for that run's own result, or prints nothing to
standard output and exits with a failure. The benches run at seed 0 and read no environment variable.

The ignored case `mix::footprint_split` takes the full mix in and prints the record store's bytes, the blob
store's bytes, the distinct payloads' summed length, the blob store's bytes beyond it and the count of distinct
payloads, each store figure from the case's own walk of its directory.
