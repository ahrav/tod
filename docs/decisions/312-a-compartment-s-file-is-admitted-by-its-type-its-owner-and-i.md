# A compartment's file is admitted by its type, its owner and its one name, a builder's leftover is swept, and the log's entry is judged at a first use
Area: Local blob store

This adds checks to the lazy open of a compartment's file (`opened` in `crates/tod-blob-fs/src/file.rs`), to the
admission of a connection that `adopt` receives, to the builder of a new compartment's file and to a handle's
first use of a compartment. The lazy checks run before SQLite opens the file. On the adopted route, the caller
has already opened it. At first use, the adapter checks the WAL name before opening it and compares identities
after the open attempt.

## The checks of the lazy open, in order

1. The type of the compartment's file and of each engine file beside it (`NotRegularFile`), as before.
2. This process's user, read once a call behind the read of the file's metadata. A pipe that cannot be made
   answers `Failed` at `read this process's user` with the system's class and code.
3. The owner of the compartment's file and of its log. A file or a log whose owner is another user than this
   process's answers `Unsupported` at `refuse a file of another owner`, whatever its mode.
4. The landed refusals in their landed order: a group or other bit (`ModeBits`) and the file's length
   (`ApplicationId { found: 0 }`, `Length`); then a log past the frame bound; then a rollback journal; then a
   file without its owner's write bit (except an empty engine file eligible for mode repair).
   A log that holds bytes without its owner's read bit answers the same `Unsupported` at
   `check that the files write`, beside the missing write bit. The engine would open such a log and fail
   inside its own open (`Unavailable` at `set the synchronous level` with the engine's code 14).
5. An engine file with a second name answers `Unsupported` at `refuse a linked engine file`.
6. The count of names of the compartment's file, last of the refusals, since it is the one step that can
   remove names: every refusal that changes nothing answers first.
7. The landed repair of an empty log or index at a masked mode, and then the engine's open.

On the adopted route the order is the owner, the landed length bound and the count of names, each behind the
landed check that the connection names this root's file and ahead of the admission's first statement on the
caller's connection that configures the engine or loads the schema. For a non-UTF-8 path, the preceding identity
check reads `PRAGMA database_list` to recover the native filename. The caller checks the engine files' owners
and modes before handing over the connection.

Through the landed conversion of an open error into a call's failure, each refusal answers a `put` or a `get`
as `Refused` with the handle usable. A failed read of this process's user, a failed removal of the sweep and a
log past the frame bound answer `Unavailable`, with the handle usable.

## The owner, and how this process's user is read

The first deployment rests on the condition that every process that opens a store runs as the owner of its
main file, and no program kept it for a compartment's file or its log. A file of another owner can hold another
user's data, and a log of another owner can be replaced or truncated by that user while the store holds it.

This process's user is the owner of the read end of a new pipe, which the call makes and closes; that is how
the binary's own set-up reads it (`run_user` of `crates/tod/src/stores.rs`), and the record store and the spool
read it the same way. The layers keep an adapter from calling into the binary's crate or into another adapter,
so the blob store holds those few lines of its own. It was weighed against the owner of `/proc/self`, which
reads another user for a process that the kernel marks as not dumpable, and against a binding of the system
call, which needs `unsafe` code or a dependency; the crate keeps `#![forbid(unsafe_code)]`. A `get` of a
compartment with no file makes no pipe, since the read stands behind the file's metadata.

## The count of names and the sweep

A root copied by hard links shares each compartment's file with the store, and the engine ties a log to its
main file by name alone, so a handle on the copy can pair the copy's older log with the store's newer file. A
compartment's file with a second name is therefore refused, with one exception: the builder publishes a new
file by a hard link from its private name and then removes that name, so a builder killed between the two
leaves the published file with a second name in the root. A refusal of that state would need a person behind a
kill between two system calls, and the specification's SC4 asks that the next open admit what a kill leaves.

Where the file's metadata counts more than one name, the admission lists the root once and counts the entries
of the private form whose metadata, with no link followed, names the file's device and inode. Where that count
is the file's count of names less one, every other name is a leftover of the builder, and the admission removes
those names under the handle's lock before the engine opens the file. A name that is already gone passes:
another handle's sweep took it. Where the count differs, the admission reads the file's metadata by name once
more and compares the count with that read, since the builder's link and its removal are two calls and a
listing can stand behind a removal that the first read stood ahead of; a second mismatch answers `Unsupported`
at `refuse a linked compartment's file`, and nothing is removed, as does a second read that names another
device or inode than the first. A second name outside the root, a second name
in the root of another form, and a leftover beside such a name are all refused this way. A listing that fails
answers `Failed` at `read the root`, a private name whose metadata cannot be read answers `Failed` at
`read a compartment file's metadata`, and a private name that is gone between the listing and its metadata
read is passed over. A failed removal answers `Failed` at `remove a builder's private name` with the system's
class and code, and removes nothing more.

The private name's form is `.new-`, one or more decimal digits, `-`, one or more decimal digits, `.db`. One
private function of the builder's module, `private`, states it, and the builder's own naming uses the same
two constants of that module for the form's ends; nothing of the form is public.

The builder removes its private name through the same function as the sweep. Where that removal finds no such
name, a sweep of another handle took it between the link and the removal, and the building passes; before
this entry that put failed as `Unavailable` at `remove the private name`, although the file stood published.

The sweep runs at the admission of the compartment whose file the leftover names, and at no other time: a
handle's first `put` or `get` in that compartment, or an `adopt` of it. It lists the root only where the file
counts a second name, so an admission of a file with one name gains no directory read.

A leftover that names no published file stays. A builder killed ahead of its link leaves a private file of one
name, with a log, an index or a journal beside it where it died inside the engine. No admission opens such a
name, since a builder never reuses a private name. The adapter cannot tell it from the private file of a
builder at work in another process, and the blob store holds no lock across processes under which it could. A
sweep of those names needs one owning process for a root, which `305-a-root-has-one-owning-process.md` gives
the service, and is later work.

The sweep's one kind of write is the removal of a name, so a kill inside it leaves the file with some of its
leftovers removed and the others in place: a file whose every other name is still a leftover, or a file of
one name. The next admission meets one of the two and admits it. The sweep syncs nothing of its own: the first
use syncs the root before the handle's first put returns, and a removal that a power loss undoes brings the
leftover back for the next admission to remove. Two handles of two processes that sweep one leftover both
pass: the one that removes second finds no such name, and the one that lists behind the other's removal counts
no private name and reads one name at its second read. The sweep runs before the engine opens the file, as the
repair of a masked mode does, so a file that a later check refuses has lost its leftover names; no published
name and no byte changed.

## The log's entry at a first use

A handle's first put in a compartment syncs the root and, under `Durability::Full`, opens the log's entry by
its name to sync it. Between the lazy open and that put, the entry at that name can change. On the default
branch, a directory there quarantined the handle, since a read-write open of a directory fails, as did a named
pipe, whose read-write open on Linux passes and whose positioned read fails; a symbolic link was followed, and
a second name of another file was synced in the log's place. So, in the first use's one
block and ahead of that open, the block reads the entry's metadata with no link followed and judges it by the
functions that the lazy open uses for an engine file: an entry that is no regular file answers
`NotRegularFile`, and a regular file with a second name answers `Unsupported` at `refuse a linked engine file`.
After a successful open it compares the descriptor's device and inode with the metadata read by name. If the
open fails, it checks the name again to distinguish a replacement from a stable open failure. It answers
`NotRegularFile` for a file that another entry replaced in between and for an entry that was absent at the read
and stands at the open (a peer's connection can make the log in that span; the handle's next put passes). The
landed precedent is the root's marker, whose one answer covers a marker of another type and one whose opened
file differs from the entry read; a new check string under `Unsupported` was weighed against it.

Each such refusal leaves the handle usable, sets no fault and changes no file. A refusal judged from the
metadata read ahead of the open opens nothing; a refusal of an entry replaced or made behind that read reads the
opened descriptor's metadata alone and closes it, with no byte read, written or synced. The handle's
next put judges the entry again: the state is one that another program made, not a fault of the handle's own
write. A log that is absent at the read and at the open keeps its landed answer, the quarantine of a failed
sync with the system's code 2. The judgment runs under `Durability::Full` alone, where the open by name is.

## A log past the frame bound

The engine counts a log's frames in 32 bits and the regions of its index in 16 bits
(`67-the-frame-bound-stands-at-the-engine-s-unix-index-limit.md`), and a sparse log past those counts can wrap
the engine's count at recovery. Ruled by the lead for this ticket, beside the record store's check of
`310-open-admits-a-standing-file-by-its-type-its-owner-and-its-on.md`: in the lazy open's loop over the engine
files, a log that is a regular file and holds more than `MAX_FRAMES` whole frames of the engine's smallest
frame, a page of 512 bytes and its header of 24 bytes, behind its header of 32 bytes, answers `Failed` at
`check the log's length` with the class `Other` and the code 0, before the engine opens the compartment's file
and with both files as found. A log of the bound's own length passes. The count needs no page size and is
never below the engine's own count. The blob store holds its own `MAX_FRAMES`, the expression of the record
store's and the spool's constants, since the layers keep one adapter from reading another's. The adopted route
keeps the landed length bound of the compartment's file and judges no log's length, since the caller's
connection may hold the log already.

## The seams

The handle carries two functions as private fields, as it carries its length bound, and its constructor sets
each to the standard library's own: `sync`, through which every sync of the log's descriptor at a first use
goes, and `remove`, through which the sweep and the builder's own removal of its private name go. A unit case
sets one on its handle: a sync that fails, or a removal that fails at a chosen site, that removes the name
itself first as a peer would, or that reports and waits so that the parent kills a child there. The record store
and the spool take their sync functions as arguments of a private constructor; a first use is a call on a live
handle, so the blob store's seam is a field. The function that judges and opens the log's entry, `log_entry`,
takes the open as an argument, in the landed form of the opener of the root, so that a unit case observes that a
refusal ahead of the open opens nothing and replaces the entry inside the open.

## The new answers and what they were weighed against

- `Unsupported` at `refuse a linked compartment's file`, beside the landed `refuse a linked engine file`,
  against `NotRegularFile`, whose sentence names an entry of another type.
- `Unsupported` at `refuse a file of another owner`, against `ModeBits`, whose sentence names a group or other
  bit.
- `Failed` at `remove a builder's private name`, against the builder's landed step `remove the private name`,
  which names the builder's own removal.
- `Failed` at `read this process's user`, against the landed step of a metadata read, which names a file.
- `Failed` at `check the log's length`, the record store's step for the same check.

## The key `other-owner`

The acceptance case `acceptance::p1::another_owner::a_file_or_a_log_of_another_owner_is_refused` plants a file
of another owner by binding `/etc/passwd`, a regular file of the host's root with group and other read bits,
over a compartment's file and over an empty log, and then `/proc/version`, a file of the host's root with the
same bits that counts 0 bytes, over the same two names, in a child run of the test binary under
`unshare --user --map-root-user --mount`. Where the host gives the process no user namespace with a mount, or
`/etc/passwd` is no such file of another owner than the case's directory (as for a run as
the host's root), the case
fails with `TOD_P1_WAIVED_ARMS does not list the key other-owner: <arm>` unless `TOD_P1_WAIVED_ARMS` lists
`other-owner`; with the key it writes `passed over: <arm>` to standard error, runs its controls and passes.
Where `/proc/version` is no empty file of another owner, the child writes
`passed over: /proc/version is no empty file of another owner` to standard error and runs the legs over
`/etc/passwd` alone. The
record store's ticket of the same checks landed first, and its entry
`310-open-admits-a-standing-file-by-its-type-its-owner-and-its-on.md` holds the row that adds the key to the six
of `244-an-arm-the-host-cannot-run-fails-its-case-unless-tod-p1-waiv.md`; this case reads the same key, and
both of those entries keep their bytes.

## The sentences of landed entries that this entry narrows

Each landed entry keeps its bytes; this entry reads each quoted sentence as its right column states.

| Sentence | How this entry reads it |
|---|---|
| `38-building-a-compartment-s-file-its-sync-points-and-the-hard-l.md`: "A builder killed between steps 5 and 6 leaves a private name that is a second hard link to the published file. The engine derives the log and shared-memory names from the path it opens, so a private name is never opened with the engine, and a later sweep of leftovers only unlinks them." | The sweep now stands, for that leftover: the admission of the compartment removes each private name that names its file, under the handle's lock, before the engine opens the file. |
| The same entry, step 6: "It removes the private name." | It removes the private name, and passes where the name is already gone. |
| `38-a-payload-is-a-row-of-its-compartment-s-file.md`: "no sweep of leftover private files", and the first entry above, step 1: "so a leftover of a killed building stays as it was" | Both stand for a private file of no published name; a private name of a published file is removed at that compartment's admission. |
| `38-a-compartment-s-file-is-checked-as-the-record-store-s-file-i.md`: "the compartment's file may have a second link, which a builder killed between steps 5 and 6 leaves" | It may have one only where every other name is a private name of the builder in the root, which the admission removes; every other second name is refused. |
| `38-two-named-limits-of-the-owner-only-modes.md`: "one that kept the write bit and lost the read bit passes those checks, and the engine's open of it fails" | For the blob store's log that holds bytes, the lazy open refuses it ahead of the engine. |
| `244-an-arm-the-host-cannot-run-fails-its-case-unless-tod-p1-waiv.md`: "Six keys name arms:" | As `310-open-admits-a-standing-file-by-its-type-its-owner-and-its-on.md` reads it: a further key, `other-owner`, names the arm of a case that plants a file of another owner, and this entry's acceptance case reads that key too. |
| `294-the-first-use-writes-the-log-again-before-it-copies-a-frame.md`: "The first-use block opens the log by its name for reading and writing, with links followed, as the read-only open of "A handle's first use empties a log that holds bytes" did" | Under `Full` the block reads the entry's metadata by its name with no link followed, refuses a symbolic link, an entry of another type and a second name, and then opens the entry by its name for reading and writing. The name can change between that read and the open; the comparison of device and inode behind the open shows that the opened file is the entry read by name. |
| The same entry, limit 6: "The edited case `a_failed_sync_behind_the_checkpoint_quarantines_the_handle` links the log's name to `/dev/zero`, so the second write writes no byte and the device refuses the sync" | The case leaves the log at its own name and fails the sync through the handle's `sync` field with the system's code 22. It shows that a failed sync of the descriptor opened at the log's name stops the pass; the injected error stands for a failed sync and shows no device's answer. |
| `263-a-handle-s-first-use-empties-a-log-that-holds-bytes.md`: "The log opened by name, links followed, is the line the step keeps, and the descriptor it opens now also gives the byte that gates the step; closing it turns the landed case of a failing log sync red, which needs the link, so it takes a decision of its own." | The log is opened by name behind the judgment of its entry, which refuses a link at that name. The cases of a failing log sync fail it through the handle's `sync` field and plant no link. |

## The way out of each refusal

Each runs while no handle is open on the root.

- A second name that is no leftover: every name of a copy by hard links is removed, and an independent copy is
  made from the original root alone, as the record store's entry
  `183-open-refuses-a-log-an-index-or-a-journal-with-a-second-hard.md` gives it for its store.
- A file or a log of another owner: the compartment stays unopened until a person who may change a file's
  owner has put it under the user that the store's processes run as.
- A log that holds bytes without its owner's read bit: its owner sets the bit.
- A log past the frame bound: the compartment stays unopened and its files are kept as found for a person to
  read with the engine's own tools.
- An entry at the log's name that is no sound log: the entry is put right by hand, and the handle's next put
  judges it again.

## What stays

1. An index (`-shm`) that another user owns keeps the answer it has, and no call changes a file's owner. Both
   come back when a deployment names a process that opens a store as another user than the main file's owner.
2. A leftover that names no published file stays in the root with any engine file beside it, and the sweep
   syncs nothing of its own.
3. A second name in the root of the private form is taken for a leftover and removed at the next admission;
   the root's namespace is the store's own by the crate's text.
4. The checks read names. A name that changes between a check and the engine's open, or between the first
   use's judgment and its open of the entry, is met unchecked but for the comparison behind that open.
5. A sweep can remove a private name between another process's link and its own removal; that builder passes.
   The sweep removes only names that held the admitted file's inode at its metadata read.
6. A file's owner is read from its metadata by name. Where the root stands behind a mount that maps owners, the
   check judges the owner as that view shows it.
7. The sweep removes by name, and the count trusts the metadata. A private name can come to hold another file
   between the sweep's metadata read and its removal: once a peer's sweep or the name's builder has removed
   it, a process of the same id can create it again with the same counter, such as a process in another pid
   namespace on the same root or a restarted process that holds the dead builder's id. The builder's own
   removal of its private name behind its link meets the same reuse. The builder whose private name is then
   removed fails its put with the handle usable, and no stored byte is lost, since a builder builds a
   compartment whose file was absent. A second name that the count of names does not show, such as the same
   file behind a second mount, is outside the check.
8. The first use's judgment shows a regular file of one name at the log's name, and that the block syncs that
   very entry. It does not show that the entry is the log that the handle's connection holds.
9. On the adopted route no engine file's owner, mode or length is judged, the log's frame bound among them; the
   caller keeps that duty, which `adopt`'s doc states as the lazy open's checks of the engine files.
10. The second read of the metadata stands behind the listing, so a name that is removed between the two is
    counted by neither. (a) A file with two leftovers that a peer's sweep removes one by one around this
    handle's listing is refused once at `refuse a linked compartment's file`, and the next call passes. No
    builder leaves two leftovers of one file: a second builder's link answers that the name exists, and its
    private file is another inode. (b) A file with a live builder's leftover beside another second name, whose
    builder removes the leftover between this handle's listing and its second read, is admitted once with that
    second name standing, and the next admission refuses it. That state needs a copy of the root by hard links
    made while a builder of another handle is at work. A second listing behind the second read closes both; it
    comes back when a deployment names two processes, or two handles, that build in one root, or when a run
    shows a compartment's file admitted beside a second name.
11. A file of the host's root with no group or other bit, such as `/proc/kmsg` at mode 0400, binds in a user
    namespace as a file of another owner with the source's mode; the case binds `/etc/passwd` and
    `/proc/version`, whose group and other bits show the owner's refusal ahead of `ModeBits`, and no case binds
    a file of another owner that the process cannot read.
12. The lazy open counts a log's length at the engine's smallest frame, a page of 512 bytes and its header of
    24 bytes, so its count is never below the engine's. A sound log of pages larger than 512 bytes is refused
    from the same length on, although the engine counts fewer frames in it. A log's length up to 535 bytes past
    a whole frame adds no frame to the count. The check judges the physical length of the log that stands at the
    open; the write path's check of the log's standing length before a batch does not bound the log that one
    batch or a peer leaves.
13. A compartment's file refused for a second name that is no leftover, or whose sweep stopped at a failed
    removal, is judged again at each call that reaches the count of names: under the handle's lock that call
    lists every entry of the root, reads the metadata of each name of the private form, and on a mismatch reads
    the file's metadata once more. An installed compartment and a file of one name make none of these reads, and
    a repair of the root is met at the next call. A memo of the refused file by its device, inode, count of
    names and change time comes back when a run shows that listing in a call's cost.
14. The case `a_root_that_cannot_be_listed_fails_the_count_and_a_file_of_one_name_lists_nothing` fails the
    root's listing by a root at mode 0300 and reads the answer at `read the root`. A private name's metadata
    read that fails, and a private name removed between the listing and its metadata read, rest on a read of
    the code: a case of those two answers needs a seam on the metadata read beside the handle's two seams.
