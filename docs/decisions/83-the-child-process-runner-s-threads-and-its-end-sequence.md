# The child-process runner's threads and its end sequence
Area: Ports

`ChildRunner::submit` makes the check of the id, the start of the child and the record of the id one critical
section under the lock of the launch, so overlapping submissions of one free id start one child and one of them
answers `New`. The map of accepted runs has a lock of its own, taken for a lookup or an insert alone, so
`poll`, `answer` and `stop` of an accepted run proceed while another submission starts its child. A recorded id answers `Duplicate`, whether its child lives or its run ended, and starts nothing.
A failed start answers an error of kind `Unavailable` and leaves the id free; the adapter answers no
`OutcomeUnknown`. The acceptance history is the adapter value's memory, so a new value knows no id.
`set_launch` replaces the launch that later starts use. A start clears the inherited environment, gives the
child the launch's program, arguments and pairs, its standard input and output as two pipes and its standard
error as the null device; the child keeps the host's working directory and process group and is told neither
the run's id nor the task. A bare program name goes through the system's search of its path: on glibc that
search runs through `execvp`, which starts `/bin/sh` on a found file whose format the kernel refuses, so a caller
passes an absolute path. The `exec` closes every host descriptor marked close-on-exec, which std sets on
each descriptor it opens; a descriptor that the host process inherited from its own parent without that mark
reaches the child, so the host closes or marks such descriptors before it starts runs. The adapter starts a
child through std's `Command` alone, so it has no step between fork and exec that could mark them itself; its
two `unsafe` blocks are the status read and the collecting wait of
`83-the-child-process-runner-reads-a-child-s-state-by-one-waitid.md`. A port error of the crate holds a named reason and, for a failed system call, the
system's error number, and no program path, argument, environment value or frame byte (decision 18 of issue
#72).

A live run has two threads. The reader owns the child's output, judges each frame and parks at most one whole
request; while one is parked it reads no further, so a request that the child wrote ahead waits in the pipe.
The writer owns the child's input and holds at most one reply. `poll` hands request n + 1 over only after reply
n was written whole, so `answer` always finds the writer free, and no port call waits on a thread or on the
child, but for the end sequence. End of stream between frames and a failed write end the run as `Exited`, a
wire fault and a reply that the adapter cannot encode or that passes the bound as `Broken`, and `stop` as
`Stopped`; the first cause stays.

The end sequence closes the child's input, waits until the child exits or the launch's grace passes (2 seconds
where none is set), kills the child if it lives and reaps it. Inside the grace it learns of the exit from a
read of the child's state that leaves the child waitable, and waits for the status of an
exited child alone; at the grace's end it sends the kill
ahead of the status wait, as `83-the-child-process-runner-sends-its-kill-ahead-of-the-first-s.md` states with
its measurement. It runs in the port call that first observes an
end, `poll` or an `answer` that finds the run ended, in `stop`, in the `answer` that refuses a reply, and for each
run when the adapter value drops, so every end leaves no process of the run unless the system refuses the
kill or a status wait, a status wait reports a stop, or the killed child outlasts the attempt's deadline, where
the reaper thread finishes
the reap. The `answer` that refuses a reply
records `Broken` under the same lock that judged its number, so a second answer under that number finds the run
ended. Where the first cause is `Stopped` and the writer has yet to take an accepted reply, the input stays open
for that one frame and the writer closes it behind the write; the grace's kill ends a write that a child does
not read. Every other end drops a reply the writer has yet to take. Where the writer is inside a write, the
input closes when the kill ends that write. The sequence waits on neither pipe thread: each thread returns once
the child's pipe ends or the run's end reaches it.

One end attempt takes at most 10,000 ms, `END_BOUND`, a third of the lease term `LEASE_TERM_MS` of the core and the
specification's working figure for a caller's step: the grace, then `REAP_BOUND`, 2,000 ms, for the kill and the
reap. A launch refuses a grace above 8,000 ms, `MAX_GRACE`, with `Refused` when the grace is set, so no grace
reaches a start that the bound does not hold. The three bounds are the crate's own, since issue 83 names
`ChildRunner`, `Launch` and the module `wire` as its public items; the rustdoc of `ChildRunner` and of
`Launch::grace` states their figures. The reap bound is the lead's figure: a killed child exits once the kernel
delivers the signal, a bound in seconds also covers a child whose exit waits out a short uninterruptible sleep, and
it leaves the grace four times the default of 2 seconds. The attempt holds one deadline, the grace's end plus the
reap bound; behind the kill it reads the child's status at a pace of 1 ms and judges the deadline ahead of each
read. Where the child stands at the deadline, `poll` and `stop` answer `Unavailable`, the two `answer` calls that
end a run answer `Refused` with that end in the detail, and the killed child goes to the adapter's reaper thread,
which reaps the process with no further port call once the system reports its exit; the one caller of `stop` on
the way to the default branch, the worker of ticket 82, drops the result of its `stop` and seeks again. A later
`poll` or `stop` reads what that thread left: `Unavailable` before the reap and the run's end behind it, with no
new grace and no second kill, or the final `Unavailable` that a stop status behind the kill leaves. Only the
first attempt of a run waits out the grace, and only an attempt of a run that counts
no kill sends one.

Each `ChildRunner` holds one reaper thread. The `submit` of a free id starts it ahead of the child where no earlier
`submit` started it, under the launch's lock, and keeps its sender for later starts; where the system refuses the
thread, `submit` answers `Unavailable`, starts no child and leaves the id free, and a later `submit` tries again.
Each run holds a clone of that sender, so a hand-over starts no thread: the end attempt sends the killed child with
its run through the channel. The reaper holds each child it was handed. For an entry that owes its kill it sends
the kill ahead of the entry's first status read. While the system refuses that kill, it sends the kill again at
each pace and reads the child's state behind each refusal, so a child that
exits by itself behind a refused kill is collected and its run marked reaped while its state read works, and a
child that runs on keeps its entry and the owed kill. Where the system refuses that read as well, one `waitpid`
call that returns at once and fills no status of std's `Child` collects a child that has exited, and the entry
leaves with its handle, so the run is marked reaped with no port call and no later kill or wait reaches the id, as
`83-the-child-process-runner-reads-a-child-s-state-by-one-waitid.md` states. It reads the state of every
other held child at a pace of 1 ms until a read shows its exit and the wait collects it, then marks
the run reaped. Where the read of a child that owes no kill fails, the wait answers in its place, so a killed
child whose state the system refuses to report is collected all the same; a child that runs on while its read
fails and its kill is owed, or whose wait failed, keeps its entry for the next pace. An entry whose wait reports a
stop leaves the reaper with the run's final result. The reaper blocks on the channel while it holds no child,
and it returns once every sender has dropped and it holds no child. Each held entry holds its run, each run holds
a sender, and the loop holds no call that panics, so the channel stays open while the reaper holds an entry and
the loop has no branch for a closed channel; a send that
fails all the same leaves the child with the run for a later call's status read. A failed start and the drop hand
the reaper each child they still hold behind their end attempt, with the kill where the run counts none, since no
later call reaches their runs; so no path leaves a child in a run that no caller reaches.

A port call that finds another call's end attempt at work returns with that attempt and makes no attempt of its
own, so every `stop` that returns `Ok` has reaped the child. Each attempt holds its own result, which its leader
sets under the run's lock before it wakes the callers behind it; a caller behind the attempt returns that
attempt's result, its detail and the system's error number included, even where a later attempt began before the
caller woke, and answers `Unavailable` at the attempt's deadline where the attempt has left no result. The drop of
the adapter value closes every run before it ends any, counts each run's deadlines from the drop's start and ends
each run that still needs a reap on a scoped thread of its own, so one run's late reap holds back no other run's
kill: each kill comes at its own grace's end, and the drop returns inside one end bound. Where a run's thread
fails to start, that run is ended on the dropping thread, inside the loop that starts the threads. A run behind
it in the map gets its thread only when that attempt returns, so its kill comes at most one end bound late: at
once when the loop reaches it where its own grace's end has passed by then, and at its own grace's end, counted
from the drop's start, where it has not. No child is lost: each deadline still
counts from the drop's start, and a child that stands at its deadline goes to the reaper thread with the kill it
is owed. No case drives a failed start of a drop thread.

A refused kill ends the attempt behind one more read of the child's state. Where the child has exited, the attempt
collects it, by std's wait behind a read of the exit and by the collecting wait of the status module behind a read
that failed, and the call answers as for any reaped child. Where the child runs on, `poll` and `stop` answer
`Unavailable`
with the system's error number and the child stays with the run, and a later call waits no grace and sends the
kill again, which the system can refuse the same way. A kill that finds no process under the child's id counts
as sent, and the status wait behind it reports that no such child stands. A refused status wait behind the grace's
end ends the attempt the same way, and a later call sends the kill only where no attempt sent one. A refused
status wait inside the grace ends no attempt there. Since 0d94d60 the grace loop of `end` takes every error of
`status` for no news, the error of a wait in the same way as the error of a status read, which `status` returns
in one form. The attempt paces on and makes the wait again at each pace. At the grace's end it sends the kill
where one is owed, to a child that has exited, and its first status check behind the kill reports the wait's
error where the wait is still refused; where the system refuses that kill, the kill's error is reported in its
place, and where the deadline has passed by that check the attempt ends as late and the child goes to the reaper.
A caller thus reads a wait refused inside the grace up to one grace late. The change that tells the two errors
apart, a read error taken for a running child inside `status` while the kill is owed and a grace loop that ends
the attempt at an error, stands on the follow-up list of the runner's next cycle with a seam that fails std's
wait alone; no case fails that wait. A status read that fails is no
refused wait: inside the grace it is no news and the kill goes out at the grace's end, and behind the kill the
status wait answers in its place, as `83-the-child-process-runner-reads-a-child-s-state-by-one-waitid.md`
states. `poll` and `stop` answer
`Unavailable` in each of these cases, and both `answer` calls that end a run, the one that finds the run ended
and the one that refuses a reply, answer `Refused` with a detail that names the failed end.
Only an exit code or a terminating signal counts as the child's collection. A traced child's stop reaches no
status wait ahead of the kill, since while the kill is owed that wait is made only behind a status read of the
child's exit, and the kill ends a child in a tracing stop; a stop status that a wait reports all the same gives
the run a final `Unavailable`, as the entry on the kill's order states. A start whose reader or writer thread fails to begin ends its
child with no grace, since the child holds no request yet and the launch's lock stands across the start. Where
a status read finds no child of the host under the child's id, the end sequence counts the child as collected
and sends no kill, so a process id that
the system reaped and gave to another process before that read receives no signal. The kill behind the last
status read signals the child by its process id, so the host leaves the collection of the adapter's children to the
adapter for their whole lives: it keeps the default action of `SIGCHLD`, with no `SA_NOCLDWAIT`, and runs no other
waiter on them. A failed write reads as a write error, and so as `Exited`, in a host that ignores the signal of a
broken pipe, as the Rust runtime sets by default for a binary's `main`; a host that restores that signal's default
action ends itself at such a write.

The child's shell `exec`s the peer in the cases, so the run's one process is the child itself; a descendant of
the child that holds its pipes stays outside what the end sequence reaps, as the issue's list of what no case
observes states.
