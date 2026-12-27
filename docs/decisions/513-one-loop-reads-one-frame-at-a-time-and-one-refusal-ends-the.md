# One loop reads one frame at a time, and one refusal ends the session
Area: Sessions

`tod peer` is the child of the child-process runner for one task. `tod::peer::run` is its whole run: one loop over a
host side and a hosting, a closed enum of states with one blocking read a state, no thread and no timer (KTD10 and
KTD18 of #509). The host side sends any `RunRequest` and reads any `RunReply`, and the loop sends three kinds:
`WakeContext`, one `ProviderCall` for each call frame of the link, and one `CommitStep` that handles the pending events
of the wake context and finishes. The hosting starts the link and waits for its exit. A case passes a scripted one.

**The table.** The numbers are those of section 2.7 of #509's companion, where row 4 is unused.

| # | State | Event | What the peer does | Next |
|---|---|---|---|---|
| 1 | start | entry | sends `WakeContext` | `AwaitContext` |
| 2 | `AwaitContext` | the context, a hosting given | keeps the pending events, starts the link | `Serving` |
| 3 | `AwaitContext` | the context, no hosting | answers `OutsideTest`, whose fixed line `main` writes | the exit |
| 5 | `Serving` | a call frame | keeps the body, sends `ProviderCall` | `InCall` |
| 6 | `Serving` | an end frame | keeps the turn's end and the document | `EndTaken` |
| 7 | `InCall` | `Model` | drops the body, writes the answer frame; a failed write changes nothing | `Serving` |
| 8 | `InCall` | the first `Refused(Busy)` of this call | sends the kept body again | `InCall` |
| 9 | `InCall` | a second `Busy`, or any other `Refused` | ends the link, plain | the exit, no step |
| 10 | `InCall` | anything the link wrote | it waits unread in the pipe: read behind row 7, dropped behind row 9 | `InCall` |
| 11 | `EndTaken` | the end of the link's output | waits for the exit, checks the document; a pass sends `CommitStep` | `Finishing`, or the exit |
| 12 | `Finishing` | `Stepped` | exits with status 0 | the exit, one step |
| 13 | `Finishing` | the first `Refused(Busy)` | sends the same step again | `Finishing` |

**Every other event closes its state.** Ahead of the link's start the peer exits. In `Serving`, `InCall` and
`EndTaken` it ends the link, plain, and exits. In `Finishing` it exits with no repeat. No closing sends a step. Behind
a `CommitStep` that was sent, the input's end, a wire fault and `OutcomeUnknown` leave the step unknown to the peer, so
`Ended::NoStep` says that the peer read no `Stepped` and does not say that no step stands.

**The endings are one chain in one order.** Behind an end frame: the frame is read whole, the link's input is closed,
one read of its output returns no byte, the link is reaped, the document is checked, `CommitStep` is written, `Stepped`
is read, the peer exits. The plain form closes the link's input, drops the reading end of its output and waits for the
exit. Both read or drop the output ahead of the wait, since a link that is blocked on a full pipe never exits. The peer
sends the link no signal: a link ends its program at its input's end, and a killed one would end nothing. The link ends
ahead of the step because the worker stops the run as soon as it has answered `Stepped`.

**Why one refusal ends the session.** A session that goes on behind a refused call needs a rule for each class, and a
document for the program that nobody reads in this increment. `Busy` is the one exception, and its ground is the core's
sentence on the tag, "Contention stopped the call before it committed.", with #239's "No path behind the send settles at
nothing or answers `Contended`." So the two attempts of one call frame make at most one send and one charge. The core
says of `OutcomeUnknown` "The call may have committed.", and the peer repeats nothing behind it: it holds no key to ask
again under, and a further call would be a new one, paid again. The finishing step is repeated once on `Busy` too, so
one contended commit does not make a finished session's calls be paid a second time.

**What the closing rules hold where the specification leaves the wording open.** A request that does not encode reads as
a failed write of that request. A failed read of the link's output reads as a frame fault. A failed write of the
`CommitStep` ends the peer with no repeat. The status that the wait for the link returns decides nothing, a death by a
signal included; a wait that itself fails ends the peer with no step and no second wait. `tod peer` exits with status 0
where it read `Stepped`, with the failed status at every other end of its run, and with the usage status on a line that
does not parse. A build with no child-process runner answers the word with its own fixed line and the failed status.

**Two units of code.** The session's rows (5 to 10, with both forms of the link's end) are `Session`. The rows that open
and close the loop (1 to 3 and 11 to 13) are `Course`, which the loop calls. Behind a refused call the loop hands
`Course` the refusal, which answers with the exit here. The triage agent's course takes that unit's place later.

**What one loop gives up.** The peer does not read its host in `Serving` and `EndTaken`, so it does not see its input's
end while it waits on a silent link. A second reader costs about 35 lines, and no criterion reads the difference. Four
waits rest on the program's word: a read of a link that stays silent, a write to a link that does not read, a wait for
a link that does not exit, and a read of a frame that was cut. The peer owns no timer, so each ends by the run's end
from outside: the deadline, a cancel, a lost lease or a stop, then the launch's grace and signal 9 from the runner. The
link then reads its input's end and ends the program. A session holds no call budget; the run's turn cap ends an
overrun, so a session finishes only where its calls and its `Busy` repeats are at most the cap less two.

Three more limits follow. Behind signal 9 to the peer, the link and the program have no parent that waits for them until
the link ends, and where the host's own process dies the session stands until the program's next frame. A session that
ends with no step repeats at the restart bound's pace: each repeat pays its session's calls again, and the scope's cap
is the one bound on that spend.

**An ending that the host makes.** #242 says "a refused answer is read as `Model` and the run then ends `ModelRefused`".
A session whose provider answers so commits no step, whatever the program does next. That is no refused call.

**What a kill leaves.** The wired cases hold three kills: the peer inside a call, the link inside a call, and the peer
between the end frame and its step. The other points are stated. n is the session's count of calls. No row sends an
effect, and no row sends one call frame's request twice.

| Kill point | Records left | The fresh session | Calls paid |
|---|---|---|---|
| the peer, in `Serving` with j calls answered | j `request` and `output` entries, settled; no hold; no step | a new run id and remade directories, runs whole | j + n |
| the link, behind its whole end frame | the peer reads the frame and the output's end, and commits | none; the task is `Done` | n |
| the peer, behind a whole `CommitStep` | the runner holds the parked request until the worker takes it, so the step commits | none; the task is `Done` | n |
| the worker's process, inside a call | the call's hold stands (#239) | a new worker claims behind the expiry | as #239 states |

A link killed inside its end frame leaves a cut frame, and a peer killed inside the write of its step leaves a cut
request: no step stands in either, and the fresh session runs whole. The third row holds where the worker ends the run
by no cause of its own first and the commit is not refused. Behind `Busy` at that step nobody repeats it, and a fresh
session runs whole, with 2n calls paid.

**A failed write is a value.** Both words of a session keep the Rust runtime's disposition of `SIGPIPE`, so a write to a
process that left returns an error, and row 7 rests on that.

**The landed sentences beside this decision.** Each landed file keeps its bytes.

- `tod peer` is no scripted peer, so the clause "the one script under `crates/tod/src`" of
  `216-the-host-s-fixed-peer-is-a-peer-s-script-under-src.md` stands.
- `216-how-each-part-of-72-s-blocking-condition-is-met.md` says of a peer that makes a model call "the first peer that
  makes one returns to this question". No run of the service starts this peer, so the question returns with the ticket
  that wires the child-process runner into the service.
- `220-load-concurrent-is-the-binary-s-first-command-that-steps-a-w.md` says "every peer is still scripted". Narrowed:
  every peer that a command of the binary or the service starts is scripted. `tod peer` is none, no run of either starts
  it, and the program behind it is scripted in every case.
- `512-the-peer-stands-outside-the-program-inside-and-no-session-ru.md` says "The read stands in the arm of `link`, and
  the ticket of `peer` moves it ahead of both arms." It stands now in the function `in_test` of `src/main.rs`, which
  both arms call.

**What #239 said of this increment and what stands here.** Each phrase but the last is from its
paragraph on the next increment, and the last is from its bullet on mediation.

| #239's words | Here |
|---|---|
| "the front for the Agent Client Protocol on the schema crate's types" | the front is built on shapes of the workspace |
| "the program `tod link`, which stands inside the sandbox beside the agent program" | the link stands beside the program under the test variable, with no sandbox |
| "a launch by task behind the child-process runner's duplicate check" | the launch is built with a case as its caller; the runner's hook is the wiring ticket's |
| "the refused live launch, with the sandbox unit's properties and a start check of four namespace names" | both words refuse a live launch; the unit and its check are the sandbox adapter's |
| "the rule that one refused call ends a session, with its two exceptions" | one exception, contention |
| "the shaping of a program's body and the maker of that stream" | the placed program's increment |
| "That an agent program has no other way to a provider is the next increment's sandbox's." | the sandbox adapter's increment |
