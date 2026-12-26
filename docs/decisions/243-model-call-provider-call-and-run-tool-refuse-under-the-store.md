# model_call, provider_call and run_tool refuse under the store's pause
Area: Kernel verbs

Decision D7 of the specification in issue 239. `model_call`, `provider_call` and `run_tool` read the store's own
scope row ahead of their first effect and answer `KernelError::Paused` while it holds a pause time. Each checks that
row again in its checked commit, so a pause that commits behind the read also refuses. The three take the row through
`Kernel::unpaused_store` of the gate module, which reads it by `load_store_scope`, as `claim` does, and gives the
expectation that the commit checks: the version read, or absent. A failed read, or a row out of the store's own shape,
answers `Unavailable`. `claim` keeps its own lines.

| Verb | The first read | The checked commit |
|---|---|---|
| `model_call`, its charged twin and `provider_call` | in `Kernel::begun`, behind the lease read and the admission snapshot, ahead of the run's checkpoint and the quote | the `request` entry's commit in `Turn::admit`, behind the admission's guards and the absence checks |
| `run_tool` | behind the lease read and the check of the command's form, ahead of the clock read and the provision | the commit that stores the wait, behind the fence |

**The order of the answers.** For the two model verbs the lease's refusals, `Denied(Read)`, `TooLarge` and the
admission's `Contended` stand ahead of `Paused`. `Paused` stands ahead of the checkpoint's `NotFound` and `WrongTask`,
of `OverLimit` and of `Denied(Budget)`, so a paused call writes no budget alert. For `run_tool` the lease's refusals and
`Refused` stand ahead of it.

**What a refusal leaves.** At the first read: nothing is sent, quoted, reserved, provisioned or stored, and no id is
minted. At the commit: nothing is sent or submitted, and no `request` entry and no wait stands. A model verb then calls
the settle of its hold once, at nothing. `241-a-dead-run-s-hold-is-left-standing.md` says when that settle does not
apply and the hold stays.

- *The input of a model turn.* The hold's commit and the `input` commit check no row of the store. A pause that commits
  behind a model turn's first read and ahead of its `request` commit lets both apply, and the `request` commit refuses:
  nothing is sent, the settle is called at nothing and the `input` entry stands. There `model_call` answers `Paused`,
  its charged twin answers `OutcomeUnknown`, and the relay answers `Refused(OutcomeUnknown)`. A pause and its resume
  that both commit in that window read the same word: the `request` commit refuses on the row that moved, `model_call`
  answers `Contended`, and the twin answers `OutcomeUnknown`. The decision panel ruled so on 25 December 2026: with
  or without a resume the `input` stands and a retry repeats its bytes, so one word answers both. Every later prompt
  of the run holds the standing `input`. So a run that asks again with the same bytes behind the resume takes the next
  position, holds its bytes twice in the prompt and pays for both copies. Where `OverLimit`, `Denied(Budget)` or another
  refusal answers ahead of the `input` commit, no `input` entry stands. The ruling covers the store's pause alone:
  `Denied(Read)` behind the input reads `Denied`, as in landed code.
- *The body of a provider call.* Where the verb answers `Paused` behind its first read and ahead of its `request` entry,
  the relay's `map` gives `Denied`. No trace entry of the call stands, and the scope's spend row stands as the hold and
  its settle wrote it. The body's parts and the manifest stand as blobs that no row names, and a call again with the
  same body takes the same position and stores them under the same hashes.
- *The instance of a tool call.* An instance that `run_tool` provisioned and the input's blob may stand. The task's next
  tool call uses the instance until its limit, since no kernel code releases one. Where the pause outlasts the limit,
  `run_tool` answers `Unavailable` for that task behind the resume while `Compute::held` lists the instance, as "A call
  at the limit" of `81-run-tool-and-ask-person-have-bodies-and-jobs-and-job-log-joi.md` says.

**Behind a failed check.** A model verb reads the row again where its `request` commit reports a conflict on that row.
It answers `Paused` where the row holds a time, `Unavailable` where the row cannot be read, and `Contended` where the
row moved and holds no time. An earlier guard of that commit can fail together with a pause: a chain scope row that
moved, an absence check, or the task's version at the last attempt. The verb then answers `Contended` with no read of
the store's row, nothing is sent, and the next call reads the pause at its first read. `run_tool` plans its commit
again, as on every conflict: it answers `Paused` where the row holds a time and `Unavailable` where the row cannot be
read, and otherwise commits at the row's new version and serves the call. A plan that finds the task in another
compartment reads no store row and is made again. If the last commit conflicts on the store's row, `run_tool` reads
that row once more. A pause answers `Paused`, a failed read answers `Unavailable`, and an unpaused row answers
`Contended`. None of these outcomes stores a wait or submits a job.

**A second answer differs through the relay.** The relay calls the charged twin of `model_call`, which answers
`OutcomeUnknown` in place of `Contended` or `Paused` once the turn committed its `input` entry. So a `ModelCall` whose
request commit meets a row that moved and holds no time reads `Refused(OutcomeUnknown)`, though nothing was sent. The
specification's record PS-7 says `Refused(Busy)`. This follows the landed twin and adds no line for the difference.

**The boundary is the checked commit.** A model call whose `request` entry committed before the pause is sent, stored,
settled and released, and the settle and the release guard read no pause. A tool call whose wait committed before the
pause is submitted.

**The waking pass reads no pause.** A waking pass that submits a stored call again runs behind a granted claim alone,
and the claim's commit checks the store's row. So each claim granted before the pause allows one waking pass, which can
submit the stored calls of its one task again and cancel the wait of a lost call. The walk of parked calls has no claim
behind it, so it reads the row ahead of its first call, as
`288-a-stored-tool-call-whose-job-is-gone-is-served-again.md` says.

**The check joins the request commit alone.** The admission is shared with the input commit and the release guard, so a
check there would withhold a paid answer and lower the deepest chain. The deepest chain that takes a model turn or a
provider call stays 56 scopes. The request commit of `provider_call` now adds five entries to its admission, of the six
it has room for, and holds 63 of the 64 entries of a transaction at that depth.

**The store's pause alone (OQ10).** A pause time on a scope of the task's own chain refuses none of the three, as it
refuses no claim. The wider rule comes back with the first operator who pauses one scope and finds its runs still
calling. `ask_person` reads no pause.

**The tag.** The relay's `map` answers `Paused` with `RunRefusal::Denied`, and `Paused` reaches it where no trace entry
and no wait of the call stands. The tag keeps its sentence "The gate or the cap denied the call": the pause is read
through the gate's loader. Behind a model turn's committed `input` the charged twin hands `map` the error
`OutcomeUnknown`, which reads `RunRefusal::OutcomeUnknown`. In this state the pass's `turn.refused` reads
`OutcomeUnknown` and no longer names the pause, and the stored state is what tells it from a call whose outcome a
provider left unknown: the paused turn has an `input` entry and no `request` entry at its position, and a call that a
provider received has its `request` entry. An unreadable row answers `Unavailable`, which `map` gives as
`OutcomeUnknown`. There the tag says less than the kernel knows, since nothing was sent. Under an open wait a model call
that the pause refused starts the read-and-plan state, as every error of such a call does.

Three published sentences stop at a model turn's committed `input`:

- PS-10 of the catalog that issue 239 names, `docs/properties/forced-model-path.md`: "Through the relay a call that the
  pause refused reads `Refused(Denied)`, and the run goes on." Behind the `input` the call reads
  `Refused(OutcomeUnknown)`, and the run goes on there too.
- The last sentence of requirement R9 of issue 239: "The relay answers `Paused` with the tag `Denied`." Behind the
  `input` the relay answers the pause with the tag `OutcomeUnknown`.
- The Goal of issue 243: "Callers see three changes: the three verbs can answer `Paused`, and `Unavailable` for an
  unreadable store row; through the relay a paused call reads `Refused(Denied)`; and each call makes one more get, of
  the store's scope row, and its checked commit one more check." The second change stops there. The first and the third
  hold.

**The cost.** Each call makes one more get, of the store's row, and its checked commit carries one more check. A failed
check costs a model verb one further get. `run_tool` reads the lease and the store's row again ahead of each new plan of
its commit, so each conflict there costs two gets where it cost one.

**#72's blocking condition on a pause is met for the store's pause.** Ticket 215 stops the claims, and this change stops
the model and tool calls of a run that holds its lease.

## Sentences that end here

The landed files keep their bytes.

- `70-bind-and-the-dispatch-mark-honor-the-store-s-pause.md`: "No other verb reads a pause: intake, claims, steps,
  waits, effect requests, receipts, `reconcile`, `cancel_task` and `read` run as before".
  `186-the-denial-read-names-a-pause.md` narrowed it for `publish_denial` and ticket 215 for `claim`. The three verbs
  read the store's pause too. The rest of the list stands.
- `82-a-pause-stops-no-worker-in-this-increment.md`: "a run's model and tool calls go on under a pause". Under the
  store's pause a call is refused ahead of its checked commit. A pause on a scope of the task's own chain refuses none.
- `82-either-worker-entry-point-requires-pause-enforcement.md`: "Before either can land, a pause must stop worker claims
  and the run's model and tool calls." Both halves are met for the store's pause. "claims and the worker's relay
  continue as in the original decision" ended for claims with ticket 215, and ends here for the relay's model and tool
  calls under the store's pause.
- `215-claim-refuses-under-the-store-s-pause.md`: `map` holds `Paused` "in the arm that answers `RunRefusal::Invalid`",
  and "that arm is unreachable today". `Paused` stands in the arm of `Denied`, and the relay reaches it. Both sentences
  stand for `RestartBound`. "that half returns with the first run that makes one", of a run's calls, is answered here.
- `215-the-sentences-that-the-pause-and-the-bound-in-claim-end.md`: "the worker's relay continues as in the original
  decision", and "A run's model and tool calls under a pause return with the first run that makes one."
- `215-the-fourteen-cases-of-the-pause-and-the-restart-bound.md` names the unit case
  `map_sorts_the_two_refusals_of_claim_with_lease_held` for a sort "that no verb reaches". The case is now
  `map_sorts_a_pause_as_denied_and_the_restart_bound_with_lease_held`, and it reads `Paused` as `Denied`.
- `216-how-each-part-of-72-s-blocking-condition-is-met.md`: "the first peer that makes one returns to this question", of
  a model or tool call. The kernel now refuses such a call under the store's pause.
- `288-a-stored-tool-call-whose-job-is-gone-is-served-again.md`: the waking pass reads no pause "as `run_tool` reads
  none under a held lease". `run_tool` reads one. The waking pass reads none, and its claim's checked commit bounds it.
- `81-run-tool-and-ask-person-have-bodies-and-jobs-and-job-log-joi.md`: `run_tool` makes "one commit whose one guard is
  the fence". The commit also checks the store's row, and the pause read stands between `Refused` and the clock. "A
  conflict plans the commit again from a fresh lease check": each new plan also reads the store's row, and that read can
  answer `Paused` or `Unavailable`.
- `80-the-request-commit-admits-the-model-send.md`: "The input and request commits each require the lease token and the
  task and scope versions of the snapshot they rest on". The request commit also requires the store's row as read. "A
  moved scope row is `Contended` with no further plan": for the store's row, "Behind a failed check" gives the answers.
- `84-model-handoffs-check-the-task-and-scope-versions-together.md`: "the request entry's commit, made under the lease's
  fence, the task's version and a version check for each scope row of the chain, admits one send". That commit also
  checks the store's row, at the version or the absence of the first read. The `input` commit and the check ahead of the
  answer's release hold no such check.
- `84-a-zero-wait-budget-hands-the-kernel-no-limit-and-the-kernel.md`: "the lease and task-state check, the read grant
  over the task's scope chain, the run's checkpoint and the read of the run's history come first". The pause read
  stands between the read grant and the checkpoint. Under the store's pause such a call answers `Paused` ahead of any
  quote, and with no pause it is quoted and answered quiet as before.
- `242-provider-call-s-twin-returns-the-class-beside-the-outcome.md`: a limit of `None` refuses every quote as
  `OverLimit` "behind the checks of the lease, the checkpoint and the position". The pause read joins those checks ahead
  of the checkpoint, so under the store's pause such a call answers `Paused`.
- `241-provider-call-is-a-second-caller-of-the-model-access-port.md`: "there the request commit holds 62 of the 64
  entries of a transaction". It holds 63. That file foresees the entry: "a later check of the store's row makes five".
  "The verb reads the lease and takes the admission snapshot, requires the run's checkpoint", and "`begun` takes the
  admission and reads the run's checkpoint": the pause read stands between the two. "Its commit carries the fence, the
  admission's checks, and the absence of the position's `output`, `fault` and `late-output` ids": it also checks the
  store's row.
