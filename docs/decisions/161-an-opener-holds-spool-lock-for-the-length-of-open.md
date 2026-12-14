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
the kind and the link count of `spool.lock` with no link followed and, where it is a regular file with no
second hard link, opens it. It takes that file's exclusive `flock` lock before its first try at the
directory's lock and holds it until it returns.
One busy timeout from one start, taken before the first try at the opening lock, bounds the waits at both
locks. A retry sleeps for the smaller of the retry interval and the remaining time. The opener checks the
clock after a successful lock call too: if it was descheduled during acquisition and observes the lock at or
after the deadline, it drops the lock and returns the refusal. At the opening lock that refusal is `Failed` at "hold the
live spool" with code 0, and a lock call that fails with a system error answers that step with the system's
code. The adopting function keeps its own start for its turn to the shared lock, and each statement of the
kept connection has the engine's timeout, so the whole of `open` has no single bound. `open` reads no length,
content or mode bit of the file, and a handle keeps no descriptor of it. Both locks are `flock` locks on
files that the engine never locks: the directory, and a lock file whose one name is `spool.lock`, which the
link count shows before the file opens. The order is the opening lock, then the directory's lock; `create`
and a handle's calls never try the opening lock. On a failed return the connection closes first, then the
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

Where `spool.lock` is absent, as in a directory that an earlier version made, is no regular file (a symbolic
link among them), is a regular file with more than one hard link, or cannot be opened, for any error of the
kind's read or of the open, `open` works under the directory's exclusive lock alone, one handle at a time.
The handle keeps that lock exclusive until it closes,
a closure on failure included, since the lock's descriptor lives with the connection. On this course the
adopting function runs its sync and does not turn the lock to shared, whose turn from exclusive is not
atomic; it learns this from a flag of a private body under it. A second opener, whether or not it can open
`spool.lock`, is refused at the step of the directory's lock once its busy timeout has passed. `open` makes
no `spool.lock` and changes no entry at that name. A copy of a spool directory carries `spool.lock` or a new
empty file of that name. A spool file that another program moved to a rollback journal keeps the answers it
had: the opening lock changes no check of the file, and the journal-mode check waits with the record store's
further rules (D13 keeps its answer).

A lock file with more than one hard link is unusable because of what its second name can be. The engine holds
its locks on `spool.db` and on the log's index as record locks, which belong to the process and the file: when
the process closes any descriptor of that file, every record lock it holds there ends. A `spool.lock` that is
a second name of `spool.db` or of the index would make the opening lock's descriptor a descriptor of an engine
file, and its close at `open`'s return would end the locks of the kept connection and of every other handle of
the process on that file. A closing connection of another process could then take the main file's exclusive
lock, which the engine reads as the sign of the last connection, and remove a log that a live handle still
writes. So `open` reads the link count by name, with the kind, and opens no lock file that has a second link;
a descriptor opened first and rejected by its count would end the same locks at its close. The rule is the
count and not the identity of the second name, so a lock file with a spare name of its own is unusable too. A
copy of a spool directory made of hard links leaves `spool.lock` with two links, and each of the two
directories then admits one handle at a time until a new empty file replaces its `spool.lock`. The
specification's row of what this ticket newly refuses or narrows (C4) gains one sentence for it, on the
decision panel's hold of the declined finding C2 of the first review round, where two seats of three named
this change: a lock file with more than one hard link is treated as unusable, and no acknowledged delivery
becomes unreadable by it, since the fallback opens the spool. The count is read once, before the open: a
second name made between that read and the open, and a file reached through another mount, stay under the
namespace rule.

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
The case
`a_lock_file_with_a_second_hard_link_admits_one_handle_and_the_engine_keeps_its_lock_on_the_main_file` puts a
second name of `spool.db` at the lock file's name while no handle is open, and reads the record locks that the
process's own descriptors on `spool.db` hold, from the lock lines of `/proc/self/fdinfo`. A first form of the
case read the system's lock table, `/proc/locks`, and failed in 20 of 40 workspace test runs that ran eight at
a time: the table's listing showed a line twice or missed it while other processes' locks changed it. The
handle that `open` returns holds the lock that a handle under a lock file of one link holds, behind `open`'s
return and behind a second `open` of the same process, which is refused at the directory's lock. That handle
holds the directory's lock exclusively and reads the delivery an earlier handle accepted, and its close leaves
every entry of the directory and every byte of the main file as they were; a later handle appends, reads and
acknowledges. A last row gives a lock
file on an inode of its own a spare name, and its handle holds the directory's lock exclusively too. On the
code before this rule the case fails at its first comparison: the process holds no record lock on `spool.db`
behind `open`'s return. On a form that opens the file and reads the count of the opened descriptor it fails
behind the refused second `open`, whose rejected descriptor ends the first handle's lock. The case observes
one process on Linux: it shows no second process at the main file, no second name of the index, and no second
name made between the count's read and the open.
`a_first_open_keeps_the_directory_exclusive_through_its_sync_and_shares_it_at_its_return` tries the shared
directory lock from a second descriptor during the sync and after `open` returns. Only the second try succeeds.
`a_handle_that_fails_without_a_usable_opening_lock_releases_the_directory` takes the exclusive lock after a
call detects damage, while the failed handle still exists. The directory-at-`spool.lock` row of
`a_directory_without_a_usable_opening_lock_opens_one_handle_at_a_time` checks that a second `open` is refused
until the first handle closes. These cases exercise calls on a running system. They do not simulate power loss,
a regular `spool.lock` that cannot be opened, or contention between processes at the opening lock.
The case that `docs/decisions/67-a-join-waits-for-the-exclusive-lock-where-its-log-is-absent.md` names
`a_joiner_whose_live_handle_leaves_before_its_first_read_syncs_under_the_exclusive_lock` is now
`a_joiner_whose_live_handle_leaves_before_its_first_read_syncs_under_the_opening_lock`, and its joiner syncs
under the shared directory lock and the opening lock.
