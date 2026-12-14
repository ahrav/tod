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

The way out keeps the stored bytes, and each of its steps runs while no handle is open and no process retries
`open`. Where it is unknown whose file the linked inode is, its bytes are first copied to a new file outside the
spool's directory, so neither removal below loses them. Where it is the spool's own log or index, which a copy of
the directory by hard links gives, the way that is safe at every point removes the names outside the spool's
directory, every name of the copy, which changes no byte of the spool. Where another file is linked at the log's or
the index's name, removing that name in the spool's directory leaves the file whole at its own name; where that
link replaced the spool's own log, the frames that log held went with the replaced name, and the spool opens as of
`spool.db`. Where a name of the copy must stay, the spool directory's handle is opened first; the spool's own log
or index, the one beside `spool.db` since its last commit, is copied under a new name in the spool's directory at
mode 0600, read back against it and synced, and renamed over the engine file's name, and that handle is synced. The
second name keeps the original bytes through every step, and on any failure the spool stays unopened. `open` admits
an absent log as an empty one and a log of one link of any length, and reads the spool as of the last whole commit
in it, so a log put in place in another order can lose acknowledged deliveries; the promise below holds on storage
that keeps a synced file and a synced directory. A log or `spool.db` that an outside write truncated, or that a
replaced log left part-way through a checkpoint, is a damaged spool and stays outside this way out: the engine's
tools can make it open again, and a delivery that only the cut bytes held stays lost.

A copy of the directory by hard links also shares `spool.db` with the spool, and no way out above makes it a
second spool: the engine ties a log to its main file by name alone, so an `open` of the copy can pair the copy's
older log with the spool's newer main file and checkpoint older pages into it. The copy is not opened: every name
of it is removed, `spool.db`'s included, or an independent copy of `spool.db` and its log is made from one state
while no handle is open. The next `open` of the original spool then reads every delivery the spool acknowledged.
