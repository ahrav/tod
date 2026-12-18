# The record store's open sets 0600 on an empty index at a masked mode
Area: SQLite record store

No call syncs the engine's index of the write-ahead log, `store.db-shm`. The engine opens the index with the create
flag and the main file's mode, under the process's umask; where the file is empty and its mode differs, it sets the
mode through its handle; and only behind that does the first connection give the index a length of 3 bytes and map
its first region of 32,768 bytes. The mode and the length are changes of one inode. An `fdatasync` of the log whose
pending changes are time stamps alone forces no log of the file system, so where the file system wrote its log
between the index's create and its change of mode, that change waits for a later write of the log while the commits
stand, as `225-the-compiled-in-engine-is-built-to-call-fdatasync.md` states. On a file system that logs the change
of mode and the change of length with the inode and replays its log in order, the ground that this entry takes for
XFS from the entry of #225 and assumes for every other file system, a power loss in a process of the main file's
owner then leaves one state that the owner's engine cannot use: an empty index at a masked mode, a mode whose low
nine bits are not 0600, beside a log whose commits survive. On XFS, by the entry of #225, the exposure ends no later
than a successful sync of the log that forces a change of the log's length made after the engine's change of mode,
since that sync forces the file system's log through the change of mode; an earlier write of the file system's log
ends it sooner, and of another file system this entry assumes nothing about when it ends. Beside the masked index
can stand commits that reached storage before the engine made the index, as in a log that an earlier connection
left, and commits that overwrite the log inside its length. No committed byte is lost, and on the base `open`
refused the store at the owner's write bit at 0400 and 0000, and at 0200 the engine could not open the index at the
first statement, `Failed` at `set synchronous to FULL` with the engine's code 14.

## The rule

In `open`'s checks by name, an empty regular index at a masked mode skips the owner's write-bit check and becomes
a repair candidate. An irregular entry or a second link answers `NotRegularFile`. A group or other permission bit
answers `ModeBits`. An index that already holds bytes goes through ordinary admission: 0700 passes the mode checks.

After the checks by name and before opening the store directory's handle or the database, `open` reads the
candidate's metadata again. A missing name passes because SQLite can create the index. A present entry must be
the same regular inode (device and inode number), have one link, and have the main file's UID at both reads.
If it is still empty, `open` sets 0600 by path. If it has gained bytes, it passes only at 0600. Any mismatch,
including a directory in place of the candidate or a newly populated index at 0700, answers `Failed` at
`open the store file`, class `Other`, code 0.

A failed change of mode answers `Failed` at `set the index's mode` with the system error's class and number. A
metadata read error other than an absent name answers `Failed` at `read a store file's metadata`. The repair works
by path: closing a descriptor of the index would drop locks held by other connections in this process. The repair
changes no contents or names. An empty log at 0400 is refused as before. `from_connection` runs no repair, since
its caller opened the connection.

The repair needs no lock. A file of no bytes is one that the engine has not written, as
`38-the-engine-files-stand-at-0600-whatever-the-umask.md` gives the ground for the blob store, and a connection that
has read through an index it could write has given it bytes. A change of mode by path changes nothing for a
descriptor or a mapping that is open. The engine sets an empty index to the main file's mode, so beside a main file
at 0600, the mode that `create` sets, 0600 is the mode that the engine itself sets on an empty index at its next
open. So the repair is safe beside the two states in which an empty index has a live connection, items 4 and 5 of
"What stays". The second read sees the index empty at that moment alone: a peer's attach can give the index its
length between that read and the change of mode. Beside a main file at 0600 the change then sets the mode that the
peer's engine set; beside a main file at another mode that `open` admits, such as 0700, the populated index ends at
0600, owner-only as well.

## What changes for a caller

Each row is an index beside a log that holds committed rows; the base holds #277, whose step empties a log that
holds bytes inside an `open` that answers `Ok`. Beside no log or an empty log, an empty index at a masked mode
answers as in the first row.

- An empty index of the main file's owner at 0400, 0200 or 0000: on the base refused at the write bit, and at 0200 the engine's open of the
  index fails; now `open` answers `Ok`, every record reads, and the index stands at 0600 beside a main file at 0600,
  the mode that `create` sets. Beside a main file at another mode that `open` admits, such as 0700, the engine's
  attach sets the empty index to the main file's mode. Item 5 of "What stays" gives the answer beside a connection
  of the same process that holds the index read-only.
- An index with bytes at a masked mode: as on the base: at 0400 and 0000 refused at `open the store file`, at 0200
  the engine's error, with a group or other bit `ModeBits`, and at an owner-only mode that reads and writes, such as
  0700, the open passes and the index keeps its file and its mode.
- An empty index at a masked mode with a second link, or with a group bit: as on the base, `NotRegularFile` or
  `ModeBits`.
- An empty repair candidate whose UID differs from the main file's UID at either read: if the name still exists at
  the recheck, `Failed` at `open the store file`, class `Other`, code 0. The repair leaves its mode alone even for
  a root opener. An index outside the repair goes through ordinary admission.
- A sound index: as on the base, with no system call more, since the mode comes from the metadata that the checks by
  name already read.

`from_connection` answers every row as on the base. The repair itself changes the index's mode and no name, length
or byte. An `open` that the repair passed and a later step refused keeps what those steps changed as on the base:
where the engine attached, the index has its length, and where the checkpoint of #277 passed, the log is empty ahead
of its sync.

## The landed sentences this entry narrows

The landed entries keep their bytes; each sentence below reads as stated.

- `40-the-package-tod-wires-the-two-stores-behind-two-features.md` assigns trust above the root to the caller.
  The host now checks that chain and the two store directories when opening an existing pair. The caller still
  keeps the chain stable while the handles are live.
- `216-the-layout-under-var-tod-and-a-set-up-that-one-rename-comple.md` assigns the service root and its ancestors
  to the caller. `Layout::make` checks the chain above `var` before creating the layout, including on health writes.
- `60-recovery-throughput-is-measured-over-the-sqlite-store-the-bu.md` and
  `220-a-load-s-directory-under-tmpdir-or-var-tmp.md` describe the recovery driver checking the scratch root's
  mode. The driver also checks directory ownership and the chain above that root before creating its private run.
- `38-two-named-limits-of-the-owner-only-modes.md` (lines 9 to 12 and 16 to 17): "a log or index that a process
  killed in the masked moment left without its owner's write bit is `Unsupported` until its mode is repaired", and,
  of both limits, "they stand for the record store". The first limit ends for the record store's index where it
  holds no bytes and has the main file's owner: `open` sets its mode by path, as
  `38-the-engine-files-stand-at-0600-whatever-the-umask.md` has it for the blob store. It stands for the record
  store's log and for an index that holds bytes.
- The rustdoc of `SqliteStore::open` describes the owner's write-bit check for each engine file. The exception is
  an empty repair candidate: `open` skips that check and rechecks the candidate before setting its mode. The entries
  `36-four-rules-from-the-second-delta-round-on-the-store-file.md` (lines 41 to 45, "`open` reads the owner's write
  bit of each engine file and the main file's access") and
  `36-create-apart-from-open-the-check-order-one-reason-for-a-dama.md` (lines 15 to 17, "an engine file without the
  owner's write bit") state the same refusal and are read the same way.
- Of the specification, C7 ("A store directory has mode 0700 and each file in it 0600, whatever the process's
  umask"), which the repair serves behind a power loss as well as a kill, and B3.1 ("runs no statement that writes
  on what it refuses"): the repair runs no statement and changes one mode, on a store that the checks by name have
  passed.

## The cases

The cases stand on the fixture `logged_store` of #277, a closed store whose record 1 stands in the store file and
whose record 2 stands in a log that its writer left by closing with the close checkpoint held, and add the plant of
the index: the index that the writer left, emptied and set to a mode. Their module is
`src/tests/directory_sync/open_empties_the_log/repair.rs`, a child of the fixture's module. The cases beside no log
or an empty log, and the case beside a reader of the same process and an empty log, stand on `closed_store`, a store
closed cleanly with no log, with a new empty index; the second read's case calls the repair's function directly with
a first read of its own. The probe step's rows and its one case stand on the same fixtures: an empty index at 0700,
an index of one byte at 0700, a directory at the index's name at the second read, and `from_connection` beside an
empty index at 0400, read when the directory's handle opens. A separate test gives the repair decision a main-file
UID different from the index's UID and checks for `Failed` at `open the store file`, class `Other`, code 0.

One landed case is edited, since it asserts the answer that this entry changes.
`open_refuses_an_engine_file_without_the_owners_write_bit` in `tests/store_file.rs` planted an empty log at 0400, an
empty index at 0400 and an empty log at 0600 beside a closed store, and asserted that `open` refuses the two at 0400
with the directory's listing unchanged and passes the third. The index's arm now joins the passing arm, and that arm
asserts that the engine file stands at 0600 while the handle is open; the log's arm at 0400 stands as it was.

## What stays

1. An index under another owner, and the deployment's condition. The engine hands a new index, and a new log, to the
   main file's owner only in a process whose effective user is root. While every process that opens a store runs as
   the owner of its main file, no engine leaves a file under another owner. Where a root process opened a store
   against that condition and power was lost between the engine's create and its change of owner, the store is shut
   to its owner if admission or the engine's own open fails. The repair leaves the foreign-owned file alone, so a
   deployment keeps the condition, and the service's set-up keeps it by a program: a ticket under the service's
   specification, ahead of #223, refuses, ahead of the first open of the data directory, a store whose main file
   another user owns and a store directory on a file system other than XFS. A later ticket repairs an index under
   another owner in the three stores together with the log's mode and owner.

   When this entry was written, that ticket had not landed: the service's set-up refused a part of the data
   directory, among them the record store's and the spool's directories and main files, that another user owns or
   that has a group or other bit, and it checked no file system's type; a deployment keeps XFS as its condition
   until that ticket lands.
2. The log. An empty log at a masked mode keeps every landed answer; `open` refuses one without the owner's write
   bit.
3. Adopted connections. `from_connection` runs no repair. Beside an empty index at 0400 it answers as on the base: a
   handle that reads and whose first write fails, or, beside a log that holds bytes, `Failed` at the step of #277;
   at 0200 and 0000 the engine's first read fails. The caller's duty for writable engine files stands.
4. A connection inside its attach holds an index of 0 bytes between its create of the index and the truncation to 3
   bytes; a repair that runs there beside a main file at 0600 sets the mode that the engine's own handle sets, and
   harms nothing.
5. A connection that opened an empty index read-only is live beside an index of 0 bytes and reads the log through a
   copy of its own; a repair that runs there changes nothing for it. The engine shares one handle of the index among
   the connections of a process, so a connection of another process can write the index behind the repair, and a
   connection of the same process can once every connection of that process on the file has closed. While such a
   connection of the same process stays attached, a store at the current layout and form level that the process
   opens shares its read-only handle: beside a log that holds bytes `open` answers `Failed` at the step of #277 with
   the engine's code 8, and beside an empty log the handle's first commit fails. A store with a pending layout step
   or form-level raise fails earlier, where the engine refuses that write.
6. Caller admission. Both metadata reads inspect the named entry without following its final link. The change of
   mode resolves the path again. Before allowing repair, the caller must establish that the store directory has
   the intended owner and that the path to it is trusted. Tod's `stores::open_on` checks the root and its ancestors
   before opening either store. The root and both existing store directories must belong to the run user and have
   no group or other write bit. Higher directories may also belong to root; a group- or other-writable higher directory must have
   its sticky bit set. Each component must be a directory when inspected without following its final link.
   These checks apply at admission; the caller must keep
   the directory and its ancestors stable and allow only processes of this binary to create or replace entries
   while the store is in use. Direct users of `SqliteStore::open` have the same obligation. The repair holds no
   descriptor of the index.
7. The change of mode reaches storage with a later write of the file system's log. Where power is lost first, the
   index can stand at its masked mode again, and the next `open` repairs it again: the engine's truncation of the
   index to 3 bytes is a later change of the same inode, which the order of item 8 keeps behind the change of mode.
8. The file system. The one state that the repair covers rests on a file system that logs a change of mode and of
   length with the inode and replays its log in order, as the entry of #225 derives for XFS. The ticket that limit 1
   names makes the service's set-up refuse a store directory on another file system; the note under item 1 gives its
   state when this entry was written.
