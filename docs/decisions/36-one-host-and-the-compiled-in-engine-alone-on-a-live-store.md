# One host, and the compiled-in engine alone on a live store
Area: SQLite record store

Every process that opens a store runs on the host that holds its files, on a local filesystem: the
write-ahead log needs memory shared between the processes. Only the engine compiled into the workspace opens
a live store, so no second engine version or build of other options reads or writes the file while a Tod
process holds it. A store directory has mode 0700 and each file in it 0600 whatever the process's umask:
`create` sets both modes explicitly, syncs the empty store file before the engine opens it, and the engine
gives its log and shared-memory files the mode of the store file. `create` names the store directory's
parent by its path twice, once to make the directory and once to sync it, and `open` reads the directory,
the store file and its engine files by name before the engine opens the file by name again; the caller
keeps the store directory and its ancestors in place, writable by the owner alone, for the life of the
handle, and processes of this binary alone create or replace entries in the store directory, since a
checked entry replaced between `open`'s read and the engine's open reaches the engine unchecked.
`open` resolves a relative path against the working directory before the engine sees it, since the
compiled-in engine reads a name that starts with `file:` as a URI.

The unit tests in `src/` keep their stores under the workspace's `target/` directory, found at compile time
from the crate's manifest directory, since the variable `CARGO_TARGET_TMPDIR` exists for integration tests
alone; no code of `src/` reads an environment variable at run time.
