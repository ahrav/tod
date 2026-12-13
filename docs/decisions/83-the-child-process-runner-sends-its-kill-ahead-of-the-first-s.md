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
status only once that line names a zombie or a process whose parent is another process than the host, and only
where the link `/proc/self` names the host's own id. A zombie
reports its exit and no stop; a zombie whose other threads run on reads as running until the grace's end. The
wait on a process of another parent reports that no such child stands, which counts as collected and sends no
kill, so a process id that the system reaped and gave to another process receives no signal. At the grace's end
the attempt sends the kill and only then waits for the status, at the pace of 1 ms until its deadline. The
reaper thread sends the kill that a hand-over owes ahead of its first status read of that child. While the
system refuses that kill, the reaper sends it again at each pace and reads the child's status only once the
same reading of `/proc` shows the child's exit: a child that exits by itself behind a refused kill is collected
and its run marked reaped, and no live child with a kill owed reaches a status wait. A kill that finds no
process under the child's id (`ESRCH`)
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
the same bound. The crate's cases need `/proc` already. A `/proc` of another PID namespace names other processes
under the ids of the host's children, and the line of such a process, which has a parent of its own, would read
as the exit of a live child. The reading therefore counts only where the link `/proc/self` names the id that
the host reads of itself; under any other `/proc` an attempt runs as on a host with none, and the reaper reads
no status of a child whose kill the system refuses. A `/proc` of another namespace whose `self` link names the
same number as the host's own id passes this check, and no case reaches it.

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

A stop status ahead of the kill. The measurement's third result shows this state under the old order: the stop
read first, `Child::kill` answering `Ok` with the peer still stopped. With the order above and the check of
`/proc/self`, no known path of the end sequence reads one. Where a status wait inside the grace, or the
reaper's read behind a refused kill, reports a stop
all the same, std keeps it: `Child::kill` sends that child no signal from then on, and no wait of that
`Child` returns its exit. The attempt ends there with no kill sent and none counted, and the run takes a final
result of its own: `Unavailable` with the detail "a stop of the child was read ahead of the kill: the standard
library signals that child no more, so it stands unkilled and uncollected". Every later `poll` and `stop` reads
that result with no new attempt. This is a limit of the adapter: that child stands in its stop while the host
lives, as the peers of the measurement's first result did, and the crate reaches for no process call outside
std's `Child` to signal or collect it, since `src/` holds no unsafe code and the crate no dependency beside
`tod-core` and `postcard`. A status operation that keeps no stop would leave such a child signalable, and std
offers none.

The cases. `tests/child.rs` gains a peer that makes the adapter its tracer and replaces itself with a shell,
which the kernel stops at its start; the case waits for the state letter `t` in `/proc` and holds that `stop`
answers `Ok`, that the id is gone and that a poll reads `Ended(Stopped)`, then the same peer under a second
adapter value whose drop leaves no entry under the id. The peer's one foreign call, `ptrace`, stands in the
test support file, since std has no call for it and `src/` forbids unsafe code. This corrects one sentence of
the entry "The reservation test binary holds unsafe code of its own" in
`39-a-model-request-is-a-trace-entry-whose-payload-is-a-manifest.md`, "no other file of the workspace holds
`unsafe`": `crates/tod-runner-child/tests/support/peer.rs` is a second file of the workspace with `unsafe`, the
declaration of `ptrace` and its one call, compiled into the crate's five integration test binaries and so
outside the library's `#![forbid(unsafe_code)]`, which covers every line of `src/`.
Beside Linux with `/bin/sh` and `/proc`, which every case of the crate needs, the two traced legs need a system
that grants the peer `PTRACE_TRACEME`; Yama's `ptrace_scope` at 2 or 3, a seccomp filter or an outer tracer
refuses it. A refused peer exits, and the wait for the tracing stop then fails the case at once, where the
peer's entry reads `Z` or is gone, with a message that names the requirement; a leg of `tests/child.rs` holds
that message with a peer that exits ahead of any stop.
Three unit cases hold the
pieces: a wait status built with `ExitStatusExt::from_raw` for a stop (`0x137f`, `0x057f`) or a continue
(`0xffff`) classifies as stopped, and an exit code or a terminating signal as collected; a `stat` line shows an
exit by the state `Z` or by another parent, with a command name that holds a parenthesis; and a stop status
given to the reaper's entry of a killed child takes the entry out and leaves the final result, which a later
`poll` and `stop` read. No case drives a stop status out of a real wait behind a kill, since the kernel of the
measurement gave none.

The cases of the check on `/proc/self` and of the refused kill. Four unit cases hold them. A `stat` line of a
zombie or of another parent shows no exit where the target given for `/proc/self` names another id than the
host's, is no number or is absent. A stop status given to an end attempt inside its grace, through a `cfg(test)`
flag of the status read, ends the attempt with no kill sent and none counted and leaves the result of a stop
ahead of the kill, which a later `poll` and `stop` read with no new attempt; in a run that counts a kill of an
earlier attempt the same status leaves the result of a stop behind the kill.
A stop status given to a reaper's entry that still owes its kill leaves the result of a stop ahead of the kill,
and the case's own kill then ends the child. With a `cfg(test)` refusal of the reaper's kill of one child, that
child runs on behind two refused kills, exits by itself once the run it watches is gone, and leaves `/proc`,
zombies counted, with no port call; a poll then reads `Ended(Stopped)`.
No case drives a stop status out of a real wait ahead of a kill.
