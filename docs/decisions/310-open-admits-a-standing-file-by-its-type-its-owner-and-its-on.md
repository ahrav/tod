# `open` admits a standing file by its type, its owner and its one name, and sets an empty log at a masked mode to 0600
Area: SQLite record store

This adds checks to the checks by name of `183-open-refuses-a-log-an-index-or-a-journal-with-a-second-hard.md`, the
checks that `open` runs on the metadata of the store directory, of `store.db` and of each engine file, with no link
followed, ahead of its first engine call, and one repair behind them. The metadata of each file is read once for all
of its checks. For the main file and then for the log, `open` judges the type first, then the count of names, then
the owner, and for the log then its length; only then come the mode bits of the directory, the main file and the
engine files together, and behind them the landed order stands: a group or other bit (`ModeBits`), a main file of 0 or
1 bytes, a journal, a missing owner's bit, the comparison of the directory. The index and the journal keep their
landed type and count. `from_connection` judges, in `preflight` and ahead of the connection's first read, the main
file's count of names and owner and the log's length. Each refusal leaves every name and every byte as found: the
store unlinks nothing, repairs nothing and writes nothing for it.

**A main file with a second name.** A copy of the store's directory by hard links shares `store.db` with the store.
The engine ties a log to its main file by name alone, so an `open` of the copy can pair the copy's older log with the
store's newer main file and checkpoint older pages into it. `open` and `from_connection` answer `NotRegularFile` for a
`store.db` whose metadata counts more than one hard link; a count of 0, which a read can report beside an unlink, is
admitted, as for an engine file. The refusal ends once `store.db` has one name, which the next call reads.
`NotRegularFile` is the tag that #183 gives an engine file with a second hard link, and a caller acts on both states
in one way: the store stays unopened and the directory is put right by hand. A variant of its own was weighed: it adds
an answer for a difference that no caller acts on. The variant's text now names a store file with a second hard link
beside the engine files.

**A file of another owner.** The first deployment rests on the condition that every process that opens a store runs
as the owner of its main file. The service's start refuses a `records/store.db` of another owner or with a second name
ahead of any adapter's open (`216-the-layout-under-var-tod-and-a-set-up-that-one-rename-comple.md`); the adapter's own
`open` and `from_connection` judged no owner for any caller, and no program judged the log's owner, so a `store.db` of
another user outside the service's start, and such a log on every route, reached the engine where the modes let it
through. `open` refuses a `store.db` or a log, and `from_connection` a `store.db`, whose owner,
by its metadata with no link followed, is another user than this process's, with `Failed` at "check a store file's
owner", class `Other` and code 0. The file is refused and not handed over: a rule that lets a process change a file's
owner needs a proof that no live connection uses the file, which no ticket supplies. The owner is judged ahead of the
mode bits, so a file of another owner is refused by its owner whatever its mode. `ModeBits` was weighed, and its
sentence names a group or other bit; `NotRegularFile` was weighed, and the file is a regular file of one name.

**This process's user.** The call reads it once, as the owner of the read end of a pipe that it makes and closes,
which is how the binary's own set-up reads it (`run_user` of `crates/tod/src/stores.rs`). The layers keep an adapter
from calling into the binary's crate, so the adapter holds those few lines of its own. On the direct route the pipe is
made ahead of the first read of the store's metadata, and on the adopted route ahead of `preflight`'s read of the main
file's metadata. A pipe that cannot be made answers `Failed` at the owner's step with the system's class and code. The
owner of `/proc/self` was weighed: it reads another user for a process that the kernel marks as not dumpable. A binding
of the system call that reads the user was weighed: it needs `unsafe` code, which the crate forbids, or a dependency.

**The log's owner bits.** A log that holds bytes and lacks its owner's read bit or its owner's write bit answers the
landed refusal of an engine file without its owner's write bit: `Failed` at "open the store file" with class `Other`
and code 0. The read bit joins the write bit since a log without it passed the checks by name and failed inside the
engine, behind the store's first engine call, at "set synchronous to FULL" with the engine's code 14.

**The repair of an empty masked log.** The engine creates a log under the process's mask and sets its mode in a second
change. A process that dies between the two leaves an empty log at a masked mode, and every later `open` of the store
was refused until a person changed that mode, although the main file holds every commit. An empty masked log, a
regular file of one name that holds 0 bytes at a mode whose low nine bits are not 0600 and that has no group or other
bit, no longer counts for the refusal of a missing owner's bit. Behind the last check by name and mode, and ahead of
the open of the directory's handle and of the engine's open of the store file, `open` sets that log's mode to 0600 by
its path, in the form of the blob store's landed repair (`owner_only` of `crates/tod-blob-fs/src/file.rs`). A second
read of the log's metadata by name must find a regular file of the same device and inode, with one name and 0 bytes,
and then the mode is set by path. The repair opens no descriptor on the log, changes no length and removes no name. A
name that vanished between the two reads passes, since the engine creates the log again. Another file at the name, the
same file with a second name, or the same file with bytes at a mode other than 0600 answers `Failed` at "open the store
file" with class `Other` and code 0; an entry that is no regular file answers `NotRegularFile`; a second read that
fails answers at the landed step of a metadata read; a failed change of mode answers `Failed` at "set the log's mode"
with the system's class and code. The landed refusals answer first: a log with a second hard link (`NotRegularFile`)
and one with a group or other bit (`ModeBits`), each with the log's mode as found. `from_connection` runs no repair and
no check of the log's owner or mode: its caller opened the connection, and the engine may hold the log by then. Of the
log it judges the length alone ahead of the connection's first read; the landed checks of the log's type, count of
names and device and inode in `gate` and `empty_log` stand behind that read.

The repair is the one change that `open` makes ahead of the engine. The engine's open then gives an empty log the low
nine mode bits of the main file, so behind the open the log stands at 0600 beside a main file at 0600, the mode that
`create` gives it, and at the main file's mode beside any other. Behind the repair the store stands as one beside an
empty log at 0600, so where the engine then refuses the store, by a damaged file or another application's id, the
landed cleanup behind a refused handle treats the log as it treats an empty log at 0600: it removes the log where its
connection holds the main file's lock in the engine's exclusive mode, finds the log empty and syncs it, and otherwise
the log stays: at the main file's mode where the engine's open of the log ran, and at 0600 where the engine refused
the store ahead of that open, as for a main file in the rollback journal's mode or with a damaged header. The change
of mode stands either way, and the main file keeps its bytes.

The repair needs no lock. The record store holds nothing ahead of its engine open that a peer honors: `open` takes no
lock file, its first lock is the engine's, the engine's locks need a connection, and a descriptor opened on the main
file would drop this process's own locks at its close, as the comment of `preflight` says. So the repair runs under no
exclusion of the store, and a lock taken for the repair alone would be a second admission step that no standing handle
honors. The repair is safe by what it does. A change of mode by path changes nothing for a descriptor that is open, so
a live connection of another process goes on, and it opens and closes no descriptor, so no lock of this process falls.
0600 is the mode that `create` gives every store file, a mode that every check admits, and the mode that the engine
gives an empty log it has opened beside a main file at 0600. Both reads find one name and 0 bytes on one device and
inode, so the file holds no frame at either read; a frame written between the second read and the change of mode
leaves a log with frames at 0600, which is the sound state. A log that the second read finds with bytes is never
changed, whatever its mode. The blob store's
`38-the-engine-files-stand-at-0600-whatever-the-umask.md` gives the same ground for its repair. A second connection
under the engine's exclusive lock, which the record store uses to remove an empty log behind a refused handle, was
weighed for the repair: it adds a busy answer and opens the engine on a store that the checks have not yet admitted.
The step "set the log's mode" was weighed against the landed step "open the store file", which answers a state of a
file with code 0, and against the blob store's string "set an engine file's mode", which names no file.

**A log past the frame bound.** The engine counts a log's frames in 32 bits and the regions of its index in 16 bits,
and `67-the-frame-bound-stands-at-the-engine-s-unix-index-limit.md` sets the frame bound where those limits stand:
268,402,654 frames, the last frame of region 65,527 that the engine's Unix index maps where a system page holds eight
regions. A review finding on the pull request of #277 states
that a sparse log past those counts wraps the engine's frame count at recovery, and that the step which empties a
found log then discards a committed prefix. No writer of this store makes such a log. `open` and `from_connection`
refuse a log that is a regular file and whose length holds more whole frames than the bound behind its header of 32
bytes, with `Failed` at "check the log's length", class `Other` and code 0. The count is taken at the engine's smallest
frame, a page of 512 bytes and its header of 24 bytes, and needs no page size: it is never below the engine's own
count for the store's page size, so a log of at most 143,863,822,576 bytes passes and a longer one is refused from its
next whole frame. No descriptor is opened on the log or on the main file for it: `open` reads the length from the
metadata that its loop already reads, and `preflight` reads the log's metadata by name once and judges a regular file
alone, so every other entry at the log's name keeps the answer it has. Where that read in `preflight` fails for a cause
other than an absent entry, the length is unknown: `preflight` answers `Failed` at "check the log's length" with the
system's class and code, behind the answers of a main file of 0 or 1 bytes and of the journal and ahead of the
connection's first read, so no log of unknown length reaches the engine's recovery on the adopted route; its class
and code tell it from a log past the bound. On the direct route the same failed read answers at the landed step "read
a store file's metadata", which the loop gives every engine file. The record store held no frame bound, so it
gains one constant, `MAX_FRAMES`, with the spool's expression. A dependency of the record store on the spool's
constant was weighed, and the layers refuse one adapter that reads another's; a constant of the engine's in the core
was weighed, and the core names no engine. The spool's finer form, which reads the log header's page size for a log
past the first count, was weighed: it opens a descriptor and parses a header for a log that no writer of this store
makes. The step "check the log's length" stands beside the landed step "check the store file's length"; `Damaged` was
weighed, and it says that the engine judged the file, and so was "open the store file".

**What this entry narrows.** Each landed entry keeps its bytes, and this entry reads its sentences as follows.

| Sentence | How this entry reads it |
|---|---|
| `183-open-refuses-a-log-an-index-or-a-journal-with-a-second-hard.md`: "A copy of the directory by hard links also shares the main file with the store, and no way out above makes it a second store" and "The copy is not opened, and every name of it is removed, the main file's included." | `open` and `from_connection` now refuse a store whose main file has a second name, so an open of such a copy, and of the store beside it, answers `NotRegularFile` until every name of the copy is removed. The way out stands as that entry gives it. |
| `38-two-named-limits-of-the-owner-only-modes.md`: "a log or index that a process killed in the masked moment left without its owner's write bit is `Unsupported` until its mode is repaired, and the engine never opens it; one that kept the write bit and lost the read bit passes those checks, and the engine's open of it fails" and, of both limits, "they stand for the record store." | For the record store's log the first limit ends: an empty log that the masked moment left is set to 0600 where every check by name and mode passes, and the store opens, and a log that holds bytes without its owner's read bit is refused ahead of the engine. The first limit stands for the record store's index, and the second limit, a default access list, stands as written. |
| `36-create-apart-from-open-the-check-order-one-reason-for-a-dama.md`: "and an engine file without the owner's write bit" | For the log the refusal covers a log that holds bytes without its owner's read bit or write bit; an empty log at a masked mode with no group or other bit is not refused for its owner's bits, and is set to 0600 where every other check by name and mode passes. The index and the journal keep that sentence. |
| `36-four-rules-from-the-second-delta-round-on-the-store-file.md`: "`open` reads the owner's write bit of each engine file and the main file's access" | Of the log `open` also reads the owner's read bit, the owner and the length. |
| `36-the-store-files-modes-stay-the-caller-s-for-the-span-of-open.md`: "`open` reads each mode once, by name, before the engine's open" | That stands, but for an empty masked log, whose metadata the repair reads a second time and whose mode it sets. |
| `244-an-arm-the-host-cannot-run-fails-its-case-unless-tod-p1-waiv.md`: "Six keys name arms:" | A further key, `other-owner`, names the arm of a case that plants a file of another owner: the host gives the process no user namespace with a mount, or no file of another owner to bind. The six keys, the variable's form, the failure's message and the one line of a waived arm stand as written. |

The key `other-owner` belongs to the case `refuses_another_owner` of the record store's acceptance target. The case
runs its own test binary again through `unshare --user --map-root-user --mount`, and the child binds `/etc/passwd`, a
regular file of the host's root with group and other read bits, over the name of `store.db`, of an adopted
connection's file and of the log, where the case's own files read as owner 0 and the bound file as the kernel's
overflow user. Where a probe run of `unshare` with those flags cannot bind `/etc/passwd` over the sound store's file in
a namespace of its own, `/etc/passwd` is no regular file of one name, another owner than the case's directory and a
group or other bit, or the parent cannot read its own mount namespace's link, the case fails with
`TOD_P1_WAIVED_ARMS does not list the key other-owner: <arm>`
unless the variable lists the key; with the key it writes `passed over: <arm>` to standard error, runs its controls and
passes. A run as the host's root takes that path. On every host the case first launches its child outside a namespace
with handoffs that the child refuses ahead of its first open and its first mount, and the stores stand as found behind
them: the parent's own mount namespace, the scratch root as the case directory, and, where the parent stands in the
initial user namespace, a parent's namespace that differs from the child's own. On a host that runs the arm it then
launches the child in a namespace of its own with another launcher's process id, which the child refuses too. The
child admits a handoff only in a user namespace whose map of users differs from the initial namespace's identity map,
in a mount namespace other than the one the parent names, and from the process whose id the parent names, which is
the child's own parent; inside the namespace it compares each refused store's listing around the three refusals.
The key also covers the case's two sub-arms, each of which the host may not give: the handoff that names another
mount namespace, which runs where the parent stands in the initial user namespace, and the log of another owner past
the frame bound, which runs where the host gives such a file to bind; where either cannot run, the case fails with
the same message unless the variable lists the key, and with the key it writes that sub-arm's line and goes on.

**The way out of each refusal.** Each runs while no handle is open. For a second name of the main file, the last
paragraph of the entry of #183 holds: every name of a copy by hard links is removed, the main file's included, and an
independent copy is made from the original store alone. For a file of another owner, the store stays unopened until a
person who may change a file's owner has put the files under the user that the store's processes run as. For a log
that holds bytes without an owner's bit, its owner sets the bit. For a log past the frame bound, the store stays
unopened and its files are kept as found for a person to read with the engine's own tools, since no writer of this
store made that log.

**What stays.**

1. An index (`-shm`) that another user owns keeps the answer it has, and the adapter makes no change of a file's
   owner. The engine, run with an effective user id of 0, can set the owner and group of a log, a journal or an index
   that it opens, on either route, to the main file's; this entry neither adds that act nor rests on it. Both limits
   come back when a deployment names a process that opens a store as another user than the main file's owner.
2. The checks read names. A name that changes between a check and the engine's open reaches the engine unchecked, as
   `open`'s doc states for every check by name; the caller keeps the directory and its entries as they are for the span
   of the call.
3. Of the log, `from_connection` judges the length alone ahead of the connection's first read, beside the landed
   checks of the main file, the journal and the connection. It judges no log's owner or mode and repairs
   nothing, since its caller's connection may hold the log; a connection that read the file ahead of the call has run
   the engine's recovery already.
4. A second name is counted, not found. The refusal names no path of the other name; the operator finds it by the
   inode number, as the entry of #183 says.
5. An empty masked log with a group or other bit is refused as `ModeBits`, as before: the repair covers the state that
   a mask leaves on the owner's bits and no wider one.
6. The user is the process's, read once a call. A process that changes its user between that read and the engine's
   open is outside this entry.
7. A file's owner is read from its metadata by name. Where the store's directory stands on a file system or behind a
   mount that maps owners, the check judges the owner as that view shows it.
8. The change of mode goes by path. The standard library has no change of mode that refuses a link without a
   descriptor, so a symbolic link planted at the log's name between the repair's second read and its change of mode
   moves the change to the link's target, an entry that takes the log's name in that span takes the mode 0600, a file
   with bytes among them, and a name that vanishes in that span answers `Failed` at "set the log's mode" with the
   system's code for a missing entry. The caller's landed duty bounds all three: processes of this binary alone
   create or replace entries in the store's directory, whose mode is 0700. A second call opens.
9. The length is counted at the smallest frame. A log whose page is larger than 512 bytes is refused from the same
   length on, although the engine would count fewer frames in it; the check reads no page size, since that needs a
   descriptor on the log or on the main file. No writer of this store makes a log of that length.

The repair of an empty masked index, the spool's and the blob store's checks of the same states, a check of the store
directory's owner and the engine index's admission stand outside this entry, as does the service's own check at set-up
of its root, of `records/store.db` and of the spool's main file, which stays and on which these checks do not rest.
