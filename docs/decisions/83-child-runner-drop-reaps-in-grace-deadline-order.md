# Child runner drop reaps in grace deadline order
Area: Ports

This specifies the reap order for drop in `83-the-child-process-runner-s-threads-and-its-end-sequence.md`.
Dropping a `ChildRunner` closes each run and records its deadline relative to the start of the drop.
Only children that still need reaping enter the deadline list. The runner visits the earliest deadline
first and passes the remaining grace to each reap. This keeps a child with a short grace from waiting
out another child's longer grace because its correlation id sorts later. The list exists only during
drop; live port calls use the run map as before.

For the drop test, this replaces the launch grace and pipe rules in
`83-the-child-process-runner-s-cases-and-their-test-peer.md`. The peer still writes requests to descriptor 3.
`tests/drop.rs` starts a child that ignores EOF and has zero grace. A second child with a lower id
and a longer grace writes a byte sequence to a pipe after EOF and after the first child's pid is gone.
The parent checks those bytes after dropping the runner. Reaping by id kills the observer first and
leaves the pipe empty.
