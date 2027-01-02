# Each decision of the host has a trace entry with its ground
Area: Kernel verbs

A decision is an answer by which the host refuses, holds or ends work on its own ground. A grant of a lease stands in the
task's row, a binding in the task's first entry, and a finish in the task's state, so none of them gets an entry here. Each
entry has the task's first entry as its `cause`, keys of stored rows as its `inputs`, no cost and no text. Its id follows from
its kind, its task and the value that the table names. `decided` of the kernel's module `entries` builds each.

| Kind | Put by | Class and code | `inputs` | Id from |
|---|---|---|---|---|
| `refused` | the worker, ahead of its one call of `answer` | denied by policy; the ground | the operation of a send | the run and the request's number |
| `send` | the same place | unavailable, `destination-unavailable` | the operation | the same |
| `wake` | the worker, where an error ends a wake ahead of its run | the error's class and a word for it | the task, and the operation or the wait that the failed call names | the lease's token |
| `restart-bound` | the commit of the stand's note | denied by policy, `restart-bound` | the note, the task | the note |
| `timeout` | the commit that stores the wait `TimedOut` | timeout, `timeout` | the wait | the wait |
| `cancel` | the commit that stores the task `Cancelled` | completed | the task | the task |

- **The grounds.** A send: `paused`, `no-chain`, `publish`, `held`, `envelope`. A model's or a provider's call: `paused`, `cap`,
  `authority`, `no-policy`, `wait-budget`. A tool call: `paused`. A request for an effect, a tool, a person or a step with effects
  beside an open wait: `reads-and-plans`. A finish: `evidence`, `protected-check`. The ground comes from the pass that judged.
  The public errors, the answers on the wire and what each verb writes where it refuses stay as they were.
- **Ahead of the answer.** The entry commits under the lease's fence alone. Where that commit's outcome is unknown, one read
  decides: the stored entry has to equal the one that was meant. Else the worker answers nothing and stops the run.
- **A failed wake** ends as before, whether or not its entry was stored. It has an entry where a call of another port than the
  record store failed, where the runner knew the id already, and where the host denied the wake its own rows or found one out of
  place. A lookup that fails ahead of a send again counts as an unavailable send.
- **The rig.** `ended_rows` asks the entry of each `TimedOut` wait and each `Cancelled` task that the engine saw `bind` make, and
  fails as `I11.W9`. `run_paths` judges the path of every entry of the table, one that names an operation among them. An entry of
  the first three kinds stands for no error of an operation under `I11.W6`. The edited-value case holds 19 edits, where file 803
  says 18.

These statements end; the rest of each file stands. File 138: "a denied action writes nothing" holds for the verb, and the
worker stores the denial. File 190 on the fields: its `outcome` now also says why the host refused or ended work. File 205 on the
verbs: "a settlement and a cancel put none", and that a cancel reads no store clock. File 205 on the errors: a denial and a
destination that answers "unavailable" have "no row and no entry". File 215 on the bound: the note's commit holds the note
alone. File 337: a stand keeps one note, and now one entry. File 527: "`cancel` puts `Task` and `Wait`". File 803: that a decision
of the host writes no entry, and that an entry in the form of an error that names an operation stays with `fact_paths`, which now
holds for an error that the ledger recorded on the operation.

Limits, each with the promise that it touches.
- A kill, a takeover or a deadline between an entry and its answer leaves a decision that the run never heard. No promise.
- A store that takes no entry costs the run its answer, and the run ends. No promise: the task is granted again.
- Each refused request costs one commit more, up to the 200 turns of a run. No promise.
- No decision, and no promise: a denied read, since a read changes nothing; a request that is malformed, too large, out of turn
  or names another task's row; a busy store; a run's deadline, its count of turns and a lost lease.
- A failed call of the record store, or one that lost to a peer, leaves no entry, also where the store answers the next call. A
  wake goes on past a failed submit or probe of a parked job, so the sandbox's error has none. For both this does not keep "each
  error has a trace entry".
- The pause that stops a model call behind its stored input is answered as an unknown outcome, with no entry. A claim or a
  binding that the pause holds back, and the pause itself, have none. For them this does not keep "each decision has a trace
  entry"; whether an operator's pause gets one, and with which root, is a question for the specification.
- `tod cancel` on a root whose store stands at form level 1 lands without its entry and says so. On a root that no start of this
  build has raised, this does not keep "each decision has its entry". Every build of that level is older than the first entry.
- Rows and stands of an earlier build have no entry, which tells them apart. A task with no first entry has a dangling cause.
  For such rows alone this does not keep the same words.
