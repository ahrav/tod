# The peer's loop takes a course, and the triage course is a machine with no I/O
Area: Triage

Decision B13 of the specification in issue 517. The peer's loop in `crates/tod/src/peer/mod.rs` is a shell. It sends the
requests, hosts the session and reads the replies. A `Course` decides what comes next: it takes one `Event` and returns
one `Move`. `tod::peer::run_course` takes `&mut dyn Course` beside its host side and its hosting. `tod::peer::run` keeps
its two parameters and passes `Plain`, and `tod peer` calls it.

| Event | When the loop hands it over |
|---|---|
| `Context` | the reply to the loop's own first request, `WakeContext` |
| `Ended` | the session is over; it holds the turn's end and the document's bytes |
| `Refused` | a refused provider call ended the session's child |
| `Reply` | the reply to the last request that the course asked |

The moves are `Ask`, which sends one request; `Session`, which hosts the run's one session; and `Exit`.

**Every end of a session reaches the course.** On the link's side a frame fault, an output that ends ahead of its end
frame, a byte behind the end frame and a failed wait for the child each read `Ended` with `TurnEnd::Failed` and no bytes.
On the host's side a failed send of a call, a wire fault, the input's end and a reply of another kind read the same. The
course calls `check` on every `Ended`, and `check` refuses that one. The loop hands `Ended` over only once the wait for the
child has returned, so a judgment is requested behind the session and no provider call follows it.

**`Plain` is the behaviour of #513.** A context gives `Session`. A checked `quiet` gives the finishing step, which
`Plain` sends once more behind a first `Busy`. Everything else gives `Exit`, a checked `new` among it. The cases of #513
on the loop and on the document's check pass with no changed line.

**The triage course,** `Triage` in `crates/tod/src/triage/course.rs`, is the second implementation. It is a closed enum
of states. One value is made for a run from the private destination's id and the inputs that host code read, and nothing
of it survives the run. Its authority on a task's state is the rows of the wake context. The first row that applies
decides at a wake:

| # | What the context and the inputs show | Move |
|---|---|---|
| W5 | an operation outside the task's two derived ids, or one that is not `Confirmed` | `Exit` |
| W2 | at least one operation, each one `Confirmed` | the finish, which lists the context's pending events |
| W6 | the pending events are not exactly the one event that the inputs typed, or the inputs are not of what the task serves | `Exit` |
| W7 | an empty delivery, for a task that serves the goal | the suppression `quiet`, ground `empty` |
| W8 | no inputs | `Exit` |
| W9 | a bundle, for a task that serves the bundle's finding | `Read` of the report's operation id |

W6 and W8 are one condition in the code, since both give `Exit`. Behind W6 the pending events are the one event of the
inputs, so the finish behind a judgment lists that event.

**The second half of W6** is an addition to the specification's rule G. The operation ids come from the task's row, and a
report's finding comes from the inputs, which any caller of the public `Triage::new` can build. So the course compares
the two and ends the run where they differ: a bundle for a task that serves the goal, a bundle of another finding, and an
empty delivery for a task that serves a finding. It compares the bundle's `finding` alone. That the build, the seed and
the invariant derive that finding is checked where host code types the delivery, in `typed`, and not again here.

**The triage course repeats no request.** A `Busy` to its read, its judgment or its finish ends the run with no step, and
the next wake takes the rows as they stand. A `Busy` at a judgment behind a session therefore pays one more session. The
two repeats of #513 stay where they were: the loop repeats a provider call once for every course, and `Plain` alone
repeats its step.

**Why a machine.** Inside the loop the triage arms would grow its table from 13 rows to about 40, and each arm's case
would need a world. As a machine each arm is one unit row, and a kill is one row over a context value.

**What this ticket leaves open.** The course reads no wait, makes no tool call and holds no call cap. A session that never
ends its turn ends by the run's turn cap where it keeps calling, and by the run's deadline where it is silent.

**One hang guard in the judged cases' adapter.** Section 2.12 of the specification's companion asks for "one guard that
fails a hung case after 60 s" in the adapter of the cases under `acceptance::p7::`. `Looped` in
`crates/tod/tests/p7/peer.rs` holds that guard. It asserts no time, and no result of a passing case rests on it. Where the
loop asks nothing and does not end for 60 s, `Looped::next` fails the case with the words "the peer's loop hangs".
`Looped::join` waits as long for the end of the loop's thread and fails in the same words. A case that the guard failed
joins no thread. The guard stands in the adapter, so it holds under plain `cargo test` as under nextest.

The count of turns stands beside it. `Turns` counts the one reply that each request earns. A request ahead of a reply, and
a reply read with no request, fail the case at once. The count judges the order of the turns, and the guard ends a loop
that makes no progress. The case of the triage course in `crates/tod/tests/start/peer_loop.rs` runs under the 20 s guard
that #513's rig holds.

An operation of the task that is not `Confirmed` ends each run with no step. Where it is the report, each later task of
its finding ends the same way.

| The row stands | Behind |
|---|---|
| `Intended` | a kill, a publish that the gate denies, as under a paused scope, or a failed read or commit, each ahead of the mark that stores `Dispatched` |
| `Dispatched`, with no write at the destination | a kill between that mark and the send, or a destination that was not reached |
| `Failed` | a write that the destination refused |
| `Unknown`, with no write at the destination | a send whose outcome was lost |

A `Dispatched` or an `Unknown` row whose write the destination holds is confirmed by the worker's waking pass, and W2
finishes the task. The next ticket of the specification sends an `Intended` and a `Dispatched` row again for the task that
holds it. No ticket of the specification ends the other two, or a report that a cancelled task left unsettled. The
kernel's restart bound paces such a task and raises its alert.

**The published sentences beside this decision.** The landed files keep their bytes.

- #509's companion says of the loop "Three requests and no other." That stays true of `Plain` and of `tod peer`. The
  triage course also sends `Read` and `RequestEffect`.
- `513-one-loop-reads-one-frame-at-a-time-and-one-refusal-ends-the.md` says "The host side sends any `RunRequest` and
  reads any `RunReply`, and the loop sends three kinds: `WakeContext`, one `ProviderCall` for each call frame of the
  link, and one `CommitStep` that handles the pending events of the wake context and finishes." The three kinds are
  those of a run under `Plain`.
- The same file says "The rows that open and close the loop (1 to 3 and 11 to 13) are `Course`, which the loop calls.
  Behind a refused call the loop hands `Course` the refusal, which answers with the exit here. The triage agent's course
  takes that unit's place later." The unit's reads and writes are now `Shell`, its decisions are `Plain`, and `Course` is
  the trait. The triage course stands beside `Plain` and does not replace it.
- The states of that file's table moved with the unit. `Finishing` is now `AwaitReply`, the state behind every `Ask` of a
  course, and it holds the request that was sent, which `Shell::settle` matches against the reply; `Plain` keeps the
  pending events' ids and the flag `repeated` to repeat its step. `AwaitContext` holds no hosting, which
  `Shell` keeps until `Session`. The new state `Broken` stands behind a session that ended out of its form, and hands over
  `Ended` with `TurnEnd::Failed` and no bytes. A refused provider call is handed over as `Refused` and passes no `Broken`.
- The same file says that "a session finishes only where its calls and its `Busy` repeats are at most the cap less two."
  The two are `WakeContext` and `CommitStep`, so the figure is that of a run under `Plain`. A triage run with a session
  also sends `Read` and `RequestEffect`, and its figure is the cap less four.
- `546-a-session-with-no-result-leaves-one-line-with-its-task-and-o.md` says "`Ended::NoStep` is an exit ahead of the
  wake context, where no step was sent." That holds for a run under `Plain`. Under the triage course `Ended::NoStep` is
  also the ending of three ways out behind the wake context. In the first, the course exits at the wake context on row
  W5, W6 or W8: an operation that is not `Confirmed` or stands outside the task's two derived ids, inputs that differ
  from the context, or no inputs. In the second, the course asked `Read`, and the `Record` that answers holds the
  finding's report in another state than `Confirmed`. In the third, the course asked `RequestEffect`, and the `Effect`
  that answers stands in another state than `Confirmed`. Behind the third an effect was requested. A run that ends by one
  of the three writes no line, and `tod peer` exits with the failed status on `Ended::NoStep`. As of this ticket no
  shipped path runs the triage course. The ticket of the triage launch gives the three their word in the closed set of
  causes, beside the first caller that shows the line.
