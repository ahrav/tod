# `run_tool` and `ask_person` have bodies, and `jobs` and `job_log` join the verbs
Area: Kernel verbs

This entry closes "The reference kernel's verb bodies" where it keeps `run_tool` and `ask_person` at `NotBuilt`,
and the paragraph of "Fifteen verbs on one handle" on the unit test of the M0 contract's A6: that test leaves,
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
greatest limit, then the greatest handle, wins; with none usable, one `provision` for one sandbox term; the input
into the blob store of the task's compartment; a correlation id minted in the call; one commit whose one guard is
the fence, putting the task row with `exposed` true under the version read, the `Open` wait under absent, whose
deadline is the instance's limit, and the tool-call note under absent; then one `submit`. Every failure of a held
read, a provision or a blob put is `Unavailable`; a held read that fails is never read as no instance. A conflict
plans the commit again from a fresh lease check, and the held read, the provision, the put and the mint are made
once a call. After a commit that answers `Unavailable` the verb submits nothing. `New`, `Duplicate`,
`OutcomeUnknown` and every kind the kernel does not know return the id; `Unavailable` and `Refused` cancel the
wait as "A refused or unavailable submit is a second writer of `Cancelled` on a wait" says. The verb writes no
trace entry and retries nothing.

**`ask_person`**, after the lease check: the store's clock once, with `OutOfRange` where `now + QUESTION_TERM_MS`
or the note's id passes its range; the text's UTF-8 bytes into the blob store of the task's compartment; the
mint; one commit guarded by a check of the task row at the version read and the fence, putting the `Open` wait,
a question term ahead, and the question note, both under absent. It puts no task row, sets no fact and calls no
port but the two stores. A conflict plans again with the lease check. The answer is an intake event that carries
the id through a source of the task's compartment; the `read` that serves it sets `exposed`.

**`jobs`**, a host verb, commits nothing and reads no task row: an absent task gives an empty list. It pages the
task's `Open` waits to the end and reports, for each at whose derived tool-call id a note stands, the correlation
id, the note's `body` and the sandbox's probe of the job, ordered unknown, gone, live, then by id. **`job_log`**
commits nothing: after the lease check it answers `NotFound` for an absent wait, `WrongTask` for another task's
wait and `NotFound` for a wait with no tool-call note, each naming the key found absent but for a wait whose
creation time gives no note id, which names the wait's key; then it reads the sandbox's log, also of a settled
wait.

**A job's log carries its source.** By the lead's ruling on the tool-result rule, until the addition that settles
how a tool result reaches a prompt lands, a value of this unit that returns third-party text to a run carries its
source as data beside the bytes as stored, and no label, escape or prompt text is made here. So `job_log`
returns `JobOutput { job, bytes, next }`, the job's correlation id beside the bytes the sandbox holds and the next
offset, in place of the sandbox's `JobLog`. No body writes a record that marks an approval or a check as passed
from a run's text or a tool's output (rule S15).
