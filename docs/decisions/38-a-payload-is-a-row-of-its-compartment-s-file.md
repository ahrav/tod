# A payload is a row of its compartment's file
Area: Local blob store

`crates/tod-blob-fs` keeps every payload as one row of a SQLite file of its compartment, under a root directory
the adapter owns. The row holds the payload's BLAKE3 hash and its bytes, so one engine commit writes the payload
and its index entry together, the engine's `synchronous=FULL` syncs the log before the commit becomes visible, and a
process kill leaves the row whole or absent. The layout of a compartment's file, verbatim:

```sql
CREATE TABLE blob (id INTEGER PRIMARY KEY, hash BLOB NOT NULL UNIQUE CHECK (length(hash) = 32), data BLOB NOT NULL) STRICT;
CREATE TABLE meta (id INTEGER PRIMARY KEY CHECK (id = 1), compartment BLOB NOT NULL CHECK (length(compartment) = 16)) STRICT;
```

The page size is 1,024 bytes, the journal mode the write-ahead log, the application id `0x546F6442` (1416586306)
and `user_version` 1, the layout number. A compartment's file name is the 32 lowercase hex digits of the
compartment's 16 bytes (the bytes of the id of the scope that bounds it, most significant byte first), then
`.db`; the hex is formatted in the crate, so the name depends on no text form of the core.

Weighed against it was the source brief's form, one file for each payload, written under a temporary name and
renamed into place. That form costs each new payload a file, a directory entry, a sync of the file and a sync
of the directory, and the filesystem rounds each file up to its block size, so a payload of a few hundred bytes
allocates 4 KiB. By a model over the package 1 specification's mix (100,000 events, 75,000 distinct payloads of
mean 4,096 bytes, on 4 KiB blocks that store bytes as written), the payloads take 3,072 bytes for each event, and
the `bytes_per_event` budget of 4,096 leaves 1,024 bytes for each event, which both stores share; one file for
each payload rounds up by about 2,003 bytes for each event, about twice that room. The figure is a model, and
unit PR7 measures both stores. A row shares pages with its neighbours, and a compartment's file is one file whatever its
count of payloads. A compartment's own file keeps the compartment in the key by construction: a get opens only
the named compartment's file, so another compartment never answers for a hash it does not hold. No acceptance
line pins the page size; it is the first lever where a reading of a later unit passes its budget.

The adapter runs no statement that rewrites or compacts a store (`ANALYZE`, `PRAGMA optimize`, `VACUUM`), and
it keeps no bound on the compartments a handle holds open, no checked close, no put of several payloads, no
sweep of leftover private files, no compression and no erasure; each waits for evidence that asks for it.
