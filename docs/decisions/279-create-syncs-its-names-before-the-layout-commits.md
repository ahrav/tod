# Create syncs its names before the layout commits
Area: SQLite record store

This replaces in part `160-the-record-store-syncs-its-directory-at-open-and-quarantines.md`: the place of
`create`'s two directory syncs and the rule for a `create` that failed at one of them. That entry put both syncs
behind the layout's commit, so a `create` that failed at a sync left a store that a later `open` admits, while the
store directory's name in its parent stood behind no passed sync of the parent: `open` syncs the store directory
and not the parent. That entry made the removal of what such a call left a duty of the caller, and the wiring of
the two stores (`crates/tod/src/stores.rs`), the caller that makes a host's stores, leaves what such a call made in
place. The intake spool's `create` syncs its directory and the parent before its layout commits
(`67-sync-the-log-s-name-before-the-layout-commits.md`), and the blob store's `create` syncs the root's parent
before it writes its marker, so three stores held two rules for a failed sync of a store's name in its parent, and
a duty of the caller that the wiring leaves undone is a weak answer to it. The rest of that entry stands, and its
bytes stay as they are.

## The order

In `make`, behind the switch to the write-ahead log and the check of its answer, `create` reads the schema once,
with `SELECT count(*) FROM main.sqlite_schema`, syncs the store directory's handle at the step
`sync the store directory`, syncs the parent's handle at the step `sync the store directory's parent`, and then
runs the layout's transaction at the step `write the first layout`, with no directory sync behind it. The switch
alone makes neither the log nor its index: SQLite 3.54.1 runs the change of the journal mode through a rollback
journal and opens no log, and the next read transaction opens the log with the create flag and maps the index,
which that map creates. The read makes both names ahead of the store directory's sync, so that sync covers them;
the layout's commit makes no name, and behind the call the directory holds `store.db`, `store.db-shm` and
`store.db-wal`, the three names it held at the parent's sync. The store directory's sync also covers the engine's
unlink of the rollback journal that the switch used, which comes behind the engine's own directory sync. An engine
error of the read is answered at the step
`switch to the write-ahead log`, as the spool answers its read there; no step string is added. The handles open
where they opened: the parent's before the store directory is made, and the directory's once its mode is set and
before `store.db` is created. Each answer keeps its class and code. Adapters share no code, so the lines are this
crate's own.

No sync stands behind the commit. The commit makes no name, and a last sync that failed would add a third way to
answer `Failed` behind a committed layout, the one behind which a name may not be durable. The spool keeps a last
sync of its directory behind its commit; this store has none.

`create`'s sync calls run in this order: `store.db`, by `create`, before the engine opens the file; the engine's
four syncs of the switch, which are its journal, the directory behind the journal's first sync (its result
unchecked), the journal again and `store.db`; the store directory, by `create`; the parent, by `create`; the log
behind its header, inside the layout's commit; the directory, by the engine, behind the log's first sync (its
result unchecked); and the log, at the layout's commit. Before this entry the log's two syncs and the engine's
directory sync came sixth to eighth, and `create`'s two directory syncs ninth and tenth.

## What a failed create leaves

- **The directory's sync or the parent's sync fails, or its handle could not be opened.** `create` answers
  `Failed` at that sync's step, with the class and code it answered before. No layout has committed: the
  directory holds `store.db` with the header that the switch wrote, the index, and a log of 0 bytes.
  With no further fault, `open` answers `ApplicationId { found: 0 }`. Under an exclusive lock on the main file,
  cleanup requires a successful sync of the empty log before it removes the index and lets SQLite remove the log
  on close. If this sync fails, both files remain and `open` returns the original refusal. If cleanup succeeds,
  a second `open` finds `store.db` alone and answers the same. A read behind the switch that fails answers at the
  step `switch to the write-ahead log`, ahead of both syncs, and has committed no layout either.
- **The layout's transaction fails before its commit,** by a busy start or an error of a layout step. No layout
  has committed, and a later `open` answers `ApplicationId { found: 0 }`. Both directory syncs have passed.
- **The layout's commit fails behind its frames,** by a failed sync of the log inside `COMMIT`. `create` answers
  `Failed` at `write the first layout`. Both directory syncs have passed, so every name stands behind a passed
  sync. The layout's frames can stand in the log in pages that no completed sync covers, and a later `open` can
  then admit the store through the engine's recovery. This entry leaves that point as it was. The step of
  `277-open-and-from-connection-empty-a-log-that-holds-bytes-before.md`, which `open` runs behind its checks,
  copies such a log's frames into the store file and syncs the emptied log before it returns a handle, within the
  limits of that entry.
- **The call fails behind the layout's commit,** where the scratch schema cannot be built or the close checkpoint
  cannot be restored, the two acts of `make` that follow the transaction. `create` answers `Failed` at the step it
  answered before, which for the scratch schema is the layout's. The store is whole, every checked sync of the call
  has passed, and a later `open` admits it. The reorder adds no third act behind the commit.

The caller's duty of the landed entry stands in a narrower form: after a failed `create` the caller removes what
the call left only where that call made it and the caller has had exclusive access since, and creates again. It
no longer guards against a store that `open` admits behind a failed directory sync, since `create` leaves none.

## The landed sentences

| Landed sentence | How it reads now |
| --- | --- |
| `160-the-record-store-syncs-its-directory-at-open-and-quarantines.md` lines 19 to 21: "Both syncs stand behind the layout commit, the directory's first, and a failed one returns `Failed` with that sync's step." | "Both syncs stand ahead of the layout commit and behind one read that makes the engine create the log and its index, the directory's first, and a failed one returns `Failed` with that sync's step." |
| The same entry, lines 21 to 24: "Since the layout has committed, a `create` that failed at a directory sync leaves a store that a later `open` admits. The caller removes what such a call left only where that call made it and has had exclusive access since, and creates again." | "Since no layout has committed, a `create` that failed at a directory sync leaves a directory that a later `open` refuses with `ApplicationId { found: 0 }`. Successful cleanup removes the empty log and the index. A failed cleanup sync leaves both in place. The caller removes what such a call left only where that call made it and has had exclusive access since, and creates again." |

These sentences of that entry stand as they are: lines 17 to 19, that each handle opens before the entry it
covers; lines 32 to 33, that `open`'s sync "says nothing of the directory's own name, which rests on `create`'s
passed parent sync", which now holds for every layout that `create` committed; and its last paragraph, that the
unit cases check the order of the calls and the answers and are no evidence of a power loss, which holds for the
cases of this entry too.

The rustdoc of `create` (`crates/tod-store-sqlite/src/lib.rs`) has a sentence at two places that this entry
changes. Its sentence on the order ends with the layout's transaction and names no directory sync. Its paragraph on
errors keeps the words "If either directory sync fails, the layout has committed and `open` can open the store,
but power loss may still erase its directory entries" and "the layout can already stand", since the builders'
comment check refused each wording that replaced them; this entry replaces them: where either directory sync
fails, no layout has committed and `open` refuses the directory with `ApplicationId { found: 0 }`, and where the
call fails at `write the first layout`, both directory syncs have passed and the layout can already stand. The
rustdoc sentences "A failed call closes its connection without the close checkpoint and leaves what it made in
place, the engine's log and index among it", where the log and the index of a call that failed at a sync now come
from the read, and the paragraph on the handle each sync runs on stand as they are.

## Limits

1. **A layout's commit that fails behind its frames.** A later `open` can admit the store through the engine's
   recovery, and what it then acknowledges rests on the step of ticket 277, as the third point above states.
2. **The evidence.** The cases pass recording or failing functions to `make` and read the directory, the store
   file and the log's length at a sync and behind a failed call. At a sync a connection of the case's own also
   takes the write lock and gives it back. They show the order of the calls, the answers, what the files hold at
   each sync and behind a failed call, and that `create` holds no write lock at a sync. No case
   observes a sync, a name that the kernel wrote or a power loss. The directory that a failed `make` leaves, which
   the edited case opens, models one image that a power loss would leave at a directory sync: the one where every
   entry the call made survived and no frame of the layout's commit was written. A power loss there can also leave
   the rollback journal standing again or an entry absent; `open` refuses each, and `create` answers `PathExists`
   wherever the store directory stands.
3. **The engine's own directory sync,** which it makes behind the first sync of a log it opened with the create
   flag and whose result it ignores, now runs inside the layout's commit, behind `create`'s two syncs. It covers no
   name that they do not cover.
4. **The wiring of the two stores** (`crates/tod/src/stores.rs`) creates the record store first and the blob store
   second. Where the record store's `create` fails at a directory sync, the root holds a record store's directory
   with no layout; the wiring's `create` and `open` read names and answer that the root holds one store of the
   two, as before, and a direct `SqliteStore::open` of that directory refuses it. Where the blob store's `create`
   fails behind a record store's `create` that passed, the root holds a whole record store whose every checked
   sync passed, a direct `SqliteStore::open` admits it, and nothing acknowledged is lost. Where the blob store's
   path stands absent, the wiring's `create` and `open` answer `OneOfTwo`. Where it stands, a second `create` of
   the wiring answers `Records(PathExists)`, and the wiring's `open` refuses the root where the blob store's
   `create` stopped before it linked its marker and can admit both stores where it stopped behind that link; the
   durability of the marker's name then rests on the blob store's own rule, which this entry leaves as it is.
5. **`from_connection` makes no store** and keeps its order. A caller that builds a store file by its own
   statements keeps its own order of syncs.
6. **The entries above the store's parent** are the caller's to make durable, as the landed entry states.
7. **Another connection beside `create`.** Between the read and the commit the directory holds an empty log and an
   index for the length of two syncs. An `open` of another process that reads the store file there answers
   `ApplicationId { found: 0 }`, and where a connection holds the write lock for the whole 5-second busy timeout,
   the layout's transaction answers `Failed` with the class `Busy`. This entry assumes that the caller has
   exclusive access to `dir` for the call, which rules both out; the rustdoc of `create` names that access for the
   removal of what a failed call left.
