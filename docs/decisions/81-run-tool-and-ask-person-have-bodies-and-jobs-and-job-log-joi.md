# `run_tool` and `ask_person` have bodies, and `jobs` and `job_log` join the verbs
Area: Kernel verbs

This entry closes "The reference kernel's verb bodies"
(`docs/decisions/11-the-reference-kernel-s-verb-bodies.md`) where it keeps `run_tool` and `ask_person` at
`NotBuilt`, the sentence of "`propose_change` refuses every target"
(`docs/decisions/63-propose-change-refuses-every-target.md`) that the two verbs alone stay `NotBuilt`, and the
paragraph of "Fifteen verbs on one handle" on the unit test of the M0 contract's A6; its words
on the two verbs staying `NotBuilt`, and the verb counts of earlier entries such as
`docs/decisions/57-lease-renewal-the-work-queue-the-wake-context-and-a-cancel-t.md`, no longer hold: that test leaves,
the two stubs leave `tasks/` and `ledger/`, and `KernelError::NotBuilt` stays with no verb that returns it. The
two bodies and two new verbs stand in the kernel's module `tools/`, with their signatures as the M0 contract
gave them:

| Module | Verb | Takes | Returns |
|---|---|---|---|
| `tools/` | `run_tool` | `&Lease`, `ToolRequest` | `CorrelationId` |
| `tools/` | `ask_person` | `&Lease`, `Question` | `CorrelationId` |
| `tools/` | `jobs` | `TaskId` | `Vec<JobReport>` |
| `tools/` | `job_log` | `&Lease`, `CorrelationId`, `from: u64`, `max: usize` | `JobOutput` |

**The lease check.** `run_tool`, `ask_person` and `job_log` refuse as `renew` does, in its order: `NotFound` of
the task's key, `TaskCancelled` whatever the token, then `LeaseLost` or `NotLeased` from the fence; `NotLeased`
also answers an equal token that no claim grants, by `81-a-lease-token-that-no-claim-grants-is-notleased.md`.
The two verbs
then refuse a task that is not `Running` with `IllegalTransition`; `job_log` has no state test.

**`run_tool`**, in order: the lease check, then `Refused` for an input that is empty or not of version 1; the
store's clock, read once as `now`, with `OutOfRange` where `now + SANDBOX_TERM_MS` or a note id at `now` passes
its range; `Compute::held` of the task, where an instance is usable while `now` is before its limit: with one
listed at or past its limit, `Unavailable` with no provision, as "A call at the limit" below says; else the
greatest limit, then the greatest handle, wins, and with none listed, one `provision` for one sandbox term; the input
into the blob store of the task's compartment; a correlation id minted in the call; one commit whose one guard is
the fence, putting the task row with `exposed` true under the version read, the `Open` wait under absent, whose
deadline is the instance's limit, and the tool-call note under absent; then one `submit`. Every failure of a held
read, a provision or a blob put is `Unavailable`; a held read that fails is never read as no instance. A conflict
plans the commit again from a fresh lease check, and the held read, the provision, the put and the mint are made
once a call. Each plan checks the task's compartment: a plan that finds the task in a compartment other than the
one that holds the call's blob commits nothing and the next plan reads afresh, so the call commits only where a
later plan finds the first compartment again, and otherwise ends `Contended` once its plans are spent, with no
wait, no note and no submit. `Contended` here means the call's plans ended without a commit. A call whose every
plan conflicted answers `TaskCancelled`, `LeaseLost` or `NotLeased` where a fresh lease check finds one, and
`Contended` otherwise; `ask_person` answers the same way. After a commit that answers `Unavailable` the verb submits nothing. `New`, `Duplicate`,
`OutcomeUnknown` and every kind the kernel does not know return the id; `Unavailable` and `Refused` cancel the
wait as "A refused or unavailable submit is a second writer of `Cancelled` on a wait" says. The verb writes no
trace entry and retries nothing.

**A call at the limit.** The backend ends an instance on its own clock, and a tool wait times out on the
store's. A timed-out wait therefore shows that the store's clock reached the instance's limit and leaves open
whether the backend has ended the instance: the job of the timed-out call may still run in it. So while
`Compute::held` lists an instance of the task at or past its limit, `run_tool` answers `Unavailable` ahead of
its choice among the instances, whether or not `held` lists a usable instance beside it: it provisions nothing,
with no blob, no wait, no note and no submit, so a call made again behind a timeout runs in no other instance
while the first call's instance stands. Once the backend has ended that instance, the next call takes the usable
instance with the greatest limit, then the greatest handle, and provisions anew where `held` lists none. The
kernel still releases no sandbox. The in-memory compute reads no
clock and ends an instance by `release` or by its control `reap` alone, so over that adapter a task's calls stay
refused past the limit until one of the two runs; the binary wires that adapter and calls neither verb in this
increment. This amends the issue's limit
case, by the lead's ruling behind the decision panel's answers on the review's findings: in
`sandbox_has_owner_limit_and_release`, at the limit with no reap, `held` still lists the instance and `run_tool`
is refused with no second instance and no new job; behind the reap it provisions a second.

**`ask_person`**, after the lease check: the store's clock once, with `OutOfRange` where `now + QUESTION_TERM_MS`
or the note's id passes its range; the text's UTF-8 bytes into the blob store of the task's compartment; the
mint; one commit whose one guard is the fence, putting the task row as the lease check read it under the version
read, the `Open` wait, a question term ahead, under absent, and the question note under absent. The put changes
no field of the task row and sets no fact; it moves the row's store version by one, as "A commit that stores an
`Open` wait puts the task row" below says. It reads
the store's clock for the wait's creation time and deadline, mints the id from the worker's clock and one entropy
draw, puts the text in the blob store and commits through the record store; it calls no sandbox, no compute and
no destination, and it sends nothing to a person. A conflict plans again with the lease check, and each plan
checks the task's compartment as `run_tool`'s does. A commit that answers `Unavailable` returns no id, and the
question's wait and note may stand: the commit is atomic and its outcome unknown, and asking again is a new
question. The answer is an intake event that carries
the id through a source of the task's compartment; the `read` that serves it sets `exposed`.

**A commit that stores an `Open` wait puts the task row.** A finish reads the task's open waits and then puts
the task row under the version it read. A question whose commit only checked that version left it as it was, so
it could commit between a finish's plan and the finish's commit and leave a `Done` task beside an `Open` wait.
`ask_person`'s commit now puts the task row as the lease check read it, under that version and in place of the
check, as `request_effect` does for a new operation and as `run_tool`'s commit already did. A finish planned
before that commit conflicts on its own put of the task, plans again, finds the open wait and is refused
`IllegalTransition`; a question or a tool call planned before a finish's commit conflicts, plans again and is
refused the same way, since its task no longer runs. This changes the issue's sentence that the task row keeps
its version across `ask_person`, by the lead's ruling behind the decision panel's answers on the review's
findings: the row's contents stay, and its store version moves by one. Issue 156 rules the same for
`register_wait`. The store refuses a transaction that checks a key it puts, so the fence is the commit's one
guard and is judged before the put: a cancel that lands between the question's plan and its commit fails the
fence. `ask_person` then answers `TaskCancelled` where a fresh read finds the task cancelled, as `renew` does,
and `LeaseLost` otherwise, so each answer the check gave stands. By the store's rule for a put under the last
version, a question on a task row at store version `u64::MAX` conflicts on every plan and answers `Contended`;
no case runs that row.

**`jobs`**, a host verb, commits nothing and reads no task row: an absent task gives an empty list. It pages the
task's `Open` waits to the end and reports, for each at whose derived tool-call id a note stands, the correlation
id, the note's `body` and the sandbox's probe of the job, ordered unknown, gone, live, then by id. It keeps one
page of waits and the matching reports while it reads. A report's presence is one probe's answer and settles no
wait: a call whose wait is `Open` is not made again, whatever its probe reads, and a call whose wait timed out or
was cancelled may be made again, as a new call with a new id; behind a timeout the new call is refused
`Unavailable` until the backend has ended the instance of the first, as "A call at the limit" says. **`job_log`**
commits nothing: after the lease check it answers `NotFound` for an absent wait, `WrongTask` for another task's
wait and `NotFound` for a wait with no tool-call note, each naming the key found absent but for a wait whose
creation time gives no note id, which names the wait's key; then, under the grant and the recheck that
`81-job-log-authority-and-waking-a-parked-tool-caller.md` states, it reads the sandbox's log, also of a settled
wait.

**A job's log carries its source.** By the lead's ruling on the tool-result rule, until the addition that settles
how a tool result reaches a prompt lands, a value of this unit that returns third-party text to a run carries its
source as data beside the bytes as stored, and no label, escape or prompt text is made here. So `job_log`
returns `JobOutput { job, bytes, next }`, the job's correlation id beside the bytes the sandbox holds and the next
offset, in place of the sandbox's `JobLog`. No body writes a record that marks an approval or a check as passed
from a run's text or a tool's output: a step that needs an approval or a check is refused until the host's own
record shows it passed, and the approver or the checking system fills that record, never the run.

**Causes the verbs add to existing variants.** `NotFound` from `job_log` names a wait that stands where the
wait's creation time gives no call note id. `WrongTask` also answers `job_log` for another task's wait, and
`run_tool`'s cancel for a wait that another task holds. `Denied(Read)` also answers `job_log` where the task, the
wait and the note do not share a compartment or the task's chain does not grant that compartment's read, and
`Contended` where each of its attempts found a changed version and a fresh lease check finds the lease held.
`Unavailable` also answers `run_tool` where `held` lists an instance at or past its limit. `OutOfRange` also
answers `run_tool` and `ask_person`
where the store time passes a call note id's range or the store time plus the call's term passes the largest
time, and the mint where the worker's clock passes an id's range.
