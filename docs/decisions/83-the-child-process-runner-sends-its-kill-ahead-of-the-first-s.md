# The child-process runner sends its kill ahead of the first status wait
Area: Ports

This entry states the order of the kill and the status wait in the end sequence of
`83-the-child-process-runner-s-threads-and-its-end-sequence.md`, which names it. Before it, an end attempt read
the child's status at each pace of the grace, and the reaper sent an owed kill behind a status read.

The rule. The adapter makes no status wait of a child while a kill of that child is owed or may still be needed.
std keeps the first status that a wait of a `Child` returns: every later wait returns that status, and
`Child::kill` then sends no signal. A child that made the adapter its tracer (`PTRACE_TRACEME`) and stopped is
reported by the adapter's wait as stopped, with no `WUNTRACED`, so a wait ahead of the kill left such a child
with a handle that could neither kill nor collect it.

The order. Inside the grace an end attempt reads `/proc/<pid>/stat` at a pace of 1 ms and waits for the child's
status only once that line names a zombie or a process whose parent is another process than the host. A zombie
reports its exit and no stop; a zombie whose other threads run on reads as running until the grace's end. The
wait on a process of another parent reports that no such child stands, which counts as collected and sends no
kill, so a process id that the system reaped and gave to another process receives no signal. At the grace's end
the attempt sends the kill and only then waits for the status, at the pace of 1 ms until its deadline. The
reaper thread sends the kill that a hand-over owes ahead of its first status read of that child, and reads no
status of it while the system refuses the kill. A kill that finds no process under the child's id (`ESRCH`)
counts as sent: the status wait behind it reports that no such child stands. Any other refused kill ends the
attempt with no status wait, and the child stays with the run as before.

Why `/proc` and not the end of the child's output. The reader thread returns at the run's end, so behind a
`stop` no thread sees the output end, and a reader that read on would hold its thread and its run for as long as
a descendant of the child holds the pipe. A child can close its output and run on inside its grace, so a kill at
the output's end would cut short the grace that `Launch::grace` states. The unit case
`end_kills_a_child_alone_where_the_grace_expires` holds that a child which exits inside the grace receives no
kill, and a kill at the output's end reaches every child. The state letter in `/proc` tells an exited child from
a stopped one without a wait, and std reads it with no unsafe code and no new crate.

The limit of `/proc`. An entry that fails to read counts as a live child. On a host with no `/proc` an attempt
therefore learns of no exit inside the grace: it runs for its whole grace, sends the kill and collects, inside
the same bound. The crate's cases need `/proc` already.

The measurement behind the order, on the aarch64 host (Linux 6.18, glibc 2.34, rustc 1.100.1), with a peer
started as `python3 -c` that calls `ptrace(PTRACE_TRACEME)` through `ctypes` and sends itself `SIGSTOP`:

- Under the adapter as it stood, 10 runs of 10 (5 with `stop`, a poll, a second `stop` and the drop, 5 with the
  drop alone): `stop` answered `Unavailable` with "the child could not be ended", and the peer stood in its
  tracing stop behind every call and 500 ms behind the drop. Behind the host's exit each peer ran on under a new
  parent.
- With `Child::kill` ahead of every status wait, 600 runs of 600: the wait returned the termination by signal 9
  (raw status `0x0009`) and `/proc` held no entry under the id. In 200 of them the peer stood in its stop at the
  kill, the wait directly behind the kill read the child as running, and the next wait, 1 ms later, collected it.
  In 400 the kill came at a delay swept from 0 to 50 ms behind the start (288 with the peer already stopped) and
  a blocking wait followed. No wait returned a stop status.
- With the status polled at 1 ms through a grace of 200 ms, as the end sequence did, 50 runs of 50: the first
  status was the stop (raw `0x137f`, no exit code, no terminating signal). `Child::kill` then answered `Ok` and
  the peer stood on; behind a kill from a shell the entry stayed a zombie behind every wait std offers, each of
  which returned the kept stop, until the host's exit.

The measurement ran once, on one host and one kernel; it shows no other kernel's order of a kill and a stop
report.

A stop status behind a sent kill. No run of the measurement read one. Where a wait behind the kill reports a
stop all the same, the kill is out, so the process is dead or dying, and std keeps the stop, so the adapter
collects no exit of it. The attempt, or the reaper for an entry it holds, then gives the run a final result:
`Unavailable` with the detail "the killed child reported a stop: it is dead or dying, and its process entry
stays until the host exits". The entry leaves the reaper's list, the run stays unreaped, and every later `poll`
and `stop` reads that result with no new attempt. What is left is the process entry of that one child, a zombie
once the kill takes effect, until the host process exits and the system collects it. The runner port's
sentences on a late reap hold for every child whose wait reports its exit, which is every child of the
measurement.

The cases. `tests/child.rs` gains a peer that makes the adapter its tracer and replaces itself with a shell,
which the kernel stops at its start; the case waits for the state letter `t` in `/proc` and holds that `stop`
answers `Ok`, that the id is gone and that a poll reads `Ended(Stopped)`, then the same peer under a second
adapter value whose drop leaves no entry under the id. The peer's one foreign call, `ptrace`, stands in the
test support file, since std has no call for it and `src/` forbids unsafe code. Three unit cases hold the
pieces: a wait status built with `ExitStatusExt::from_raw` for a stop (`0x137f`, `0x057f`) or a continue
(`0xffff`) classifies as stopped, and an exit code or a terminating signal as collected; a `stat` line shows an
exit by the state `Z` or by another parent, with a command name that holds a parenthesis; and a stop status
given to the reaper's entry of a killed child takes the entry out and leaves the final result, which a later
`poll` and `stop` read. No case drives a stop status out of a real wait behind a kill, since the kernel of the
measurement gave none.
