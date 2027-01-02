# The child-process runner reads a child's state by one `waitid` call in one `unsafe` block
Area: Ports

This entry amends constraint C1 of issue #72 for `tod-runner-child`. It replaces one sentence of
`83-the-child-process-runner-sends-its-kill-ahead-of-the-first-s.md`, "A status operation that keeps no stop
would leave such a child signalable, and std offers none": the crate now holds such an operation.

What C1 said. The crate "uses std threads and blocking pipes and forbids unsafe code", on `tod-core` and
`postcard`. Under it the end sequence had two ways to ask whether a child had exited. std's wait keeps the first
status it returns, a traced child's stop among them, and `Child::kill` then sends no signal. The child's line in
`/proc` reads `Z` for a moment while a thread other than the leader replaces a traced child's image, and a `/proc`
of another PID namespace answers for other processes. The review of pull request 135 confirmed two findings at
high on that inference in its seventh round, the fourth round in a row with a finding at high in the end
sequence: one `Z` sample could open a status wait that kept a live child's stop, and a child that exited by
itself behind a refused kill stayed uncollected where `/proc` could not judge it.

The ruling. The campaign's decision panel ruled another approach, three seats of three
(`ask:pr135-end-sequence-course-2`): the status reads of the end sequence and of the reaper go through one system
call that reports a child's state and leaves the child waitable, in one module with one `unsafe` block over
`libc`, and the inference of an exit from `/proc` leaves.

The module. `src/status.rs` holds three functions and the crate's two `unsafe` blocks, one for each of its two
foreign calls. `read` calls `waitid`
on the child's process id with `WEXITED | WNOHANG | WNOWAIT` and answers one of three states: `Running`, where
the call filled no report; `Exited`, with what `si_code` says (`CLD_EXITED`, `CLD_KILLED` or `CLD_DUMPED`); and
`Other`, for any other report, which is no exit. A failed call answers its error. `state_of`, which `read` calls,
names the state from the report's `si_signo` and `si_code` alone, so a case reads each report with no child
behind it. `read` judges an exit by
`si_code` alone and never by a `si_pid` that is not zero: under `WEXITED` the call also reports a traced child's
stop, so a read that took any filled report for an exit would bring the first finding back. The block's comment
states why the call is sound: the call writes one `siginfo_t` through a pointer to a zeroed local that stays
live and writable for the whole call; `P_PID` with the child's id names one process, and an id outside this
process's children makes the call return `ECHILD`; `WEXITED` selects an exit, `WNOHANG` makes the call return at
once, and `WNOWAIT` leaves the child waitable, so its exit status stays for the wait that collects it.
`collect`, the second call, was added by the decision panel's ruling on round 9's finding C5, two seats of three
(`ask:decline.20261214-075044-ahrav_tod_135.C5`). It calls `waitpid` on the child's id with `WNOHANG` alone and
answers the wait status that the call took, or none; an id that is no positive `pid_t` answers an error with no
call made, since `waitpid` reads zero and a negative id as a set of children. Its block's comment states why the
call is sound: the call writes one `c_int` through a pointer to a local that stays live and writable for the
whole call, the positive id names one process, and `WNOHANG` makes the call return at once. "A read that fails"
below states where it runs and why it is a second call.

The lint. `src/lib.rs` carries `#![deny(unsafe_code)]` in place of `#![forbid(unsafe_code)]`, which no inner
attribute lifts, and one `#[allow(unsafe_code)]` on the module `status` alone.

The dependency. `libc` 0.2.191, with default features off, is a direct dependency of the crate. The reason: std
offers no wait that leaves a child waitable, and `waitid`, its three flags, `siginfo_t` and the three exit values
of `si_code` come from `libc`, as does `waitpid`. `cargo tree -p tod-runner-child -e normal,build` shows `libc` with no dependency
of its own, so the transitive count is 0 new crates: the lock file held `libc` 0.2.191 already and gains one
line, the name in the crate's own dependency list. `libc` is licensed `MIT OR Apache-2.0`, and `cargo deny check`
under the campaign's policy reports advisories ok, bans ok, licenses ok and sources ok at this change.

What the status read answers. Each place that asked whether a child had exited asks `read`: an end attempt at
each pace of its grace and, behind its kill, at each pace until its deadline; and the reaper for each child it
holds. While a kill is owed, `Child::try_wait` runs only behind a read of an exit, so std keeps no stop ahead of
a kill, and `Child::kill`, which stays the kill, signals every child that stands. A traced child's stop reads as
no exit: the attempt paces on, sends its kill at the grace's end and collects the child. A leader that ended
while a thread of its process runs on reads as running until that thread ends. `ECHILD` from the read counts as
collected, as it does from the wait. Behind a refused owed kill the reaper reads the child's state the same way:
an exit is collected and the run reads `Ended`; a running child keeps its entry and the owed kill. Neither the
end sequence nor the reaper reads `/proc`.

A read that fails. Any other error of the read is no news while the kill is owed: the attempt paces on and sends
its kill at the grace's end, and the reaper keeps an entry whose kill the system refuses. Once the kill is sent,
`Child::try_wait` answers in the place of a read that failed: in the attempt behind its kill, in a later attempt
of a run that counts a kill, and in the reaper for an entry that owes none. On a host that refuses `waitid` and
permits the kill and the wait, each child is thus killed and collected, and a stop that this wait keeps costs no
signal, since the kill is out. Where the system refuses both the kill and the read, one `waitpid` call that
returns at once, `collect` of the module `status`, answers behind the refused kill, in an end attempt and in the
reaper alike: it collects a child that has exited and fills no status of std's `Child`, the attempt then answers
reaped and the reaper's entry leaves, each dropping the handle with the collection so that no later kill or wait
of the adapter reaches an id that the system may give to another process, and a child that runs on, a traced
child's stop among its reports, stays with its run or with the reaper, where each later call and each pace try
the kill, the read and that wait again. The call is `waitpid` and no second `waitid`, since a host that refuses
the read refuses `waitid`; on the aarch64 host `waitpid` and std's own wait both enter the system as `wait4`, by
one traced run of a unit case. Inside the grace, while the kill is owed and untried, a failed read still opens
no wait. The grace loop takes the error of a status wait
for no news in the same way, so a wait that the system refuses inside the grace is no news either: the kill still
goes out at the grace's end, and the wait's error is reported behind it, as
`83-the-child-process-runner-s-threads-and-its-end-sequence.md` states. From the change to the status read until the
review's eighth round, a failed read ended the attempt ahead of its kill, each later call met the same read
first, and a killed child whose read failed stayed with the reaper uncollected. Two unit cases fail every read of
one child through a `cfg(test)` set of process ids and leave the kill and std's wait as they are. An end attempt
of a shell that runs on sends its kill no sooner than the grace's end and collects signal 9, and an attempt of a
shell that exits inside its grace, with its clock held there until the exit shows, makes no wait while it owes
the kill, sends the kill at the grace's end and collects the shell's own code. The reaper collects a handed child
with signal 9 and its run reads `Ended`, with no port call, both where the hand-over owes the kill and where an
attempt under the failing read sent it and handed the child over at a reap bound of zero. In each the child's id
leaves the process table. Three unit cases hold the collecting wait behind both refusals, as
`83-the-child-process-runner-sends-its-kill-ahead-of-the-first-s.md` states them.

The measurement behind the collecting wait. On the aarch64 host (Linux 6.18, glibc 2.34, rustc 1.100.1) a scratch
program ran the adapter in a process whose own system-call filter answers `EPERM` to `waitid` and `kill`, 20 runs
at the adapter before this change and 20 behind it. Before, a shell that exited at its input's end read `Z` in
`/proc` behind a `stop`, a `poll` and a second `stop`, each `Unavailable`, and a child that exited one second
behind its hand-over read `Z` two seconds behind the adapter's drop, in 20 of 20. Behind the change the `stop`
answered `Ok` with no entry under the id, and the handed child's entry was gone two seconds behind the drop with
no port call, in 20 of 20. At both, a child that ran on stood behind a `stop` and a `poll`, each `Unavailable`;
behind the change the next `poll` behind that child's own exit collected it. The program stands outside the
repository, the runs were made once on one host and one kernel, and no case of the crate drives such a filter.

What left. `exited`, `departed` and the gate on `/proc/self` left `src/child.rs` with their two unit cases, and
so did the result of a stop ahead of the kill: `Outcome::StoppedAhead`, its detail "a stop of the child was read
ahead of the kill", and the reaper's choice between two results. A stop status can no longer be read ahead of a
kill, since ahead of a kill the wait runs only behind a read of an exit. Behind a kill that the system refuses and
a read that fails, the collecting wait runs in its place: a stop it takes reads as running and leaves std's `Child`
with no status, so a later kill still signals the child. Two unit cases held that result and now
hold what the code does: a stop status given to an end attempt inside its grace, through the `cfg(test)` flag of
the status read, and a stop status given to a reaper's entry that still owes its kill each leave the one final
result of a stop, "the killed child reported a stop: it is dead or dying, and its process entry stays until the
host exits". No real wait returns a stop behind a read of an exit; the flag alone drives that result, and no case
drives a stop out of the wait behind a read that failed.

The trial behind the ruling. One seat built a scratch program on aarch64 Linux with the pinned toolchain and
`libc` 0.2.191: the peer a traced process whose image a thread other than the leader replaces, read with no
sleep, 32 side by side. In the order of 01fcf83 std kept a stop in 2,568 of 20,000 replacements, and in each the
kill answered `Ok` while the peer stood on. With the read by `waitid`, `/proc` showed a `Z` line while the peer
lived in 9,297 and 9,954 of two series of 20,000; `waitid` reported an exit while the peer lived in 0; behind the
kill it read the exit, the wait returned signal 9 and the entry was gone in 40,000 of 40,000. The call reported a
traced child's stop under `WEXITED` alone in 13,335 and 13,961 of the 20,000. The trial drove no refused kill and
ran no case of the crate.

The cases. `tests/status.rs` holds the read's own cases over four real children: one that exits by itself (exited
by its code at two reads, then collected by std's wait with that code, then `ECHILD`); one that idles through 200
paced reads (running, then killed); one that made the test process its tracer and that `SIGSTOP` stopped (another
report at each read, then killed and collected); and one whose first thread ended while a second thread runs on
(running at 200 paced reads while `/proc` reads `Z`, then exited by its code). A fifth case gives `state_of` a
report by its two fields: `CLD_EXITED`, `CLD_KILLED` and `CLD_DUMPED` read as their exits, so the arm of a dumped
core is reached with no core file; `CLD_TRAPPED`, `CLD_STOPPED`, `CLD_CONTINUED` and three values that name no
event read as another report; and each of the nine with signal 0 reads as running. Three cases hold `collect`
over the same children: it takes the exit of a child that exited by itself, with its code, the id leaves the
process table and a second call and a read both answer `ECHILD`; it takes no status from a child whose first
thread ended while a second thread runs on, from a child that idles through 200 paced calls, or for the ids 0,
2,147,483,648 and 4,294,967,295, which answer `InvalidInput` beside that live child; and it takes a traced
child's stop once, as a status with no exit code and no terminating signal, leaves the child in its tracing stop,
and std's kill and wait then end and collect the child. The test binary includes
`src/status.rs` by path, since the read is private to the crate and the library's test module may hold no foreign
call for a traced child. The module is therefore compiled twice: once in the library, under the one `#[allow]`,
and once in that test binary, a crate of its own outside the library's lint. The binary runs with
`harness = false`, so a role runs on the first thread of its process; its `main` answers `--list` and `--exact`,
so `cargo test`, nextest and the silence case run it as they run the other binaries, and it names each case that
fails. One selection serves its list and its run: a case that matches any positional filter, or every case where
no such filter stands, less each case that a `--skip` filter matches, each once in the cases' order. The value
behind `--format`, `--test-threads`, `--color`, `--logfile`, `--shuffle-seed` and `-Z` is no filter.
`--skip=FILTER` reads as `--skip FILTER`; any other option written as `--name=value` reads as a flag and selects
nothing. Each token behind `--` is a positional filter, as libtest reads it: an option's name, the token behind
an option that takes a value, `--skip=FILTER` and `--list` among them. A case holds that selection
under two filters, under `--skip=FILTER` and behind `--`, for a list and for a run, and the binary's own list
under two names; no case reads a run of
the binary under two filters from outside, since a run writes nothing where its cases pass.
`tests/child.rs` gains a traced peer that replaces its image from a thread other than its leader once it read its
input's end, so the replacement falls inside the stop's grace: the stop answers `Ok`, and the id leaves the
process table. The reaper's unit case of a refused kill holds that the child is collected with the code of its own
exit and that a poll reads `Ended`, with no port call.

Which files hold `unsafe`. The entry "The reservation test binary holds unsafe code of its own" in
`39-a-model-request-is-a-trace-entry-whose-payload-is-a-manifest.md` says "no other file of the workspace holds
`unsafe`". Three files of the workspace hold `unsafe`: `crates/tod-core/tests/rebuild_reservation.rs`;
`crates/tod-runner-child/tests/support/peer.rs`, the test support, with the declaration of `ptrace`, its one call
and one call of `libc::syscall` that ends the first thread of the fourth child above, since Rust has no safe call
that ends one thread of a process; and `crates/tod-runner-child/src/status.rs`, the two blocks of this entry and
the first `unsafe` in a library of the workspace. A fourth file, `crates/tod-runner-child/tests/status.rs`, holds
no `unsafe` text of its own and compiles the module's blocks a second time, as stated above. Two sentences of
`83-tod-runner-child-joins-the-workspace-nine-crates.md` change with this entry: the crate depends on `tod-core`,
`postcard` and `libc`, and its `src/` denies unsafe code outside the module `status`.
