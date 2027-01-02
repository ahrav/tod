# The runner polls, answers and stops a run with a scripted peer
Area: Ports

`Runner` keeps `submit` and gains `poll`, `answer` and `stop`, so the host takes a run's next request, answers
it and stops the run through the port. This adds three methods to a provisional port, which "Six ports are
called at M0 and thirteen are provisional" leaves free, and the port now holds four methods where that entry
gave the provisional ports one or two. The trait's doc states each call's rule by the state of the run's id:
requests are numbered from 1 in the peer's order, a request stays outstanding and equal at every poll until an
answer under its number is accepted, a repeated answer delivers nothing, `stop` ends the run as `Stopped` and
drops an unanswered request, and an end keeps its first cause at every later poll.

Five closed sets carry the exchange. `RunPoll` and `RunEnd`, in `ports/runner.rs`, derive no `serde`: they
stay inside the host. `RunRequest`, `RunReply` and `RunRefusal`, in the new module `run.rs`, derive `serde`
and form the frame's body in `postcard`; the wire form writes a variant as its number in declaration order, so
a later variant is added at the end of its enum. A record crosses as the pair of its kind's code and its stored
body, the bytes `records::encode` writes, and the reader maps the code to its kind through `RecordKind::ALL` and
calls `records::decode`; an unknown code and a refused body are decode errors. `MAX_FRAME_BODY_LEN` is the one
home of the frame's bound: `records::MAX_BODY_LEN` plus the five bytes of a record reply's envelope, as "The
frame's body bound is the largest stored body plus a record reply's envelope" decides. The verbs' request types
and `WakeContext` derive `serde` too, and their bounded texts decode through their checked conversions, so a
peer's text is checked where its frame is decoded.

The in-memory runner drives a scripted peer. The core holds the peer's interface, `ScriptedPeer` and
`PeerMove`, and each script stands under `tests/`: the conformance case's peers in `tests/conformance.rs`,
and the unit cases of `ports/runner.rs` in `tests/support/runner_unit.rs`, which `runner.rs` loads as its
test-only child module, so the unit cases keep their reach to the runner's private lock. The runner calls the
peer's `next` inside `submit` and inside each `answer` that delivers, with its lock released, and starts no
thread; its controls are `on_submit`, `fail_next`, `runs` and `log`. `fail_next` keeps one slot for each
`FailedCall`, and arming a call again replaces its kind. An armed `SubmitApplied` waits for a submission that
accepts a new run, since that failure reports a run the call applied, and a `Duplicate` applies nothing. The
sandbox's `lose_next_submit_response`, in "The sandbox runs jobs on compute instances and declares recovery",
is used up by the next submit whatever that call is; the runner's control differs there. The second suite
function, `conformance_polls`, reaches a runner through the trait alone and arms each run through the caller's
`arm` with a `SuiteScript`, so a later adapter over real children runs it. Where it waits for a request or an
end it calls the caller's `pace` after each idle poll below the bound and panics at the `idle_bound`-th idle
poll of one wait, so a bound of 1 admits no idle poll while the suite waits, which the in-memory runner meets
since its peer moves inside the calls.

This bends three rules of the provisional ports. `InMemoryRunner` keeps `Default`, and with no factory set
every run's peer hangs, so the submit suite passes as before. It holds a boxed factory, so its `Debug` is
written by hand and shows the accepted ids. The case's module `conformance::runner` holds the two scripted
peers at module level, beside the one case `in_memory`, which keeps its other helpers inside it as the
sandbox's entry does; "The two list files keep one form" otherwise holds. The crate-private helper `accept`
left with the in-memory runner's last call of it.
