# A test fails a build whose engine does not call fdatasync
Area: Workspace

`225-the-compiled-in-engine-is-built-to-call-fdatasync.md` builds the compiled-in engine with `HAVE_FDATASYNC=1`
through the table `[env]` of `.cargo/config.toml`, and names the builds that miss the setting. Every sync of the
engine's Unix layer goes through one routine, whose one call on Linux is `fdatasync`, which the engine's source maps
to `fsync` unless `HAVE_FDATASYNC` is nonzero or `fdatasync` is itself defined. A build that misses the setting is
as correct and slower, and until this entry no test failed it.

## The test

`crates/tod-intake-spool/tests/engine_sync.rs`, an integration test of the spool's crate that Cargo finds by itself,
opens a connection in memory through the binding and drops it, reads the running executable through
`/proc/self/exe`, parses the dynamic symbol table of the little-endian 64-bit ELF file, and asserts of the undefined
names, in one assertion, the four values: they hold `fcntl` or `fcntl64`, the two names under which the GNU library
gives that call, which shows that the parse found symbols; they hold no name that begins `sqlite3_`, which shows
that no shared library supplies the engine; they hold `fdatasync`; and they do not hold `fsync`. The second value
leaves open which archive the link took.

Three conditions keep the test true, and this entry states them, since the builders' comment check refused each
wording of the file's doc comment:

- The test calls the binding alone and names nothing of the spool's crate, whose own code imports `fsync` through
  the standard library's `sync_all`.
- It stands in a crate that links no code of the file destination, `crates/tod-destination-file`, which imports
  `fdatasync` by itself. So it cannot stand among the tests of the package `tod`, which links that crate.
- On a target that is not little-endian 64-bit Linux with the GNU library, it is ignored with a reason.

On the host of this ticket, an aarch64 Linux host with the GNU library whose builds link through the C compiler with
the GNU linker 2.41, the test passes under `cargo test` and under `cargo nextest run -p tod-intake-spool --test
engine_sync` with the table of `.cargo/config.toml`. In a scratch copy with a target directory of its own and the
variable `LIBSQLITE3_FLAGS` exported empty, it fails at its one assertion under both runners, with the four values
`(true, false, false, true)` against `(true, false, true, false)`. An exported variable stands above the table,
which sets no `force`, so that run built the engine without the define.

## The landed sentences this entry narrows

The entry of #225 keeps its bytes; each sentence below reads as stated.

- Its lines 91 to 96: "Nothing reports the difference: the engine lists `HAVE_FDATASYNC` in no compile option", with
  the trace and the archive's symbols as the two ways to see it. The engine test reports it for every build that
  runs the workspace's tests on little-endian 64-bit Linux with the GNU library, under the conditions above and the
  limit below.
- Its lines 136 to 142, on an index of the main file's owner at a masked mode: "the record store's `open` refuses
  the store", and "the spool's open or its first write fails". Both end for an empty index: the record store's
  `open` and the open of a spool's first handle set its mode, as
  `280-the-record-store-s-open-sets-0600-on-an-empty-index-at-a-mas.md` and
  `280-the-spool-s-first-open-sets-0600-on-an-empty-index-and-refus.md` state, for an open that shares no read-only
  handle of the index with another connection of its process (item 5 of each store's entry).
- Its lines 152 to 157: "that ticket widens to the index's mode and its owner, in the record store, the spool and
  the blob store", and "Until that ticket lands, the first deployment keeps the condition that every process that
  opens a store runs as the owner of the store's main file, so that no engine hands a new index to another user."
  Both adapter repairs refuse a repair candidate whose UID differs from the main file's UID and leave its mode
  unchanged, even for a root opener. The spool uses the owner of the read end of a new pipe, which `open` has
  already compared with the owner of `spool.db`, and returns `Failed` at
  `find the spool's log as a regular file`, code 1. The record store returns `Failed` at `open the store file`,
  class `Other`, code 0, if the index is still present at the recheck. Recovery of a foreign-owned index, in
  three stores, moves to a later ticket, with the repair of the log's mode and owner. The condition does not end
  with this ticket: it stands until that later ticket lands, for the log and for an index under another owner, and
  the ticket that limit 1 of the two stores' entries names makes the service's set-up keep it; the note under that
  limit gives the ticket's state when the entries were written.

## What stays

The engine test reads what is linked into its own executable, on little-endian 64-bit Linux with the GNU library
alone. A deploy build made under another environment is not judged. A build that keeps dead code at link time, a
linker that keeps the import of a call whose callers its collection of unused sections removed, and a build that
links the GNU library statically fail the test without a fault of the engine's: the first two can keep the import of
`fsync` from the standard library, and the third leaves no undefined name of the library. The test reads the symbols
that the link selected, and leaves open which define selected `fdatasync`, as the entry of #225 says of the
archive's symbols.
