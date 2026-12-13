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
the run's id nor the task. The `exec` closes every host descriptor marked close-on-exec, which std sets on
each descriptor it opens; a descriptor that the host process inherited from its own parent without that mark
reaches the child, so the host closes or marks such descriptors before it starts runs. With unsafe code
forbidden and the crate on `tod-core` and `postcard` alone, the adapter has no step between fork and exec that
could mark them itself. A port error of the crate holds a named reason and, for a failed system call, the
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
where none is set), kills the child if it lives and reaps it. It runs in the port call that first observes an
end, `poll` or an `answer` that finds the run ended, in `stop`, in the `answer` that refuses a reply, and for each
run when the adapter value drops, so every end leaves no process of the run unless the system refuses the
kill. The `answer` that refuses a reply
records `Broken` under the same lock that judged its number, so a second answer under that number finds the run
ended. Where the first cause is `Stopped` and the writer has yet to take an accepted reply, the input stays open
for that one frame and the writer closes it behind the write; the grace's kill ends a write that a child does
not read. Every other end drops a reply the writer has yet to take. Where the writer is inside a write, the
input closes when the kill ends that write. The sequence waits on neither pipe thread: each thread returns once
the child's pipe ends or the run's end reaches it.

One end attempt takes at most 10,000 ms, `END_BOUND`, a third of the lease term `LEASE_TERM_MS` of the core and the
specification's working figure for a caller's step: the grace, then `REAP_BOUND`, 2,000 ms, for the kill and the
reap. A launch refuses a grace above 8,000 ms, `MAX_GRACE`, with `Refused` when the grace is set, so no grace
reaches a start that the bound does not hold. The reap bound is the lead's figure: a killed child exits once the
kernel delivers the signal, a bound in seconds also covers a child whose exit waits out a short uninterruptible
sleep, and it leaves the grace four times the default of 2 seconds. The attempt holds one deadline, the grace's end
plus the reap bound; behind the kill it reads the child's status at a pace of 1 ms and judges the deadline ahead of
each read. Where the child stands at the deadline, the call answers `Unavailable` and the killed child goes to a
reaper thread of the adapter, which waits for its exit, so the process is reaped with no further port call; the one
caller of `stop` on the way to the default branch, the worker of ticket 82, drops the result of its `stop` and
seeks again. A later `poll` or `stop` reads what that thread left: `Unavailable` before the reap and the run's end
behind it, with no new grace and no second kill. A port call that finds another call's end attempt at work returns
with that attempt, by its deadline, and makes no attempt of its own, so every `stop` that returns `Ok` has reaped
the child. The drop of the adapter value closes every run before it ends any and counts each run's deadlines from
the drop's start, so the graces of its runs pass side by side and the drop holds one end bound; a reaper thread
finishes its wait after the drop. Only the first attempt of a run waits out the grace.

A refused kill of a child that still runs ends the attempt at once: the call answers `Unavailable` with the
system's error number and the child stays with the run, and a later call waits no grace, sends the kill and ends
inside the reap bound. A refused status wait ends the attempt the same way, and a later call sends the kill only
where no attempt sent one. A reaper thread that fails to start leaves the killed child with the run for a later
call's status read, as a start does where its pipe threads fail to begin. The poll that observes the end answers
`Unavailable` in each of these cases, and the `answer` that finds the run ended still answers `Refused` with a
detail that names the failed end; a failed start and the drop end their children as far as the system lets them.
Only an exit code or a terminating signal counts as the child's collection, so a traced child's stop status leaves
the run unreaped and `stop` answers `Unavailable`. A start whose reader or writer thread fails to begin ends its
child with no grace, since the child holds no request yet and the launch's lock stands across the start. Where the
wait for the child's status reports that no such child stands, the end sequence sends no kill, so a process id that
the system reaped and gave to another process before that wait receives no signal. The kill after the last status
wait signals the child by its process id, so the host leaves the collection of the adapter's children to the
adapter for their whole lives: it keeps the default action of `SIGCHLD`, with no `SA_NOCLDWAIT`, and runs no other
waiter on them. A failed write reads as a write error, and so as `Exited`, in a host that ignores the signal of a
broken pipe, as the Rust runtime sets by default for a binary's `main`; a host that restores that signal's default
action ends itself at such a write.

The child's shell `exec`s the peer in the cases, so the run's one process is the child itself; a descendant of
the child that holds its pipes stays outside what the end sequence reaps, as the issue's list of what no case
observes states.
