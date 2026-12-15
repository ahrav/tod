# The child-process runner sends its kill ahead of the first status wait
Area: Ports

This entry states the order of the kill and the status wait in the end sequence of
`83-the-child-process-runner-s-threads-and-its-end-sequence.md`, which names it. Before it, an end attempt read
the child's status at each pace of the grace, and the reaper sent an owed kill behind a status read.

The rule. The adapter makes no status wait of a child while a kill of that child is owed or may still be needed,
but behind a status read that reports the child's exit. A status wait is a wait of std's `Child`; a status read
is the call of `src/status.rs`, one `waitid` that leaves the child waitable, which
`83-the-child-process-runner-reads-a-child-s-state-by-one-waitid.md` records.
std keeps the first status that a wait of a `Child` returns: every later wait returns that status, and
`Child::kill` then sends no signal. A child that made the adapter its tracer (`PTRACE_TRACEME`) and stopped is
reported by the adapter's wait as stopped, with no `WUNTRACED`, so a wait ahead of the kill left such a child
with a handle that could neither kill nor collect it.

The order. Inside the grace an end attempt makes a status read at a pace of 1 ms and waits for the child's
status only once a read reports the child's exit. The wait of a child whose exit the system has reported
returns that exit and no stop. A traced child's stop reads as another report than an exit, and a leader that
ended while a thread of its process runs on reads as running, so the attempt paces on to the grace's end in both
states. A read that finds no child of the host under the id (`ECHILD`) counts as collected and sends no
kill, so a process id that the system reaped and gave to another process receives no signal; a unit case
collects a shell by its own wait and holds that `end`, with the kill owed, then answers reaped with no kill
sent. At the grace's end
the attempt sends the kill and only then goes on with the status reads, at the pace of 1 ms until its deadline,
and waits for the status behind the read of the exit. A read that fails inside the grace is no news, so the kill
still goes out at the grace's end; behind the kill the wait answers in the place of a read that failed. The
reaper thread sends the kill that a hand-over owes ahead of its first status read of that child. While the
system refuses that kill, the reaper sends it again at each pace and makes a status read behind each refusal:
a child that exits by itself behind a refused kill is collected and its run marked reaped while its state read
works, a child that runs on
keeps its entry and the owed kill, and no live child reaches std's status wait. Where the system refuses the read
as well as the kill, one `waitpid` call that returns at once and fills no status of std's `Child` collects a child
that has exited, in the reaper and in an end attempt alike, and the handle is dropped with the collection, as the
entry on the status read states. A kill that finds no
process under the child's id (`ESRCH`)
counts as sent: the status read behind it reports that no such child stands. Behind any other refused kill the
attempt makes one more status read, which collects a child that has exited as the reaper's read does, and a child
that runs on stays with the run as before.

Why a read of the child's state and not the end of the child's output. The reader thread returns at the run's end, so behind a
`stop` no thread sees the output end, and a reader that read on would hold its thread and its run for as long as
a descendant of the child holds the pipe. A child can close its output and run on inside its grace, so a kill at
the output's end would cut short the grace that `Launch::grace` states. The unit case
`end_kills_a_child_alone_where_the_grace_expires` holds that a child which exits inside the grace receives no
kill, and a kill at the output's end reaches every child. The status read tells an exited child from a stopped
one and leaves both waitable.

What `/proc` was. Before the status read, an attempt learned of the exit from the child's line in
`/proc/<pid>/stat`, a zombie or a process of another parent, and only where the link `/proc/self` named the
host's own id. That reading left with its limits. A traced child's line reads `Z` for a moment while a thread
other than its leader replaces its image, so one such read could open a status wait that kept the child's stop.
A `/proc` that could not judge the child, one that fails to read or one of another PID namespace, left a child
that exited by itself behind a refused kill uncollected, and a `/proc` of another namespace whose `self` link
names the host's number passed the check. The end sequence and the reaper read no `/proc` now; the crate's
cases still need it.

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

A stop status from a wait. No run of the measurement read one behind a kill, and a status wait now runs behind
a status read of the child's exit, so the system has the exit to report, or behind the kill where a status read
failed. Where a wait reports a
stop all the same, the process is dead by that read, and std keeps the stop, so the adapter
collects no exit of it. The attempt, or the reaper for an entry it holds, then gives the run a final result:
`Unavailable` with the detail "the killed child reported a stop: it is dead or dying, and its process entry
stays until the host exits". The entry leaves the reaper's list, the run stays unreaped, and every later `poll`
and `stop` reads that result with no new attempt. What is left is the process entry of that one child, a
zombie, until the host process exits and the system collects it. The runner port's
sentences on a late reap hold for every child whose wait reports its exit, which is every child of the
measurement.

A stop ahead of the kill. The measurement's third result shows this state under the old order: the stop
read first, `Child::kill` answering `Ok` with the peer still stopped. While the end sequence read `/proc` ahead
of the wait, a wait inside the grace could still read a stop: the review's seventh round showed the path of one
`Z` sample of a traced child that replaces its image, and the adapter kept a result of its own for it, a child
that stood unkilled and uncollected while the host lived. With the status read, a traced child's stop is a
report of its own and opens no status wait: std keeps no stop, the kill at the grace's end signals the child and
the wait behind the read of its exit collects it. The result of a stop read ahead of the kill and its detail
left the crate with the reads of `/proc`. `83-the-child-process-runner-reads-a-child-s-state-by-one-waitid.md`
replaces the sentence that closed this paragraph, "A status operation that keeps no stop would leave such a
child signalable, and std offers none".

The cases. `tests/child.rs` gains a peer that makes the adapter its tracer and replaces itself with a shell,
which the kernel stops at its start; the case waits for the state letter `t` in `/proc` and holds that `stop`
answers `Ok`, that the id is gone and that a poll reads `Ended(Stopped)`, then the same peer under a second
adapter value whose drop leaves no entry under the id. A third traced peer replaces its image only once it read
its input's end, so the replacement falls inside the stop's grace; the stop answers `Ok` and the id is gone. The
peer's foreign calls stand in the test support file, since std has no call for them: `ptrace`, and one call of
`libc::syscall` for the cases of the status read. This corrects one sentence of
the entry "The reservation test binary holds unsafe code of its own" in
`39-a-model-request-is-a-trace-entry-whose-payload-is-a-manifest.md`, "no other file of the workspace holds
`unsafe`": `crates/tod-runner-child/tests/support/peer.rs` is a second file of the workspace with `unsafe`,
compiled into the crate's six integration test binaries and so outside the library's `#![deny(unsafe_code)]`;
`83-the-child-process-runner-reads-a-child-s-state-by-one-waitid.md` lists the files that hold `unsafe` now.
Beside Linux with `/bin/sh` and `/proc`, which every case of the crate needs, the traced legs need a system
that grants the peer `PTRACE_TRACEME`; Yama's `ptrace_scope` at 2 or 3, a seccomp filter or an outer tracer
refuses it. A refused peer exits, and the wait for the tracing stop then fails the case with a message that
names the requirement: at once where the peer's entry is gone, and only at 201 reads in a row at the pace of
1 ms where the entry reads `Z`, or where its `stat` file holds an `X` line or fails to read while the entry
stands. A traced peer shows each of these reads for a moment while it replaces its image, and a read of any
other state starts the count again. A leg of `tests/child.rs` holds that message and the 200 paces with a peer
that exits ahead of any stop, and a unit case feeds the wait an `X` line and two failed reads with the entry
standing.
Two unit cases hold the
pieces: a wait status built with `ExitStatusExt::from_raw` for a stop (`0x137f`, `0x057f`) or a continue
(`0xffff`) classifies as stopped, and an exit code or a terminating signal as collected; and a stop status
given to the reaper's entry of a killed child takes the entry out and leaves the final result, which a later
`poll` and `stop` read. No case drives a stop status out of a real wait, since the kernel of the
measurement gave none behind a kill and the wait now runs behind a read of the exit or behind the kill. Behind a
kill that the system refuses and a read that fails, the collecting wait runs in its place, where a traced child's
stop reads as running; the status case
`the_collecting_wait_takes_a_traced_stop_and_leaves_the_process_signalable` takes such a stop out of that wait
over a real child.

The cases of a stop from the wait and of the refused kill. Eight unit cases hold them. A stop status given to an
end attempt inside its grace, through a `cfg(test)` flag of the status read that first collects the exited
shell, ends the attempt with no kill sent and none counted and leaves the final result of a stop, in a run that
counts no kill and in a run that counts one; a later `poll` and `stop` read it with no new attempt, and no
process stands under the shell's id.
A stop status given to a reaper's entry that still owes its kill leaves the same result,
and the case's own kill then ends the child. With a `cfg(test)` refusal of the reaper's kill of one child, that
child runs on behind two refused kills, exits by itself once the run it watches is gone, and leaves `/proc`,
zombies counted, with no port call; the reaper collected the code of the child's own exit, and a poll then reads
`Ended(Stopped)`. A second reaper case,
`an_exited_child_is_collected_while_its_kill_and_its_state_read_are_both_refused`, refuses the kill and fails the
read of the child's state together, both
through `cfg(test)` sets of process ids, for a shell that exited at its input's end and was handed over with its
kill owed. The first pass of the reaper's collection that the case makes itself collects the shell by the
collecting wait: the kill stays unsent, the id leaves the process table, and behind the lifted refusal the id
stays gone, the collected code is 0, a poll reads `Ended(Stopped)` and no signal has gone out. Until this change
the case required a zombie through 200 such passes and through 200 paces of a reaper thread. A second entry,
handed over the same way, sees the refusal of its kill lifted ahead of its first pass: the kill goes out and the
wait behind it collects the shell's code 0 while the read still fails, the id leaves the process table and a poll
reads `Ended(Stopped)`. A reaper thread collects a third such shell while both refusals stand, with no port
call. `a_child_that_exits_under_both_refusals_is_collected_with_no_port_call` hands the reaper thread a child
that runs on: it stands through two refused kills, exits by itself once the run it watches is gone and leaves
the process table with no port call; the reaper collected its own code, a poll reads `Ended(Stopped)`, and a
later `stop` and `poll` behind the lifted refusal send no signal to its id. Three cases drive a refused kill
through port calls:
`a_stop_collects_a_child_that_exited_where_the_system_refuses_its_kill_and_its_state_read`, where a shell exits
at its input's end while the attempt's clock stands inside its grace and the `stop` then answers `Ok` behind one
refused kill, with the id gone, the shell's code 0 taken by the collecting wait, one end attempt and no signal
through a later `stop` and `poll` behind the lifted refusal, and where a child that runs on under both refusals
stays with its run through a `stop` and a `poll` that answer `Unavailable` until the lifted refusal lets the kill
out;
`a_refused_kill_leaves_the_child_with_its_run_until_a_later_call_ends_it`, where `stop`, `poll` and both
`answer` calls name the system's error number while the kill is refused and a later call ends the child, and
`a_caller_behind_a_refused_kill_returns_the_attempts_own_error_with_it`. A table case holds that a wait status
is an exit by its code or its terminating signal alone. The cases of the status read and of the collecting wait
over four
real children stand in `tests/status.rs`, and the entry on the status read states the two unit cases of a read
that fails every time.
No case drives a kill that the system itself refuses.
