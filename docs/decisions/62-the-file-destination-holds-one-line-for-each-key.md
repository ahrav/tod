# The file destination holds one line for each key
Area: File destination

`tod-destination-file` holds `FileDestination`, a destination over a file it is given: `open(path)` takes an
existing regular file for reading and appending, and creates, truncates and changes nothing. It reads the path's
type, following links, before it opens the file, and reads it again from the opened file, so a directory, a
device or another file that is no regular file is refused without being opened for data, a path replaced by a
file of another type between the two steps is refused once opened, and a link to a regular file opens; a path
replaced by another regular file between the steps opens that file. It reads no environment variable and
checks no mode bits, since a grader makes the file under its own umask. A refusal is an `OpenError`, the crate's
own `#[non_exhaustive]` enum with `Display` and `Error`: `Io` holds the `io::Error` of a failed type read or
open, which `source` gives, and `NotRegularFile` names a refused type. The type has no `Clone`; a second handle is
a second `open`, and every handle opened over one file reaches one destination store.

One held write is one complete line of ASCII with no space, then one line end:
`{"key":"<K>","destination":"<D>","payload":"<P>","payload_hash":"<H>","receipt":"line-<n>"}`. `<K>` is the
operation id and `<H>` the payload hash, each as 64 lowercase hex digits; `<D>` and `<P>` are the lowercase hex
of the destination text's bytes and of the payload; `<n>` is the line's ordinal from 1. The adapter writes the
line by hand and links no JSON crate.

`deliver` takes the handle's mutex and, inside it, the file's exclusive lock. Under the lock it reads the whole
file and matches on `key` alone among the complete lines: a held key returns the first line's receipt and appends
nothing, whatever task or bytes the call carries. An absent key appends its line and syncs the file's data before
the receipt returns. A line's receipt is its ordinal, so a found line's receipt comes from its place in the file.
A call that finds its key's line syncs the file before the receipt returns, which covers a line whose appender
stopped between its write and its sync. `lookup` takes the mutex and then the shared lock. The handle keeps no
key of its own, so a line that another handle or another process appended is found. The mutex comes first
because the file lock gives no exclusion among the users of one open file, and the standard library leaves a
second lock taken through an open file that already holds one unspecified. Under contention a call waits for the
file lock with no bound.

The contract asks this of its callers, and the adapter detects none of it. Every handle opens the same file,
which stays in place, untruncated and unrewritten while it serves as the store. Every other writer takes the same
file lock across its check and its append and follows the same line and key rule. The file's maker makes the
file's directory entry durable. The file requires a filesystem where a failed write leaves the file's length
unchanged: a write that returns an error has appended no byte. The `sync` mount option, the file's sync
attribute, a filesystem's own synchronous-write policy, and a network or userspace filesystem each break this,
and the list is not complete. The filesystem's data
sync reaches stable storage and its file lock excludes across open files. Every sync of the file has succeeded:
after a failed sync a later sync can succeed while the failed data never reached stable storage, so the
found-line sync shows nothing for data whose own sync failed. A failed sync answers by the step that reports it:
the sync after the append's last write answers `OutcomeUnknown`, and the sync of a found line answers
`Unavailable`. On a filesystem that breaks the property,
a write can return an error after its bytes reached the file, a failed sync inside the write among them. The
append then answers by its count of the bytes that successful writes report, `Unavailable` at a count of zero,
while the line can stand in the file; the callers' guarantee keeps the store out of that case.

A failure before the first byte of the line is accepted (the lock, the read, the sync of a found line, a write
that accepts no byte) is `Unavailable`. The append writes the line by repeated writes, writing again after an
interrupted one, and counts the bytes that successful writes report; a failure from the first counted byte on,
or of the append's sync, is `OutcomeUnknown`. At a count of zero, `Unavailable` relies on the callers' guarantee
above that a failed write appended zero bytes. A failed release answers `Unavailable` after a found line; after
an appended and synced line, `deliver` returns its receipt whatever the release answers. A failed release in
either verb also drops the handle's descriptor under the handle's mutex and retires the handle: every later
call on it answers `Unavailable` ahead of any file access and further access takes a new `open`. The drop
closes the descriptor, which releases the remaining lock if that descriptor is the last one for the open file
description; a later caller or a successor on another open then waits on no lock of an idle descriptor. A
duplicate of the descriptor, or a descriptor that a child process inherited at a fork, keeps the lock until it
closes too, and a conflicting call on another open waits for the lock until then. The adapter never answers
`Refused`, and a failed `lookup` is `Unavailable`.

The crate's unit tests drive the append over a scripted writer for the byte boundary and for a failed sync after
the whole line, and pass a failed release to `settle`, the one function that handles the release's result,
while the descriptor holds the file's lock. That failure is injected at `settle`; the tests observe no failed
unlock of the system. On Linux two cases of the module `procfs_faults` reach a failed read through both verbs
and a failed sync
of an appended line through `deliver` over two files of the process filesystem, as
`62-the-adapter-s-tests-reach-a-failed-read-and-a-failed-sync-th.md` records. On every other target the rule of
the append's sync stands on the unit test alone and the rule of a failed read has no test. The sync of a found
line, a failed file lock and the type read after the open have no test on any target and are checked by reading
the code, since no file the tests can make fails those steps alone. A failed write has no test through
`append_synced` or `deliver` on any target; the unit test of the byte boundary calls `append_all` alone.

The contract covers an empty file and a file of complete lines of the form above whose last byte is a line end. A
file that holds a complete line of another form is outside the contract: the adapter counts that line among the
lines, matches no key on it unless the line opens with that key's prefix, and refuses it nowhere. A file whose
last byte is no line end is outside the contract too; the adapter then answers as follows and repairs nothing. A partial last line holds no write. A key on a complete line keeps its receipt from
both verbs. Every other `deliver` answers `Unavailable` and appends nothing, so an append that failed part way
leaves no second line for any key. A `lookup` whose key field the partial line opens with, or stops inside,
answers `Unavailable`, since that write's outcome is unknown and can be the call's own; it does so on every call
until the file is repaired, so `reconcile_task` stops at that operation. A `lookup` of a key whose prefix the
partial line already leaves answers `None`, so the walk goes on past unrelated keys. A torn-tail repair and the
refusal of a foreign line wait for the first process kill at a destination.

The crate's cases over regular files stand under `conformance::destination::`, the graded filter. They run
`conformance` and `conformance_shared`
over two handles from two `open` calls, on a fresh file and again after both are dropped and the file is opened
anew, with an `observe` that parses each line with `serde_json`, rebuilds the line from its five fields in their
order and compares it with the line's bytes, checks its ordinal, its payload hash and its destination text, and
decodes its hex. Further cases pin the bytes of one line; show `open` failing on an absent path with no file made
and refusing a directory by type, and on Unix refusing a device by type and opening a link to a regular file;
show that the lines of a file stand across `open` and that a held
key appends nothing; show the answers over a partial last line under a full key prefix, over one cut inside
the key's field or before its first digit, and over a whole line that lacks its line end, with the file's bytes
unchanged; and show in `a_key_that_differs_in_its_last_digit_is_another_key` that a line whose key differs from
an operation's id in its last hex digit alone is another key's, so the operation's `lookup` answers `None` and
its `deliver` appends a line of its own. The two cases over the process filesystem stand in `procfs_faults`, a
module of the same test file beside `conformance`, so the workspace's run holds them and the graded filter rests
on regular files alone: a Linux host whose process files are masked passes the filter over a correct adapter. On
Linux `procfs_faults::a_failed_read_is_unavailable_from_both_verbs` runs both verbs over `/proc/self/mem` and
`procfs_faults::a_failed_sync_of_an_appended_line_is_an_unknown_outcome` runs `deliver` over
`/proc/thread-self/comm`, two files of the process filesystem.
The case `a_call_waits_for_a_conflicting_file_lock` holds the lock through a third open of the file,
as another process would: under a shared lock a `lookup` answers and a `deliver` is still waiting after a wait
window, and under an exclusive lock a `deliver` and a `lookup` on a second handle are still waiting, then the
`deliver` finds the line appended by hand under that lock and appends none of its own. It observes waits on
another holder's lock; whether a `deliver` keeps its own lock from its key check through its append is left to
the racing rounds of `conformance_shared`, which see a gap by chance. A wait window shows a waiting call only
where the call reached the file lock inside it, so the case fails an adapter with no file lock whenever its call
runs inside the window, and a correct adapter passes whenever each expected reply arrives within the case's 30 s
answer bound. The case takes its own locks without waiting, so a lock that a call kept fails it rather than
hanging it.
Each case besides the two over the process filesystem makes its file in a new directory under the target's
temporary directory, names the file on standard error, and removes both by name once it has passed. The two
cases over the process filesystem make and remove no file: each opens its process file in place, and the sync
case writes the thread's name back. The unit tests of a failed release make their file in a new directory under
the system's temporary directory and remove both by name once they have passed.
