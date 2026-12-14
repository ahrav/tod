# An opener holds spool.lock for the length of open
Area: Intake spool

An opener must be told apart from a validated handle, the handle that `open` or `create` returned. On the
parent the directory's lock had two modes, and an opener in the middle of its `open` and a validated handle
both held it shared; the engine tells no opener whether its own first read made the log. So a second opener
could join a log whose maker had not finished its checked directory sync, and a log made again on the same
inode joined as the old one.

`create` makes `spool.lock` new, as an empty regular file of mode 0600 under any umask, under the directory's
exclusive lock and before `spool.db`, so the directory's first sync covers its name; the steps of a failed
making are "create the spool's lock file", "set the spool's lock file's mode" and "sync the spool's lock
file". After every check by name that `open` runs, and before it opens the directory's handle, `open` reads
the kind of `spool.lock` with no link followed and, where it is a regular file, opens it. It takes that
file's exclusive `flock` lock before its first try at the directory's lock and holds it until it returns.
One busy timeout from one start, taken before the first try at the opening lock, bounds the waits at both
locks; an opener still waiting at the opening lock then answers the existing value, `Failed` at "hold the
live spool" with code 0, and a lock call that fails with a system error answers that step with the system's
code. The adopting function keeps its own start for its turn to the shared lock, and each statement of the
kept connection has the engine's timeout, so the whole of `open` has no single bound. `open` reads no length,
content or mode bit of the file, and a handle keeps no descriptor of it. Both locks are `flock` locks on
files that the engine never locks. The order is the opening lock, then the directory's lock; `create` and a
handle's calls never try the opening lock. On a failed return the connection closes first, then the
directory's lock is released, then the opening lock. On success `open` releases the opening lock, and the
handle keeps the connection and the directory's lock. Under the opening lock the tries at the directory's
lock stand as before: exclusive first, then shared, and each answer of a check keeps its arm.

Under the opening lock one opener at a time stands inside `open`, so a holder of the directory's shared lock
is a validated handle or that opener. A joiner keeps a log that its own first read made after the last
handle's close removed the earlier one: no second opener can join it, and the joiner's sync runs on a handle
opened before that read. The private function that opens a joiner's connection therefore no longer compares
the log's device, inode and birth time; it still answers "no join" where no log stands at the name before the
connection opens, and it still compares `spool.db`'s device and inode. It makes no second, exclusive try at
the directory's lock behind that read: such a try would exclude only an opener of another version or one
through a replaced lock file, which the rule of one client of one version and the namespace rule shut out.
The opening lock also closes the race of concurrent openers of a refused file: one opener at a time checks
the file under the directory's exclusive lock, so no opener's connection makes or rebuilds the log's index.

Where `spool.lock` is absent, as in a directory that an earlier version made, is no regular file (a link
among them) or cannot be opened, for any error of the kind's read or of the open, `open` works under the
directory's exclusive lock alone, one handle at a time. The handle keeps that lock exclusive until it closes,
a closure on failure included, since the lock's descriptor lives with the connection. On this course the
adopting function runs its sync and does not turn the lock to shared, whose turn from exclusive is not
atomic; it learns this from a flag of a private body under it. A second opener, whether or not it can open
`spool.lock`, is refused at the step of the directory's lock once its busy timeout has passed. `open` makes
no `spool.lock` and changes no entry at that name. A copy of a spool directory carries `spool.lock` or a new
empty file of that name. A spool file that another program moved to a rollback journal keeps the answers it
had: the opening lock changes no check of the file, and the journal-mode check waits with the record store's
further rules (D13 keeps its answer).

This replaces the third paragraph of
`docs/decisions/67-a-join-waits-for-the-exclusive-lock-where-its-log-is-absent.md`, on the comparison of a
log's identity and its limit, together with the sentences of its second paragraph that compare the identity
after the first read; the sentences of `docs/decisions/67-the-spool-directory-s-own-lock-admits-a-handle.md`
on a lock of the spool's own that validated handles would hold, with "One race stays" and the race it names;
and the sentence of `docs/decisions/67-a-failed-directory-sync-takes-away-the-empty-log-that-open-m.md` on
another opener's connection that shares the log at a close, since no second opener stands inside `open`
while the first one's connection closes.

The case `a_second_opener_is_held_while_a_log_s_maker_finishes_its_open` drops the live handle inside a
joiner's connect and puts a parked hard link to its log back at the log's name, so the name stands again on
the same inode. A second opener started inside the joiner's first read waits at the opening lock and answers
`Failed` at "hold the live spool" with code 0, and a second descriptor's try of the opening lock inside the
joiner's sync is refused. On the parent the second opener appended. The case
`a_directory_without_a_usable_opening_lock_opens_one_handle_at_a_time` holds the rule for a directory without
a usable `spool.lock` with the file removed by name and with a link at the name, and in the other direction.
The umask case asserts the file's mode, and the case on openers of a refused file compares the log's index.
The cases show the order of the calls and the files' names; they are no evidence of a power loss, and no case
observes a `spool.lock` that cannot be opened, two processes at the opening lock, one busy timeout from one
start for both waits, the release of the directory's lock by a handle that fails on the course of a directory
without a usable `spool.lock`, or one handle at a time where a directory stands at the lock file's name. The two
existing cases that start a second opener inside another `open` now stop that opener at the opening lock, so no
case observes any longer that a first opener holds the directory's lock exclusively through its sync, which
`docs/decisions/67-a-failed-directory-sync-takes-away-the-empty-log-that-open-m.md` credits to
`a_second_opener_gets_no_handle_on_the_log_of_a_first_open_whose_sync_fails`; a reader reads that hold from the
code. The case that `docs/decisions/67-a-join-waits-for-the-exclusive-lock-where-its-log-is-absent.md` names
`a_joiner_whose_live_handle_leaves_before_its_first_read_syncs_under_the_exclusive_lock` is now
`a_joiner_whose_live_handle_leaves_before_its_first_read_syncs_under_the_opening_lock`, and its joiner syncs
under the shared directory lock and the opening lock.
