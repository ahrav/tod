# A refusal closes without the checkpoint from the first check
Area: SQLite record store

This entry changes "A refused store keeps its files as they were", by the campaign lead's ruling of 2026-12-10 on
the third closing round of pull request 45 (its findings C1, C10 and C5), and by the lead's second ruling of that
day, on the conflict that the second paragraph states.

`open` and `from_connection` turn the connection's close checkpoint off before their first check, on every path,
and an admitted handle takes back the setting that the connection had before the call (on, for `open`'s own
connection). `create` opens its connection the same way and its handle turns the setting back on; a failed
`create` closes without the checkpoint and leaves what it made in place, the engine's log and index among it;
before this change such a close ran the checkpoint. The adapter reads the log no more to choose this setting.
The earlier entry read the log's metadata once, before the first read: a
peer that committed to the log after that read and closed left the refused connection as the last one on the
store, and that connection's close checkpoint folded the peer's frames into the main file and wrote zeros past a
cut. A refused handle or connection now closes without the checkpoint, so the main file keeps its bytes and the
log keeps every frame it holds, a peer's frames committed during the checks among them; the cache spill of a
refused pending step stands outside this, as in the entry this one changes. A test lets a peer commit
and close while `from_connection` reads the page size of a store cut inside its last page, and compares the main
file and the log after the refused connection closed with the bytes the peer left; at the commit before this
change it fails, with the cut padded from 110,591 to 110,592 bytes.

Where the log reads absent or empty as the refusal returns, the refused connection takes back the setting it had
before the call, so its close removes the empty log and index that its first read opened, and a store closed
cleanly keeps its directory's names, lengths and bytes through a refusal, as the acceptance case
`refuses_malformed` of issue 36 asserts for every fixture. That read is one `lstat` just before the connection
closes, with no statement between them; frames that a peer commits and leaves between that read and the close are
folded. The engine removes an empty log only through its close checkpoint, so a close that runs no checkpoint at
all leaves an empty log and a 32 KiB index beside every refused store in write-ahead-log mode, which the
acceptance case refuses on its first such fixture. The first ruling said that a refusal never checkpoints; the
second keeps the acceptance case with this form, and the lead records the window as a named limit of the pull
request.

A refusal of `from_connection` inside a transaction or with an active statement closes without the checkpoint
whatever the rollback did, where the earlier entry left the case of a rollback that took effect to the first
read's sample. The tests that pin the close policy now make the refused connection the last one on the store: the
leaked-backup tests keep the log through their writer's own setting and open no peer (C10), the active-statement
unit test turns the setting back on before each case, and the refusal tests that lacked it compare the files after
the close (C5): the cut inside a page beside a junk log and beside a committed log, the moved name with its moved
file, and the cold and the warm refusal of a schema cached in repair mode. The test of a refusal before `FULL` is
verified now finds the directory as it was, where it found the empty log and index.
