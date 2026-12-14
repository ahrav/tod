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
processes wrote meets no refusal. A copy of a spool's directory by hard links, made while a log or an index
stands (a handle is open, or a killed process left them), gives each a second link, and `open` then refuses the
spool until the copy's names are removed or, where a handle is open, until the last handle's clean close, which
removes the spool's own log and index. The way out keeps the stored bytes: while no handle is open, remove the
other name, or put a copy of the linked file, which has one link, at the engine file's name. The next `open` then
reads every delivery the spool acknowledged.
