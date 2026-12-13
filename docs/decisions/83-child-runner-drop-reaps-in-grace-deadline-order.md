# Child runner drop ends its runs side by side
Area: Ports

This specifies how the drop in `83-the-child-process-runner-s-threads-and-its-end-sequence.md` ends its runs.
Dropping a `ChildRunner` closes each run and counts each run's grace and deadline from the start of the drop.
Only runs whose child still needs reaping enter the drop's list, and each of them ends on a scoped thread of its
own. One run's late reap then holds back no other run's kill: each kill comes at its own grace's end, and the
drop returns inside one end bound. Where a run's thread fails to start, that run is ended on the dropping thread
before the loop starts the next run's thread. A run behind it is then killed at most one end bound late: at
once when the loop reaches it where its own grace's end has passed by then, and at its own grace's end, counted
from the drop's start, where it has not. Its deadline still counts from the drop's
start, so a child that stands there goes to the reaper thread with the kill it is owed, and no child is lost. No
case drives a failed start of a drop thread. Behind its
attempt each run hands a child it still holds to the adapter's reaper thread, with the kill where the run counts
none. The list exists only during drop; live port calls use the run map as before. The unit case
`the_drop_kills_each_run_at_its_own_grace_end` holds this by the adapter's recorded instants: a first run with
no grace whose kill counts as sent and whose child exits once the second run's child is gone, and a second run
with a grace of 200 ms, whose kill must come at its own grace's end and ahead of the first run's attempt's end.

For the drop test, this replaces the launch grace and pipe rules in
`83-the-child-process-runner-s-cases-and-their-test-peer.md`. The peer still writes requests to descriptor 3.
`tests/drop.rs` starts a child that ignores EOF and has zero grace. A second child with a lower id
and a longer grace writes a byte sequence to a pipe after EOF and after the first child's pid is gone.
The parent checks those bytes after dropping the runner. Reaping by id kills the observer first and
leaves the pipe empty.
