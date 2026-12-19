# A compartment's file is admitted by its type, its owner and its one name, a builder's leftover is swept, and the log's entry is judged at a first use
Area: Local blob store

This adds checks to the blob store's lazy open (`opened` of `crates/tod-blob-fs/src/file.rs`), to the admission of
`adopt`, to the builder's removal of its private name (`build` of `src/build.rs`) and to a handle's first use
(`write` of `src/write.rs`). The record store's entry
`310-open-admits-a-standing-file-by-its-type-its-owner-and-its-on.md` gives the record store the same checks of a
standing file, and this entry follows its forms where the two stores meet.

## The checks of a compartment's file

**The owner.** The lazy open reads the compartment's file's metadata once, no link followed, before the engine
opens the file; on the adopted route the admission reads it once for the landed length bound. The owner check
joins that read: where the file's owner is not this process's user, the call answers `OpenError::Unsupported` at
the check `refuse a file of another owner`. A process that opens a file of another user can pair a log that one
user's process wrote with a file another user's process changes, and the first deployment rests on one user that
owns every store file. The lazy open also judges the log's owner the same way, in its loop over the engine files.

**This process's user** is read once a call, behind the read of the file's metadata, as the owner of the read end
of a pipe that the call makes and closes, which is how the binary's set-up reads it (`run_user` of
`crates/tod/src/stores.rs`); the layers keep an adapter from calling into the binary's crate, so the adapter holds
those few lines of its own, as the record store does. A `get` of a compartment with no file makes no pipe. A pipe
that cannot be made answers `OpenError::Failed` at the step `read this process's user`, with the system's class
and code. Weighed against: the owner of `/proc/self`, which reads another user for a process that the kernel
marks as not dumpable; and a binding of the system call that reads the user, which needs `unsafe` code or a
dependency, and the crate keeps `#![forbid(unsafe_code)]` and its two dependencies.

**The log's read bit.** A log that holds bytes and lacks its owner's read bit answers the landed `Unsupported` at
`check that the files write`, as one that lacks the write bit does. The engine's open of such a log fails behind
the lazy open (`Unavailable` at `set the synchronous level` with the engine's code 14), so the refusal moves ahead
of the engine and names the file. The landed repair of an empty log or index at a masked mode stands as it is.

**The log's length.** In the same loop, a log that is a regular file past the frame bound is refused before the
engine opens the compartment's file, in the form of the record store's check of
`310-open-admits-a-standing-file-by-its-type-its-owner-and-its-on.md`: `Unsupported` at `check the log's length`
where the log holds more than `MAX_FRAMES` whole frames of 536 bytes, the engine's smallest frame, behind its
32-byte header; a log of the bound's own length passes. The lead ruled this addition on 17 December, from the
decision panel's hold on a decline of the batch put's review (round 2's finding C23 of pull request 237: a lazy
admission lets the engine recover an oversized log before bounding it). The adopted route keeps the landed length
bound of the compartment's file alone.

**The count of names.** Where the file's metadata counts more than one hard link, the sweep below decides: a
file whose every other name is a leftover is admitted, and every other file with a second name answers
`Unsupported` at the check `refuse a linked compartment's file`, beside the landed `refuse a linked engine file`.
A root copied by hard links shares each compartment's file with the store, and the engine ties a log to its main
file by name alone, so a handle on the copy can pair the copy's older log with the store's newer file.

**The order.** The type is judged first, then a failed pipe, then the owner of the file and of the log, and then
the landed refusals in their landed order: a group or other bit, the file's length and the log's, a journal, a
missing owner's bit, an engine file with a second hard link. A file of another owner is refused as that whatever
its mode. The count of names stands last of the refusals, since it is the one that can remove names: every
refusal that changes nothing answers first. Behind it stand the landed repair of a masked empty engine file and
the engine's open. On the adopted route the order is the type of the entry at the compartment's name
(`NotRegularFile` for an entry that is no regular file), the owner, the landed length bound and the count of names,
each ahead of the admission's first statement on the caller's connection but for the one landed read named below;
no engine file's owner, mode or length is
judged there, as before. One landed check stands ahead of them: on a root whose name is no UTF-8 the check of the
connection's file name reads `PRAGMA database_list`, which loads no schema and changes no setting, and that
identity check stays ahead of every removal, so a connection on another file removes no name.

Through the landed conversion of an open error into a call's failure, each refusal answers a `put` or a `get` as
`Refused` with the handle usable; a failed read of this process's user and a failed removal of the sweep answer
`Unavailable`. Each refusal ahead of the sweep, the count of names included, leaves every name and every byte as
found: the store unlinks nothing, repairs nothing and writes nothing for it. A refusal or a failure behind the
sweep (the engine's open, the lazy open's later checks of the file, `adopt`'s later checks of the connection)
finds the file's leftover private names removed, with no published name and no byte changed; a failed removal
leaves the removals ahead of it in place.

## The sweep

Where a compartment's file counts more than one hard link, on the lazy open and on the adopted route alike, the
admission lists the root once and counts the entries that have the private name's form and whose metadata, no
link followed, names the same device and inode as the compartment's file. The form is `.new-`, one or more
decimal digits, `-`, one or more decimal digits, `.db`; the private functions `private_name` and `is_private_name` of
`src/build.rs` spell it and recognize it from the same constants, the builder names its file with `private_name`,
and the sweep calls `is_private_name`.

- Where that count is the file's count of links less one, every other name is a leftover of the builder, and the
  admission removes those names, under the handle's lock, before the engine opens the file (on the adopted
  route, ahead of its first statement on the caller's connection, but for the file-name read on a root whose name
  is no UTF-8, which the paragraph on the order names). A name that is already gone passes: another
  handle's sweep took it. A failed removal answers `OpenError::Failed` at the step `remove a builder's private
  name`, with the system's class and code, and removes nothing more.
- Where the count differs, the admission reads the file's metadata by name once more: an entry that is no regular
  file answers `NotRegularFile`, and an entry of another device or inode than the first read, or a second mismatch
  of the count, is refused at `refuse a linked compartment's file`, each with nothing removed. The builder's link
  and its removal are two calls, so a listing can stand behind a removal that the first read stood ahead of: the
  second read passes a file whose builder removed its one leftover in that span. The type and identity checked at
  that read narrow the span of limit 4 to the time behind the second read; they do not close it.
- Every other second name (outside the root, in the root of another form, beside a leftover) answers `refuse a
  linked compartment's file` and removes nothing.
- A listing of the root that fails answers `Failed` at the landed step `read the root`, and a private name's
  metadata that cannot be read at the landed step `read a compartment file's metadata`; a private name that is
  gone between the listing and its metadata read is passed over. The cases place a listing that fails (a root
  without its read bit) and a second read that fails; no case places a private name's failed metadata read or a
  name gone between the listing and that read, since both need a seam over the listing that the handle does not
  carry.

Why the one leftover is admitted and removed: the builder publishes a new compartment's file by a hard link and
then removes its private name, so a process killed between the two leaves the published file with two names,
both in the root. A count of names that refused that state would need a person behind a kill between two system
calls, and the specification's SC4 asks that a kill at any moment leave a store the next open admits. The
leftover is recognized by its form and its inode, in the root; weighed against admitting any file of two links,
which admits a copy by hard links, and against a record of the builder's private name, which a killed builder
cannot write.

**When the sweep runs.** At the admission of the compartment whose file the leftover names, and at no other time:
a handle's first `put` or `get` in that compartment, or an `adopt` of it. It lists the root only where the file
counts a second name, so an admission of a file with one name gains no directory read. While a file is refused for
a second name, each call that names its compartment lists the root again under the handle's lock, so calls on the
handle's other compartments wait behind a listing that grows with the root's entries; the refusal ends once the
file has one name. No measure of the gate plants a second name or a leftover, so no reading covers the listing.

**The builder passes where its private name is gone.** The builder removes its private name behind the link,
through the same removal function as the sweep. Where that removal finds no such name, a sweep of another handle
took it between the link and the removal, and the building passes; where a process of the same id built with the
same counter in that span (limit 7), the removal unlinks that builder's private name. Before this entry that put
failed as
`Unavailable` at `remove the private name`, with the handle usable, although the compartment's file stood
published.

**A leftover that names no published file stays.** A builder killed ahead of its link leaves a private file with
one name, and where it died inside the engine also a log, an index or a journal beside it. No admission opens
such a name, since a builder never reuses a private name. The sweep leaves it: the adapter cannot tell it from
the private file of a builder at work in another process, and the blob store holds no lock across processes under
which it could. It costs its names and at most the layout's few pages. A sweep of those names needs one owning
process for a root, which the service's ticket of that rule gives the first deployment, and is later work.

**What a kill inside the sweep leaves.** The sweep's one kind of write is the removal of a name, so a kill inside
it leaves the file with some of its leftovers removed and the others in place: a file whose every other name is
still a leftover, or a file of one name. The next admission meets one of the two and admits it. The sweep syncs
nothing of its own: the first use syncs the root before the handle's first put returns. A power loss ahead of that
sync can undo the sweep's removal, and the next admission removes the leftover again; where it also undoes the
builder's link, the file stands under its private name alone, a leftover that names no published file, which stays
as above, and no put returned behind that link. Two handles of two processes that
sweep one leftover both pass: the one that removes second finds no such name (or, as limit 7 gives it, a name
that a process of the same id made again), and the one that lists behind the
other's removal counts no private name and reads one link at its second read. The sweep runs before the engine
opens the file, as the landed repair of a masked mode does, so a file that the engine then refuses has lost its
leftover names; no published name and no byte changed.

## The log's entry at a first use

In the first use's one block, under `Full` alone and ahead of the open of the log's entry by its name, the block
reads the entry's metadata, no link followed, and judges it by the lazy open's own function for an engine file
(`regular`, and `second_name` for its links), so an entry has one judgment on both paths: an entry that is no
regular file (a named pipe, a directory, a symbolic link, a device) answers `OpenError::NotRegularFile`, and a
regular file with a second name answers `Unsupported` at `refuse a linked engine file`. Behind the open it
compares the opened file's device and inode with that read, and answers `NotRegularFile` for a file that another
entry replaced in between and for an entry that was absent at the read and stands at the open; a peer's
connection can make the log in that span, and the handle's next put then passes. It also refuses, at `refuse a
linked engine file`, an opened file whose descriptor counts a second name. Each refusal leaves the handle usable,
sets no fault and changes no file; a refusal of the entry by its type or its links opens nothing, and a refusal
behind the open drops the descriptor it opened before any read or sync. The handle's next put judges the entry
again; under `Full` each put on that compartment syncs the root and reads the entry's metadata again under the
handle's lock, until the entry passes, after a refusal and after a failed metadata read alike. A log that is absent at the read and at the open keeps its earlier answer, the quarantine of a failed
sync. A metadata read of the entry that fails for another cause answers `Unavailable` at `read a compartment
file's metadata`, as the lazy open answers it, with the handle usable and the first use owed; before this entry the
open by name met that cause and quarantined the handle. Before this entry the block opened whatever stood at the
log's name, read and write: a named pipe opened at once, as such an open of a named pipe does on Linux, and the
block's first read of it failed with code 29 and quarantined the handle; a directory failed its open with code 21
and quarantined the handle; a symbolic link was followed, and a second name of another file was synced in the
log's place.

A replaced or newly made entry answers `NotRegularFile`, the first use answers as the lazy open does, and the
handle stays usable: the state is one that another program made, not a fault of the handle's own write. The
landed precedent is the root's marker, whose one answer covers a marker of another type and one whose opened file
differs from the entry read. Weighed against a new check string under `Unsupported`.

## The seams

The handle carries two functions as private fields, as it carries its length bound, each set by the handle's
constructor to the standard library's own: `sync_log`, through which every sync that a first use makes of the
log's descriptor goes (`File::sync_all`), and `remove`, through which the sweep and the builder's own removal go
(`fs::remove_file`). The record store and the spool take their sync functions as arguments of a private
constructor, which the blob store's first use, a call on a live handle, cannot. Through `sync_log` the cases of a
failed log sync rest on no planted entry at the log's name, which the first use now refuses; through `remove` a
case fails the sweep or the builder at a chosen removal, and a case kills a child at the builder's own removal. A
kill inside the sweep is argued from the failed removals, and no case runs one. The function that judges and opens
the log's entry, `open_log_entry`, takes the open as an argument, so that a case observes that a refusal opens
nothing and replaces the entry between the read and the open.

## The new answers and what each was weighed against

- `Unsupported` at `refuse a linked compartment's file`, beside the landed `refuse a linked engine file`, against
  `NotRegularFile`: the file is a regular file, and the refusal names the state, a second name, that a person
  ends by removing names.
- `Unsupported` at `refuse a file of another owner`, against `ModeBits`: a file of another owner can hold the
  owner's bits alone, and the answer names the owner, which `ModeBits` does not.
- `Failed` at `remove a builder's private name`, against the builder's landed step `remove the private name`,
  which names the builder's own removal of its own name; the sweep removes another builder's name.
- `Failed` at `read this process's user`, against the landed step of a metadata read, since the pipe is no file of
  the store.
- `Unsupported` at `check the log's length`, the record store's check string for the same bound.

## The key `other-owner`

The record store's entry `310-open-admits-a-standing-file-by-its-type-its-owner-and-its-on.md` landed first and
holds the row for the key `other-owner` of `TOD_P1_WAIVED_ARMS` beside the six keys of
`244-an-arm-the-host-cannot-run-fails-its-case-unless-tod-p1-waiv.md`, which keeps its bytes. The blob store's case
of the key is `acceptance::p1::another_owner::a_file_or_a_log_of_another_owner_is_refused` of
`crates/tod-blob-fs/tests/acceptance.rs`. It runs its own test binary again through
`unshare --user --map-root-user --mount`, and the child binds `/etc/passwd`, a regular file of the host's root with
group and other read bits, over the compartment's file name of one store and over an empty log of another, with
`mount --bind`; inside the namespace the case's own files read as owner 0 and the bound file as the kernel's
overflow user. The child refuses to run outside a mapped user namespace with a mount namespace of its own, and
outside the scratch root. Where a probe run of `unshare` with the three flags cannot bind `/etc/passwd`,
`/etc/passwd` is no regular file of another owner than the case's directory with the other read bit, or the
parent's mount namespace cannot be read, the host cannot run the arm, and the case fails with
`TOD_P1_WAIVED_ARMS does not list the key other-owner: <arm>` unless the variable lists the key; with the key it
writes `passed over: <arm>` to standard error, runs its controls and passes. A run as the host's root takes that
path.

The unit case `tests::names::the_admission_checks_run_before_the_engine_opens_the_file` reads the landed key
`denied-open` under its landed condition, that the process reads a file without its read bit. Its line reads under
`cargo test -p tod-blob-fs --lib -- the_admission_checks_run_before_the_engine_opens_the_file --nocapture`.
The unit case `tests::names::a_failed_listing_or_second_read_fails_the_sweep_with_nothing_removed` reads the same
key where the process lists a directory without its read bit, and then runs its control and its second-read row.

## The sentences this entry narrows

| Sentence | How this entry reads it |
|---|---|
| `38-building-a-compartment-s-file-its-sync-points-and-the-hard-l.md`: "A builder killed between steps 5 and 6 leaves a private name that is a second hard link to the published file. The engine derives the log and shared-memory names from the path it opens, so a private name is never opened with the engine, and a later sweep of leftovers only unlinks them." | The sweep now stands, for that leftover: the admission of the compartment removes each private name that names its file, under the handle's lock, before the engine opens the file. |
| The same entry, step 6: "It removes the private name." | It removes the private name, and passes where the name is already gone. |
| `38-a-payload-is-a-row-of-its-compartment-s-file.md`: "no sweep of leftover private files", and the first entry above, step 1: "so a leftover of a killed building stays as it was" | Both stand for a private file of no published name; a private name of a published file is removed at that compartment's admission. |
| `38-a-compartment-s-file-is-checked-as-the-record-store-s-file-i.md`: "the compartment's file may have a second link, which a builder killed between steps 5 and 6 leaves" | It may have one only where every other name is a private name of the builder in the root, which the admission removes; every other second name is refused. |
| `38-two-named-limits-of-the-owner-only-modes.md`: "one that kept the write bit and lost the read bit passes those checks, and the engine's open of it fails" | For the blob store's log that holds bytes, the lazy open refuses it ahead of the engine. |
| `244-an-arm-the-host-cannot-run-fails-its-case-unless-tod-p1-waiv.md`: "Six keys name arms:" | The record store's entry `310-open-admits-a-standing-file-by-its-type-its-owner-and-its-on.md` holds the row of the further key `other-owner`; the blob store's case above reads the same key. |

## The way out of each refusal

Each runs while no handle is open. For a second name that is no leftover, every name of a copy by hard links is
removed and an independent copy is made from the original root alone, as the record store's entry of #183 gives
it. For a file of another owner, the compartment stays unopened until a person who may change a file's owner has
put it under the user that the store's processes run as. For an entry at the log's name that is no sound log, the
entry is put right by hand. For a log past the frame bound, the compartment stays unopened and its main file and
log are kept together as found, for a person to read independent copies of them with the engine's own tools,
since no writer of the store made that log.

## What stays

1. An index (`-shm`) that another user owns keeps the answer it had, and no call changes a file's owner. Both come
   back when a deployment names a process that opens a store as another user than the main file's owner.
2. A leftover that names no published file stays in the root, with any engine file beside it, and the sweep syncs
   nothing of its own.
3. A second name in the root of the private form is taken for a leftover and removed at the next admission; the
   root's namespace is the store's own by the crate's text.
4. The checks read names. A name that changes between a check and the engine's open, or between the first use's
   judgment and its open of the entry, is met unchecked but for the comparison behind that open; a named pipe put
   at the log's name in that span opens at once, as a read and write open of a named pipe does on Linux, and the
   comparison behind the first use's open refuses it.
5. A sweep can remove a private name between a live builder's link and its own removal in another process; that
   builder passes. The sweep matches names to the admitted file's inode at its listing and removes them by name, so
   the one other state of a live builder it can touch is a reused private name, as limit 7 gives it.
6. A file's owner is read from its metadata by name. Where the root stands behind a mount that maps owners, the
   check judges the owner as that view shows it. A file of the host's root with no group or other bit binds in a
   user namespace as a file of another owner with the source's mode; no case of this entry plants one, so no case
   isolates the owner's answer ahead of the engine's open from the mode bits' answer.
7. The sweep removes by name, and the count trusts the metadata. A private name could come to hold another file
   between its metadata read and its removal only if the name was freed, by its builder's removal or by another
   handle's sweep, and a process of the same id, a restart that reuses the id or a process of another PID
   namespace on the same root, built with the same counter in that span. The sweep, or the first builder's own
   removal behind its link, then removes that builder's
   private name: its put fails with the handle usable where the removal came ahead of its link, and passes where it
   came behind. A second name that the count of links does not show, such as the same file behind a second mount, is
   outside the check.
8. The first use's judgment shows a regular file of one name at the log's name, and that the block syncs that very
   entry. It does not show that the entry is the log that the handle's connection holds.
9. On the adopted route no engine file's owner or mode is judged; the caller keeps that duty.
10. The second read of the metadata stands behind the listing and refreshes the file's count of links, after it
    checks that the entry at the name is a regular file of the first read's device and inode, so a
    private name that the listing kept and that is removed before that read counts in the listing and not in the
    fresh count. (a) A file with two leftovers that a peer's sweep removes one by one around this handle's listing is
    refused once at `refuse a linked compartment's file`, and the next call passes; no builder leaves two
    leftovers of one file, since a second builder's link answers that the name exists. (b) A file with a live
    builder's leftover beside another second name, whose builder removes the leftover between this handle's
    listing and its second read, is admitted once with that second name standing, and the next admission refuses
    it; that needs a copy of the root by hard links made while a builder of another handle is at work, and the
    first deployment keeps one owning process a root. A second listing behind the second read closes both; it
    comes back when a deployment names two processes, or two handles, that build in one root, or when a run shows a
    compartment's file admitted beside a second name.
