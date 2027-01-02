# The spool's first open sets 0600 on an empty index and refuses an irregular one
Area: Intake spool

No call syncs the engine's index of the spool's log, `spool.db-shm`. The engine opens the index with the create flag
and the main file's mode, under the process's umask; where the file is empty and its mode differs, it sets the mode
through its handle; and only behind that does the first connection give the index a length of 3 bytes and map its
first region of 32,768 bytes. The mode and the length are changes of one inode, and the log's syncs force the change
of mode only where the file system writes its log, as `225-the-compiled-in-engine-is-built-to-call-fdatasync.md`
states. On a file system that logs both changes with the inode and replays its log in order, the ground that this
entry takes for XFS from the entry of #225 and assumes for every other file system, a power loss in a process of the
main file's owner leaves one state that the owner's engine cannot use: an empty index at a masked mode, a mode whose
low nine bits are not 0600, beside a log whose commits survive. On XFS, by the entry of #225, the exposure ends no
later than a successful sync of the log that forces a change of the log's length made after the engine's change of
mode, since that sync forces the file system's log through the change of mode; an earlier write of the file system's
log ends it sooner, and of another file system this entry assumes nothing about when it ends. Beside the masked
index can stand commits that reached storage before the engine made the index, as in a log that an earlier
connection left, and commits that overwrite the log inside its length. No committed byte is lost, and on the base
the spool's open failed: at 0400 the engine opened the index read-only and the step of #278 answered `Failed` at
`empty the spool's log` with the engine's code 8, and at 0200 and 0000 the engine could not open the index.

## Two changes of `open`

An index that is no regular file is refused. The entries' read, the private function `sound` that `open` runs first,
ahead of the directory's handle and of every lock, refuses an entry at the index's name that is no regular file with
`Failed` at the landed step `find the spool's log as a regular file` and code 0, as it refuses such a log; no step
text is added. By the ticket's build outside the repository, on the base a named pipe at the index's name that the
owner cannot open for writing blocked `open` without a bound, under the directory's lock, and the other kinds
answered an engine error or gave a handle that could not write. `enter_then` reads the process's user as the owner
UID of a new pipe and, by ticket 311's admission, refuses a main file of another owner before `sound` and before
locking; the repair compares the index's owner with that user. The caller keeps that path stable (item 6 below).

The open of a first handle repairs an empty index. Behind a passed check under the directory's exclusive lock and
ahead of the kept connection, the open reads the index's metadata by name. An empty, singly linked regular file at
a masked mode is a repair candidate. If its UID differs from the user that admission compared with the main file's
owner, `open` returns `Failed` at
`find the spool's log as a regular file` (`LOG`), code 1 (`EPERM`). Otherwise the repair reads the name again. A
missing name passes. A present entry with a different UID returns the same error, before any change of mode or
opening the kept connection. For a matching UID, the repair sets 0600 by path only if the same regular inode
(device and inode number) is still empty and singly linked. The kept connection repeats the entry checks after
the repair passes. A failed change of mode answers `Failed`
at the landed step of the log's entry with the system's error number, and an error of either read other than an absent name
answers `Failed` at the landed step `read the spool's metadata` with the system's error number, with the mode
unchanged. The repair works on the index's path alone, since a close of any descriptor of the index would drop the
locks that this process's connections hold on it; it changes no length and removes no name. An index that holds
bytes keeps its file and its mode, whatever the mode, so the changed mode never meets a file that the engine wrote.
An open under the shared lock runs no repair, and `create` runs none.

The repair needs no lock. A file of no bytes is one that the engine has not written, as
`38-the-engine-files-stand-at-0600-whatever-the-umask.md` gives the ground for the blob store, and a connection that
has read through an index it could write has given it bytes. A change of mode by path changes nothing for a
descriptor or a mapping that is open, and beside a main file at 0600, the mode that `create` sets, 0600 is the mode
that the engine itself sets on an empty index at its next open, since the engine sets the main file's mode; so the
repair is safe beside the two states in which an empty index has a live connection, items 4 and 5 of "What stays".

## What changes for a caller

Each row is an index beside a log that holds committed deliveries; the base holds #278, whose step empties a log
that holds bytes inside an open that answers `Ok`.

- An empty index of the main file's owner at 0400, 0200 or 0000: on the base `Failed` at `empty the spool's log` with the engine's code 8 at
  0400, and an engine error at 0200 and 0000; now the first handle opens, every delivery reads, an append passes,
  and the index stands at 0600 beside a main file at 0600, the mode that `create` sets. Beside a main file at
  another mode that `open` admits, such as 0700, the engine's attach sets the empty index to the main file's mode.
- An index with bytes at a masked mode: as on the base; the index keeps its file and its mode.
- An empty index at a masked mode with a second link: as on the base, refused as a linked index.
- A repair candidate with a UID mismatch at either index read: `Failed` at `LOG`, code 1, even for a root opener.
  The repair leaves the mode unchanged and the first handle does not open.
- A sound index stays at its mode.
- An entry at the index's name that is no regular file: `Failed` at `find the spool's log as a regular file` with
  code 0, where the base passed the entry to the engine.

An open under the shared lock runs no repair and answers each row of an index's mode as on the base. The refusal of
an entry that is no regular file answers it as well, since the entries' read runs ahead of every lock.

## The landed sentences this entry narrows

The landed entries keep their bytes; each sentence below reads as stated.

- `183-the-spool-s-open-refuses-a-log-or-an-index-with-a-second-har.md` (line 11): "and an index of another kind
  stays the engine's to judge". An index of another kind is refused with the same answer as a linked index, ahead of
  the directory's handle and of every lock. Its sentence that no step text is added (lines 21 to 22) stands, for the
  refusal and for a failed change of mode.
- `67-what-the-spool-defends.md` (lines 4 to 6), the admission list, "a log that is no regular file". The list gains
  an index that is no regular file, and the open of a first handle sets the mode of an empty index.
- The crate's documentation states the refusal in the rustdoc of `open` and of `sound`, and names the repair's call
  in the rustdoc of `open`. The crate text keeps its landed sentence, since the builders' comment check refused each
  wording of the added sentence; this entry is how it reads.

## The cases

The cases stand on the fixture `two_commits` of #278, a spool closed with its close checkpoint held whose log holds
the delivery `a` and the acknowledgement of the delivery before it, and add the plant of the index: the index that
the writer kept, emptied and set to a mode. Each case whose open reaches the directory's lock first waits, through
the landed helper `settled`, until no lock of the fixture's handle stands on the directory, since a child that
another case forks can hold that lock for a moment after the handle's close. The case beside no log or an empty log
stands on a spool that `create` made and closed, with a new empty index; the case of a refused check stands on
`hot_foreign`, a log whose frame holds another application id; and the second read's cases call the repair's
function directly on an empty file, through the unit tests' metadata seam. Two of the probe cases stand
on a spool that `create` made and closed: one beside a new empty log at 0400 and a new empty index at 0200, which
the kept connection's open reads as the same two files, each empty at 0600, the log by ticket 311's `repair` and
the index by this entry's,
and one beside a new empty index and a stored base below the first, whose check fails under a shared lock. The third
stands on `two_commits` beside a connection that holds the file's lock in the engine's exclusive locking mode, so the
check answers busy under a shared lock. A fourth case calls the repair directly on a named pipe at 0400 and checks
that the same pipe keeps its mode. The public `open` refuses such a pipe in `sound`, before the repair runs. The
ownership case supplies a different main-file UID to the repair and checks both `Failed` at `LOG`, code 1, and the
unchanged mode.

One landed case is edited, since it pinned the clause that this entry replaces.
`sound_passes_an_index_of_another_kind_with_two_names` in `src/tests.rs` asserted that the entries' read passes a
named pipe with two names, and a link to a regular file with two names, at the index's name. It is now
`sound_refuses_an_index_of_another_kind_with_two_names`, and the same two plants answer the refusal. The comment
check refused each wording of its doc comment, and the case stands without one.

## What stays

1. An index under another owner, and the deployment's condition. The engine hands a new index, and a new log, to the
   main file's owner only in a process whose effective user is root. While every process that opens a store runs as
   the owner of its main file, no engine leaves a file under another owner. Where a root process opened a store
   against that condition and power was lost between the engine's create and its change of owner, the store is shut
   to its owner if the repair refuses the index or the engine cannot open the file. Neither case repairs ownership, so a
   deployment keeps the condition, and the service's set-up keeps it by a program: a ticket under the service's
   specification, ahead of #223, refuses, ahead of the first open of the data directory, a store whose main file
   another user owns and a store directory on a file system other than XFS. A later ticket repairs an index under
   another owner in the three stores together with the log's mode and owner.

   When this entry was written, that ticket had not landed: the service's set-up refused a part of the data
   directory, among them the record store's and the spool's directories and main files, that another user owns or
   that has a group or other bit, and it checked no file system's type; a deployment keeps XFS as its condition
   until that ticket lands.
2. The log. An empty log at a masked mode gets ticket 311's answer: the open of a first handle sets it to 0600
   ahead of the kept connection. Where that open then fails, it puts the log's mode back only where the repair
   changed it, the open still holds the directory's descriptor with its lock, and the same regular, single-link,
   empty log of this user still stands at 0600. A failed read of the log or a failed change of mode on that road
   gives its own error, and a failure at or behind the hand-over of the lock puts nothing back. The adapter does
   not put the index's old mode back.
3. An open of the spool under the shared lock runs no repair: beside an empty index at a masked mode it answers as
   on the base, the engine's error at 0200, until an open of a first handle sets the mode.
4. A connection inside its attach holds an index of 0 bytes between its create of the index and the truncation to 3
   bytes; a repair that runs there beside a main file at 0600 sets the mode that the engine's own handle sets, and
   harms nothing.
5. A connection that opened an empty index read-only is live beside an index of 0 bytes and reads the log through a
   copy of its own; a repair that runs there changes nothing for it. The engine shares one handle of the index among
   the connections of a process, so a connection of another process can write the index behind the repair, and a
   connection of the same process can once every connection of that process on the file has closed. The rustdoc of
   `create` asks the caller to close other SQLite clients before opening the first handle.
6. Caller admission. Both metadata reads inspect the named entry without following its final link. The change of
   mode resolves the path again and follows a link: a link that replaced the entry between a read and the change
   would have its target's mode set. Before allowing repair, the caller must establish that the spool directory has
   the intended owner and that the path to it is trusted. The adapter repairs by name inside a directory that its
   caller keeps closed to other writers, which the service's set-up holds for `var` and `var/tod` since ticket 304
   (mode 0700 and the service's user), and a check of the chain above the root is a ticket of the service. Setup
   also checks that the existing spool directory belongs to the run user and has all three owner permissions and
   no group or other permissions. The caller must keep that path stable and allow only the spool's handles to make
   or replace entries in its directory. The exclusive spool lock coordinates those handles. The adapter holds no
   descriptor of the index during repair.
7. The change of mode reaches storage with a later write of the file system's log. Where power is lost first, the
   index can stand at its masked mode again, and the next open of a first handle repairs it again: the engine's
   truncation of the index to 3 bytes is a later change of the same inode, which the order of item 8 keeps behind
   the change of mode.
8. The file system. The one state that the repair covers rests on a file system that logs a change of mode and of
   length with the inode and replays its log in order, as the entry of #225 derives for XFS. The ticket that limit 1
   names makes the service's set-up refuse a store directory on another file system; the note under item 1 gives its
   state when this entry was written.
