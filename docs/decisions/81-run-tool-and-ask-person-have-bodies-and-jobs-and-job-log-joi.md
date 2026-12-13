# `run_tool` and `ask_person` have bodies, and `jobs` and `job_log` join the verbs
Area: Kernel verbs

This entry closes "The reference kernel's verb bodies"
(`docs/decisions/11-the-reference-kernel-s-verb-bodies.md`) where it keeps `run_tool` and `ask_person` at
`NotBuilt`, and the paragraph of "Fifteen verbs on one handle" on the unit test of the M0 contract's A6; its words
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
the task's key, `TaskCancelled` whatever the token, then `LeaseLost` or `NotLeased` from the fence. The two verbs
then refuse a task that is not `Running` with `IllegalTransition`; `job_log` has no state test.

**`run_tool`**, in order: the lease check, then `Refused` for an input that is empty or not of version 1; the
store's clock, read once as `now`, with `OutOfRange` where `now + SANDBOX_TERM_MS` or a note id at `now` passes
its range; `Compute::held` of the task, where an instance is usable while `now` is before its limit and the
greatest limit, then the greatest handle, wins; with none listed, one `provision` for one sandbox term, and with
one listed and none usable, `Unavailable` with no provision, as "A call at the limit" below says; the input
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
`Compute::held` lists an instance of the task and none is usable, `run_tool` provisions nothing and answers
`Unavailable`, with no blob, no wait, no note and no submit. Once the backend has ended the instance and `held`
lists none, the next call provisions anew. The kernel still releases no sandbox. This amends the issue's limit
case, by the lead's ruling behind the decision panel's answers on the review's findings: in
`sandbox_has_owner_limit_and_release`, at the limit with no reap, `held` still lists the instance and `run_tool`
is refused with no second instance and no new job; behind the reap it provisions a second.

**`ask_person`**, after the lease check: the store's clock once, with `OutOfRange` where `now + QUESTION_TERM_MS`
or the note's id passes its range; the text's UTF-8 bytes into the blob store of the task's compartment; the
mint; one commit guarded by a check of the task row at the version read and the fence, putting the `Open` wait,
a question term ahead, and the question note, both under absent. It puts no task row and sets no fact. It reads
the store's clock for the wait's creation time and deadline, mints the id from the worker's clock and one entropy
draw, puts the text in the blob store and commits through the record store; it calls no sandbox, no compute and
no destination, and it sends nothing to a person. A conflict plans again with the lease check, and each plan
checks the task's compartment as `run_tool`'s does. A commit that answers `Unavailable` returns no id, and the
question's wait and note may stand: the commit is atomic and its outcome unknown, and asking again is a new
question. The answer is an intake event that carries
the id through a source of the task's compartment; the `read` that serves it sets `exposed`.

**`jobs`**, a host verb, commits nothing and reads no task row: an absent task gives an empty list. It pages the
task's `Open` waits to the end and reports, for each at whose derived tool-call id a note stands, the correlation
id, the note's `body` and the sandbox's probe of the job, ordered unknown, gone, live, then by id. It keeps one
page of waits and the matching reports while it reads. A report's presence is one probe's answer and settles no
wait: a call whose wait is `Open` is not made again, whatever its probe reads, and a call whose wait timed out or
was cancelled may be made again, as a new call with a new id; behind a timeout the new call is refused
`Unavailable` until the backend has ended the instance of the first, as "A call at the limit" says. **`job_log`**
commits nothing: after the lease check it answers `NotFound` for an absent wait, `WrongTask` for another task's
wait and `NotFound` for a wait with no tool-call note, each naming the key found absent but for a wait whose
creation time gives no note id, which names the wait's key; then it reads the sandbox's log, also of a settled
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
`run_tool`'s cancel for a wait that another task holds. `OutOfRange` also answers `run_tool` and `ask_person`
where the store time passes a call note id's range or the store time plus the call's term passes the largest
time, and the mint where the worker's clock passes an id's range.
