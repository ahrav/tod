# The child-process runner's cases hold the grace, the working directory and the process group
Area: Ports

A run of planted defects against the cases of `tod-runner-child` left defects that no case turned red and one
that a case met with a hang. Each of them inside the ticket's claims now has a check, and each check was run
against its defect.

The end sequence's grace. `tests/child.rs` starts a peer under the cases' grace of 200 ms. The peer holds a
helper process, the test binary's own `sleep` role behind `/bin/sh -c 'exec "$0" "$@" 3>&-'`, which finds no
program on the shell's search path, names the helper's id in request 2, sends request 3 once
it read reply 2, and 20 paced sleeps of 1 ms behind its input's end, a tenth of the grace, kills and collects the
helper before it exits. The case stops the run with request 3 handed over, so no reply is in flight at the stop:
with one in flight the writer closes the input behind its write, which hid an end sequence that leaves the input
open in a run of the planted defects under load. `stop` returns `Ok` with the peer's id and the helper's id gone
from `/proc`. An adapter that leaves the child's input open kills the peer at the grace's end, and an adapter
that kills inside the grace kills it at the close; each leaves the helper, which only a living peer ends. The
port shows no exit status, so the helper is what a kill leaves to observe. The catch of a kill inside the grace
rests on the host's kill reaching the peer before the peer's own kill of its helper, which the peer's paced
sleeps hold back, and a correct adapter's grace stands ten times above them. The helper ends by itself after 30
seconds where a wrong adapter orphans it. The leg ran under a grace of ten hang guards until the launch's bound
of 8,000 ms, which `83-the-child-process-runner-s-threads-and-its-end-sequence.md` records, refused such a grace.

The child's place. A peer's report gains the link target of its working directory and its process group from
`/proc`, and the host role of `child_gets_the_allowlist_alone` compares both with its own, since the child keeps
the host's working directory and process group.

The host role's standard error. The case gives the host role a pipe as standard error and prints what the pipe
held where the role fails, and the host role requires its own descriptor 2 to be a pipe. Under a test process
whose standard error was the null device, a child that inherited the host's standard error reported the null
device on descriptors 1 and 2 and passed.

A request written ahead. In leg 2 of `peer_ignoring_stop_is_killed_and_reaped`, 20 paced calls of `answer`
under number 2 are `Refused` after answer 1 and before a poll hands request 2 over, and `answer` under number 3
is `Refused` while reply 2 is unwritten: a number is open only once a poll handed its request over.

Error details. The `Refused` of a reply past the frame bound holds the named reason and nothing else, compared
whole, and a unit case requires the debug form of a `Launch` to hold its two counts and its grace and no
program, argument or pair, and `tests/child.rs` requires the adapter's debug form to hold its count of runs and
no word of its launch. A second unit case requires a launch to hold the grace it was given, and
a third requires a run to hold its launch's grace.

A question's text. A unit case of `wire.rs` writes the frame of an `AskPerson` request field by field: a text
of 1 byte and one of 4,096 bytes decode, and an empty text and one of 4,097 bytes are decode faults, so a value
that its type refuses is a wire fault at the frame's reader.

The reap's unit case runs the reap of a stalling child on a helper thread under a guard of 20 seconds, so a reap
that never kills fails the case where it used to hang it, and the unit case of a run's grace stops its run under
the same guard. A case that fails keeps its adapter value from dropping while it unwinds, since the drop is a
call that a wrong adapter can block and the conformance case hung there behind its failed assertion; the test
process's exit ends the value's children. The reader of the frame's unit cases gives its end once and panics at a read behind it, so a
frame reader that reads on behind the end of its stream fails the case where it used to spin, and the same
reader with an error as its end holds that a read error counts as the end of the stream: ahead of a frame's
first byte it is the peer's end, and inside a frame it is a fault.

A peer left behind. A scratch run of an earlier step left a stalled peer that had run for four hours on the
host: its host process died before the peer read its parent's id, so the peer recorded the process that
adopted it, and its stall, which waits for a change of parent, had no end. The stall now also ends behind ten
hang guards of paced sleeps, a span that no passing case reaches.

The reaper, the drop and a later attempt. The crate's unit cases read the adapter's own state: a cfg(test) flag of
the calling thread makes the reaper thread's start ask for a stack the system cannot map, a cfg(test) record holds
each end attempt's grace end, kill and end instants, and a cfg(test) counter counts the callers that entered the
wait behind an attempt. With the flag set behind `submit`, a hand-over still reaches the reaper and the child is
reaped with no further port call; with the flag set at `submit`, the submit answers `Unavailable` with the
reaper's reason ahead of the start of a program that names no file, and the id stays free. A later attempt is
held to a grace end equal to its start and to a kill only where the run counts none, and `end` with its flag unset
leaves the child running at its deadline. A caller that a test holds behind an attempt returns that attempt's own
detail and error number though a second attempt began before it woke. The drop case is the drop file's. The
refusing `answer` is held to its grace by the tidy peer under request 3, whose helper must be gone behind the
refusal. The three legs that read a peer's marker behind a refused reply, the two of the report peer and this
one, start their peers under a grace of 2 s, a quarter of the launch's bound. Under the cases' 200 ms a peer that
drains later than the grace is killed ahead of its marker, so a correct adapter fails the leg: a peer with a
planted sleep of 300 ms ahead of its drain failed the first leg under 200 ms and passed all three under 2 s. Each
of these peers exits at its input's end, so a correct adapter waits none of the 2 s. The checks of the marker
stay exact: an adapter that kills ahead of the close leaves no marker. The quiet host role
drops its adapter under the hang guard with a live run before it exits, so a
line that the drop prints fails the comparison with the silent role. The test peer reads a reply it cannot decode
as none, so the tidy peer kills and collects its helper before its own check fails. The children of the unit
cases play their roles from `tests/support/roles.rs`, which `src/lib.rs` includes by path under `cfg(test)`, so
`src/` holds no role name and no read of the process's environment.

The change of the status read (`83-the-child-process-runner-reads-a-child-s-state-by-one-waitid.md`) added four
checks to these cases: the conformance case requires, from the receipt pipe of its peer that asks and hangs and
ahead of the run's stop, the bytes of the accepted reply's frame, since a stop records its cause first and a wrong
reply delivered late could pass; the three legs behind a refused reply require exactly the marker of the input's
end on the pipe that witnesses what the peer read, and the unit cases' two reply cases the bytes due with the
relay's marker behind them, since a peer killed ahead of its copy leaves the same empty pipe as one that read no
byte; the silence check bounds each run it starts, so a case that hangs outside its own guards fails the check by
name; and the status read's cases run in the test binary of the status cases, `tests/status.rs`, which names each
case that fails.
