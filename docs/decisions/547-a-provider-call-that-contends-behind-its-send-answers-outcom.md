# A provider call that contends behind its send answers OutcomeUnknown
Area: Kernel verbs

`Kernel::provider_turn`, the one body of `provider_call` and of its charged twin, hands a body to
`ModelAccess::forward` once and then closes the turn. Where `Turn::close` answers `Contended` behind that send, the
turn now answers `OutcomeUnknown`. Every other answer keeps its value.

**Where the `Contended` comes from.** Behind the settle an answer takes the release guard, `Turn::admit_reply`. Where
the guard's check-only commit conflicts, the guard reads the lease again through `Kernel::running` and returns that
read's error as it is. `Kernel::fenced`, inside that read, answers `Contended` where the read finds a token other than
the lease's and the fenced commit that follows conflicts on the task's version. It would also answer so where that
commit applied, which takes one version of a row with two tokens, and no store that keeps its contract gives that. By
reading, no other line behind the send answers `Contended`: the guard turns the `Contended` of its fresh admission into
`OutcomeUnknown` itself.

**No schedule of the kernel's own verbs is known to reach it.** The commit checks the fence ahead of the version, and a
token only rises. So a read that finds another token meets a fence that refuses, and the answer is `LeaseLost`. The
cases plant the answer with raw puts, which stand for an edited store:

1. inside `forward`, the task's row is written again under the same token, so the guard's commit conflicts;
2. ahead of the next get of that row, it is written with the token's successor;
3. ahead of the next commit, it is written with the lease's token again, so the fence passes and the version conflicts.

**The end taken.** The ticket allowed this conversion, or a case that shows that no schedule reaches the answer. A
peer that repeats a call on `Busy` would pay for a second call, and that costs more than a line that no known schedule
reaches. A case can plant the answer and so hold the line.

**What decides is the send.** The conversion reads whether `forward` was called. `Contended` ahead of the send, such as
that of a refused request commit, stays `Contended` with the hold settled at nothing: nothing was sent, the relay
answers `Busy`, and a repeat is correct. The charge does not decide. An answer that costs nothing was sent all the
same, and its call answers `OutcomeUnknown` too. `LeaseLost`, `NotLeased` and `TaskCancelled` pass unchanged on both
sides of the send, and `Paused` is answered ahead of it alone.

**What stands behind such a call.** One `request` entry, one entry with the answer's bytes and cost, and the charge on
the scope's spend row. The conversion changes none of it. The answer's entry is an `output`, or a `late-output` in a run
that mixed the two model verbs, as `241-provider-call-is-a-second-caller-of-the-model-access-port.md` has it, and a hold
whose settle does not apply stands as `241-a-dead-run-s-hold-is-left-standing.md` says. The twin returns the charge
beside the error, so a run with an open wait counts it against its wait budget. No byte of the answer reaches the run.

**What the relay reads.** No line of the relay changes. Its `map` gives `OutcomeUnknown` as the refusal
`OutcomeUnknown`, "The call may have committed.", where it gave `Busy`, "Contention stopped the call before it
committed.". The pass's `turn.refused` reads `OutcomeUnknown`, and the run goes on.

**Where the conversion stands.** In `provider_turn`, which the twin alone calls, so the public verb and the relay read
the same answer. In the public verb alone it would miss the relay, which calls the twin. In `Turn::admit_reply` it would
change `model_call` too.

**What stays.** The public `model_call` returns `Contended` from the same lease read. Its charged twin, which the relay
calls, already answers `OutcomeUnknown` there, since the turn's `input` entry stands by then.

**The cases** stand in `crates/tod-kernel/tests/acceptance_p5_takeover.rs` under `acceptance::p5`:

- `a_lease_read_that_contends_behind_a_provider_send_reads_outcome_unknown` plants the schedule through the relay, under
  an open wait. It reads the refusal, the entries, the settled charge and one send. At a wait budget of 584,000, the
  remaining 356,000 covers the next quote exactly. At 583,999, the next call is `Quiet` and sends nothing.
- `a_lease_read_that_contends_behind_a_free_provider_send_reads_outcome_unknown` plants it through the relay behind an
  answer that costs nothing.
- `contention_alone_reads_outcome_unknown_behind_a_provider_send` calls the public verb. The schedule reads
  `OutcomeUnknown`, a cancel inside the send `TaskCancelled`, a holder cleared there under its token `NotLeased`, and a
  task that waits there under its token `IllegalTransition`.
- `a_lease_read_that_contends_behind_a_model_send_reads_contended` calls the public `model_call` under the schedule. It
  reads `Contended`, one send and the output's cost settled, so a conversion in `Turn::admit_reply` fails it.

The landed cases of `crates/tod-kernel/tests/acceptance_p5_model.rs` hold the other side: `Contended` ahead of a send.

**The sentence this line now holds.** `241-provider-call-is-a-second-caller-of-the-model-access-port.md` says of the
returns behind the send: "Behind the send every return settles by the outcome's charge, which is 0 for five of the
seven fault classes, and none answers `Contended`." Its last clause was untrue of the guard's lease read over an edited
store. The code now holds it for every return.
