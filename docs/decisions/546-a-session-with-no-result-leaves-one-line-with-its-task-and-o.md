# A session with no result leaves one line with its task and one word
Area: Sessions

At each exit of its own with no step, behind a session it hosted or tried to host, `tod peer` writes one line to its
standard error:

`tod peer: task <32 hex of the task's id> ended with no result: <word>`

The loop returns the ending, `Ended::NoResult` with the task's id and a `Cause`, and writes to no stream. The arm of the
word `peer` in `main` writes the line in one write. The line holds the id that the wake context gave and one word of a
closed set, and no byte that a program, a bundle or a provider wrote.

| Word | The ending |
|---|---|
| `failed`, `max_tokens`, `max_turn_requests`, `refusal`, `cancelled` | the end frame's turn end, where it is not `end_turn` |
| `document` | the turn ended `end_turn` and the check refused the document |
| `frame` | a frame of an unknown kind, out of its bound or with an unknown end byte, or bytes behind an end frame |
| `link` | the link's output ended with no whole end frame, a read of that output failed ahead of the end frame or behind it, or the wait for the link's end failed |
| `call-busy`, `call-invalid`, `call-denied`, `call-quiet`, `call-unknown`, `call-wrong-task`, `call-too-large`, `call-recover` | a refused provider call, by the refusal's tag; `call-busy` is the second `Busy` of one call, and `call-recover` covers every recovery |
| `unit` | the hosting did not start |
| `host` | the peer's input ended, a request to the host failed, a reply did not read, or the host answered a request with another kind of reply |

**Five readings that the form left open.**

- A frame that is cut reads `link`: the reader gives one fault for a cut frame and for an output that ended, and both
  say that the link left ahead of its end frame.
- Where bytes stand behind an end frame and the wait for the link fails too, the word is `frame`.
- A read of the output that fails behind the end frame reads `link`, as one that fails ahead of it does. The peer read
  no byte there, and it did not see the output end, so it commits no step.
- A refused `CommitStep` reads `host`. The words `call-*` name a refused provider call alone.
- `Cause::Turn` with the end `end_turn` is the refused document, since the check refuses such an end for its document
  alone. The set has no word `end_turn`.

**What writes no line of this set.** An ending with a step. An exit ahead of the wake context, which knows no task and
returns `Ended::NoStep`. A peer that hosts nothing writes the fixed line it wrote before: words out of their form, a
launch outside a test, a build with no runner. A failure of the peer's own process writes what the language's runtime
writes. A run that the worker ends stops the peer by a signal, and that peer writes nothing: such an ending is read from
the trace (limit L7 of #533).

**The set is whole once the ticket of the triage launch has landed.** The word `cut`, for the call cap of #523, enters
with the ticket whose peer runs that course. The words `unit` and `frame` gain the endings of a live launch with the
ticket of the session's unit.

**Who reads the line.** Under the child-process runner the peer's error stream is the null device, so a case is the one
reader today. The ticket of the configured service lets that stream through to the service's own. The link's error
stream and the program's stay at the null device.

**The sentences this decision narrows.** Each keeps its bytes where it stands.

- The companion of #509 (`docs/properties/wrapped-program-child-path.md` at `6e92a8f0`), section 2.14: "An ending with no step leaves no record of its cause, and a host that dies
  leaves the session standing until the program's next frame". The first half is ended for an ending of the peer's own
  behind the wake context. It stands for a run that the worker ends. The second half stands.
- `513-one-loop-reads-one-frame-at-a-time-and-one-refusal-ends-the.md`: "Behind a `CommitStep` that was sent, the
  input's end, a wire fault and `OutcomeUnknown` leave the step unknown to the peer, so `Ended::NoStep` says that the
  peer read no `Stepped` and does not say that no step stands." Now `Ended::NoResult` with the word `host` says it, and
  `Ended::NoStep` is an exit ahead of the wake context, where no step was sent. So the line's words "no result" say
  that the peer read no `Stepped`: behind the word `host` a step can stand.
- The companion of #533 (`docs/properties/triage-agent-deployment.md` at `6619c4b3`), section 2.9: "An ending with no
  step leaves no record of its cause: the landed runner starts a run's child with its standard error at the null device,
  and the fixed lines that #513's draft has the peer write go there." The peer writes the cause for its own ending behind
  the wake context; making the service a reader belongs to B-PR9b.
- Section 2.9, `frame` and `link`: "a frame out of its form, its bound or its order, or bytes behind an end frame; a
  live launch's first frame is `unit`'s"; "the link ended with no end frame". A cut or a failed read is `link`;
  observed bytes behind an end frame are `frame`. Section 2.9, `host`: "the peer's own input ended, or a request to
  the host failed". This includes a refused step or a reply of the wrong kind.
- Section 4.3, case 7.6: "`tod peer` as a child of the case, over a scripted link, once for each word of section 2.9".
  #546 acceptance 6 splits that check: the loop returns each ending it owns; the built peer's standard error is checked
  for one ending. The `cut` word belongs to the triage launch.
- EX-C18 of the companion of #533: "No line and no document of the link or the peer holds a byte of the program, and
  the program's error stream is dropped." It stands. The check reads: "`always`: each is one of the fixed texts (four
  lines of `Unstarted`, two of `Ended`, the usage texts, two documents)." The peer gains one line that is fixed but for
  the task's id and the word.
- The companion also names EX-V12 beside EX-C18: "Check (always): the health file is not rewritten; no record names
  the cause; no claim of that task is granted while the store's clock stands at or under its lease's expiry." The peer's
  line names its cause on standard error. The service's health file and the store's lease rules stay as stated.

**The cases of the drafts that change here,** each by its ending's word, all in `crates/tod/tests/start/peer_loop.rs`
and none under a judged prefix:

- `a_busy_call_is_asked_once_more_and_every_other_refusal_ends_the_session`
- `a_failed_turn_and_an_output_that_ends_with_no_end_frame_commit_no_step`
- `a_turn_or_a_document_that_the_check_refuses_commits_no_step`
- `every_refusal_but_busy_ends_the_peer_at_its_context_and_at_its_step`, at its step
- `a_frame_out_of_its_bound_and_bytes_behind_the_end_frame_end_the_session`
- `an_input_that_ends_in_place_of_the_steps_reply_ends_the_peer_with_one_step_sent`
- `every_other_reply_and_every_fault_of_the_wire_ends_the_peer_with_no_repeat`, through its helper `closes`, behind the
  context
- `a_link_that_does_not_start_and_a_wait_that_fails_send_no_step`
- `the_link_of_a_session_holds_the_test_variable_alone_and_the_null_device_as_its_error_stream`
- `the_built_peer_exits_0_behind_stepped_and_failed_where_its_input_ends_in_place_of_that_reply`, whose leg with no
  reply reads the line with the word `host` where it read an empty error stream
