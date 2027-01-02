# The spool's `open` refuses a log or an index with a second hard link
Area: Intake spool

This adds one entry to the admission list of `67-what-the-spool-defends.md`: beside a log that is no regular
file, `open` refuses a log or a log's index that is a regular file with more than one hard link. The private
function that reads the spool's entries by name runs first in `open`, ahead of every connection; again before the
connection that checks the file under the directory's lock opens; and again once the connection that the handle
keeps has opened, before that connection's first read. It reads the log's metadata as before and refuses a
linked log with the answer of a log that is no regular file. It gains one read of the index's metadata, with no
link followed, and refuses a linked index with the same answer; a failed read of the index's metadata answers as a
failed read of the log's does, and an index of another kind stays the engine's to judge. Any entry at the
journal's name is refused at "find the spool file without a rollback journal", whatever its link count, as
before. The engine writes the log and the index through their names, and the first connection to a quiescent
spool truncates the index, so a second link at either name would hand a file outside the spool's directory to the
engine. The refused call changes no file. A read that races the engine's unlink of the log or the index at
another connection's last close reports 0 links, and both checks admit that count: a check that admitted exactly
one link refused a healthy spool 24 times in 37,353 opens of four threads that opened and dropped one spool.

Both refusals answer `Failed` at "find the spool's log as a regular file" with code 0, the spool's answer for a
log that is no regular file. The step's text names the log; the index is the log's index, and the step covers
both. No step text is added, since a caller acts on a linked log, a linked index and an irregular log in one way:
the spool stays unopened and the directory is put right by hand.

Neither the spool nor the engine makes a second link of the log or the index, so a spool that only this binary's
processes wrote meets no refusal. A second name arises where a file outside the spool's directory is linked at
the log's or the index's name, or where the spool's directory is copied by hard links while a log or an index
stands (a handle is open, or a killed process left them). `open` refuses the spool while the name of its log or
index has a second link, and the refusal ends once each such name is gone or has one link, which the next `open`
reads. The last handle's close can end it, since the close checkpoint and the engine's unlinks remove the spool's
own log and index: a failed checkpoint keeps both, and a failed unlink keeps its file.

The way out runs while no handle is open and no process retries `open`, and the spool stays unopened until it is
done. Before any name is removed or replaced, every name of the linked inode is found by its inode number, its
bytes are copied into a directory only the owner can enter, to a file created with mode 0600 and set to that mode
before its first byte, the copy is read back, synced and its directory synced, and each directory made for the
copy has its entry synced in its parent, up to a directory that stood before; the copy is kept until the spool
has opened with its own log verified at the log's name, or with no log where its `spool.db` holds every commit.

If a link displaced a log, preserve `spool.db` and every candidate log before changing any name. A later log
can contain only uncommitted frames while the displaced log still holds acknowledged deliveries. Keep the spool closed
unless there is evidence that `spool.db` alone, or `spool.db` together with one identified log, contains every acknowledged
commit. Write order and a successful open do not establish this. Restore the verified log, if needed, before
removing any other name of it. Each preserved `spool.db` and candidate log is copied as the linked inode is copied
above; a verified log is put back at the log's name as a lone second name is below (the spool directory's handle
opened first, a copy under a new name at mode 0600, read back and synced, renamed over the log's name, the handle
synced) before any other name of it is removed; a failed copy, read-back or sync makes no further change, keeps
every copy and keeps the spool closed, and where it follows the rename the log's name is read again before any
open. If recovery requires two logs, or the linked inode's owner is unknown, keep the spool closed and retain the
copies.

Where the linked inode is the spool's own log or index, as a copy of the directory by hard links gives, every name
of the copy is removed. Remove a foreign file's link only if the name still refers to that file, no spool handle
wrote through it, and recovery requires no log at that name. Each
directory that lost a name is synced, and a failed removal or sync keeps the spool unopened. Where a lone second
name of the spool's own log or index must stay, the spool directory's handle is opened first, the spool's own log
or index is copied under a new name in the spool's directory at mode 0600, read back and synced, and renamed over
the engine file's name, and that handle is synced. `open` admits an absent log as an empty one and reads a short
log as of the last whole commit in it, so a log put in place in another order, or a log of another main file, can
lose acknowledged deliveries; a log or `spool.db` that an outside write cut is damaged in the same way. Each step
holds on storage that keeps a synced file and a synced directory.

A copy of the directory by hard links also shares `spool.db` with the spool, and no way out above makes it a second
spool: the engine ties a log to its main file by name alone, so an `open` of the copy can pair the copy's older log
with the spool's newer main file and checkpoint older pages into it. The copy is not opened, and every name of it
is removed, `spool.db`'s included. An independent copy is made from the original spool alone, its `spool.db` and
its own log read while no handle is open, and the copy's older log goes with no main file; an original with no log
gives a copy with no log. The next `open` of the original spool reads every delivery the spool acknowledged where
its own log stands at the log's name and no log of it was replaced, or where its `spool.db` holds every
acknowledged commit.
