# The one owner of a record store keeps the index of its log in memory
Area: SQLite record store

"Losing a worker or a host loses no work." One state broke that with no error: the engine keeps the index of a log in the file `-shm`, nobody syncs it, and an older page of it that comes back from the disk hides the commits behind it from the next pass, which then empties the log. Now no file holds the index of the service's record store. Engine lines are `sqlite3.c` of SQLite 3.54.1.

1. **Two marks of one type.** `Store<Shared>` is `SqliteStore` as it was. `Store<Sole>` is the form of the one owner, and `create`, `open_held` and `open_held_as_found` alone make a value of it. `Stores`, `Opened` and `Handles` take `Store<Sole>`. The port, `fold` and every commit and read are one code for both forms. The suites of the port and the cases of two workers over one store stay on the shared form.
2. **The file system.** `Store<Sole>` opens the file on the engine's `unix-excl`. Its first lock is a write lock of the process on the main file (`unixFileLock`, 42461), held to the close of the process's last connection, and its index stands in the heap (`unixOpenSharedMemory`, 45685). The engine's exclusive locking mode gives the same two and was built first: it also refuses a second handle inside the process, and 251 landed cases of the package `tod` failed under it.
   - `rusqlite` has no call that asks a connection for the name of its file system. The open names it, and the engine refuses an unknown name there.
   - Where a connection of the `unix` file system in this process has read first, the next one joins its shared lock with no system call (`unixLock`, 42611) and its mapped index (45627). So behind the first read `mapped` looks in `/proc/self/fd` for a descriptor on `-shm`, and the open is refused at `check that this process maps no index file`.
3. **The step without the index file.** `mark` reads the log ahead of the connection's first read and builds an index header with what a recovery over those bytes puts there: the number of the last frame of the last whole commit, the log's salts and the sum stored in that frame. `inspect` takes that header in the place of the file's, so each landed check keeps its order and its words. `counted` holds the engine's own count against it. At the write-again `prefix` requires the reckoned sum and the stored sum of the last frame to equal the header's. The length of a frame stands in the log's header, which the sum covers.
   - The ground: under the lease nobody writes the log between the two readings, so a page of it changes at most once, from the cache's bytes to the disk's. A stored sum and salts that are equal at both readings were the same at the recovery, which held the image it admitted against that sum.
   - A migration writes the log between two folds. The header is then built again behind the migration's commit, which synced the log.
4. **An index file that lies there** is used by no `Store<Sole>`, and a close leaves it. The reads of the host ahead of the open, the checks of mode and kind and `clean_empty_log` treat it as before.
5. **The lock is kept.** The close of any other descriptor of `store.db` in the process drops it. Each place that opens that file, by a search of the sources of both packages: `make` closes the file it created ahead of the engine's open; `drop_logs_advised`, `read_pairs` and `read_named_blocks` return ahead of the open in `first_steps`, as `drop_logs` and `read_pairs` do in `leased` of `main.rs` and `read_pairs` in the drill's holder; `tod check` reads in a process that opens no handle; `clean_empty_log` opens an engine connection behind the handle's close. None stands between a handle's first read and its drop. The engine puts off its own closes (`unixClose`, 42995).
6. **Outside readers.** Another process that reads the record store beside its owner is answered `database is locked`. The service's words answer in its place: `GET /v1/health` and the operator's `status`.
7. **A further handle of the process** is let in and shares the one index. The cases open such handles; the service opens none. It leaves the first-use step to the first handle. It touches no promise.
8. **The drill `kill-after-accept`** closes its record store around its holder and opens it again behind the holder's end, as a successor does. An absent log passes the holder's check only where the marker holds the device and the inode of the main file that stands there. Its prints and its verdict words are as they were.
9. **A road for the cases.** The adapter's feature `fixtures` compiles `Store::with_connection`, by which three cases of `setup.rs` interrupt one lookup of a `Store<Sole>` and read the same row at the next call. The dev-dependencies of `tod` alone turn it on, and a build of the service resolves without them.

## The play

Ten synced commits under a live handle; then bytes of the index file as they stood behind the third come back, laid by hand; then a pass. Rows behind a new open:

| The bytes that came back | The pass | `Store<Shared>` | `Store<Sole>` |
|---|---|---|---|
| The header, 136 bytes | `TRUNCATE` | 3 of 10 | 10 of 10 |
| The header, 136 bytes | `FULL`, and one commit more | 4 of 11 | 11 of 11 |
| The rest of the index | `TRUNCATE` | 3 of 10 | 10 of 10 |

Each pass answered that it was whole, and `integrity_check` read `ok`. No kernel was seen to drop such a page.

## The landed sentences that end

Each stands as it was for `Store<Shared>`.

- `347-the-first-use-step-compares-the-log-with-what-the-engine-adm.md`, limit 11: "**The index's own pages.** The comparison trusts the index header as the engine's record of what it admitted, and the engine syncs no page of the index. Where the kernel's write-back of an index page fails and memory pressure then drops it, a later read finds the page as the device last held it: zeros, which the engine's recovery rebuilds, or an older header that is whole. Under an older header with a count of 0 the step reads nothing of the log; under an older count with the log's salts, the shorter prefix passes. Either way the truncating pass copies no frame behind that count and empties the log, and the call answers `Ok`, so commits behind the older count that the store file does not yet hold are lost, where the engine still reads that count at the truncation. The header rule tells a malformed header from a whole one and detects no older whole header. The base has the same exposure at every checkpoint; no case or run drops the index's pages."
- The same file, on a connection of `unix-excl`: "Beside such a connection the step reads the file at the index's name: a stale file there can pass the comparison or, at a count of 0, skip it, and a missing file is refused." The step reads the header of `mark`.
- `37-three-limits-of-the-adapter-stand.md`: "`open` opens the file on the default VFS." The owner's opens name `unix-excl`.
- `222-the-holder-the-hidden-word-its-three-arguments-and-the-marke.md`: "a record store that no process holds open has no log file, which the byte check refuses by itself". Point 8 stands in its place.

## Limits

- The blob store and the spool keep their index in a file until their own tickets land. For a payload or an accepted post in that state this does not keep "Losing a worker or a host loses no work."
- The ground of point 3 is one page cache over one device. On a device that answers two reads of one block with two contents this does not keep "Losing a worker or a host loses no work."
- A loss of power inside the write-again of a healthy log is as it was: where it damages bytes beside those being written, this does not keep "Losing a worker or a host loses no work."
- A start can find the lease free and the engine's lock not yet (`305-a-root-has-one-owning-process.md`), or an outside program with the store open. It waits the store's 5 s, goes on when the lock comes free, and is else refused as busy. Where that program empties the log as it ends inside the wait, the start is refused at the comparison and the next one opens. It touches no promise.
- No case holds the sync of the commit that raises the form level, since no row differs without it: over a log that held bytes the fold writes the raise's log again and syncs it, over an empty one the next commit's sync takes the raise's frames along, and a level that a loss of power takes back is raised again by the next start. It touches no promise.
