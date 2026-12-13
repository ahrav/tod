# Two facts on the task record what it took in and what it read
Area: Tasks, ledger and gate

This entry extends "The nine records keep one plain form, frozen at the seal" and answers "The rules that keep
stored bytes stable", as decision 13 of the specification of packages 3, 4 and 6 (#52) has it by the decision
panel's ruling. `Task` gains `exposed: bool` and `read_private: bool`, in that order, after `lease_expires_at` and
before the four common fields. `Task::new` keeps its five parameters and sets both to `false`. The stored form
follows the struct and stays at level 1: a task stored before this change does not decode after it, which the
stored-bytes entry allows until the first store that outlives a test run, and the goldens `task_plain` and
`task_full` take their new bytes beside this entry, with both facts true in the full one. A field added at level
1 stands before the common fields, and a field added at a later level still stands after `schema_version`; the
record module's text says so.

`exposed` records that the task took in untrusted content and `read_private` that it read data of a compartment
other than its own. No kernel commit lowers either: every put of an existing task starts from the row the verb
read, so a claim, a renewal, a cancel and a takeover keep both. `bind` stores `exposed` true on the task it makes
from an event; a task that `bind` returns for a wait keeps its row, and the `read` that serves the completion
sets the fact.

This entry replaces the sentences on `read` of "The reference kernel's verb bodies" that end with a served
record. The closure of a served record is the record and, for a note, every row its citation walk loads. `read`
owes `exposed` where the closure holds an event, of any source, kind, status and binding, or a claim with
`untrusted_origin` true, in any state. It owes `read_private` where a closure row's `compartment` differs from
the `compartment` of the actor's task row: private is every compartment but the task's own. A scope row that a
read names or a note cites counts by its own compartment; the scope chain the read walks is no part of the
closure. Which data sits in which compartment is the owner's.

`read` judges, compares the versions it read, commits the owed facts that the row lacks in one put of the task
row under the version the pass read, and only then returns the record. The put carries no fence and guards no
scope and no walked row, so the rule holds for an actor in every state and with no lease, and the fact commit
stands beside the receipts of the build plan's rule 8 as a commit that a lost lease does not stop. Both facts go
in one put when both are new. A denied read and a read whose facts the row already holds commit nothing, so a
task costs two fact commits at most. A conflict of the fact commit starts a fresh pass and counts toward the
eight attempts, after which `read` returns `Contended`; any other failure of that commit returns `Unavailable`.
Either way nothing is served. A stored fact with no served record is legal and fails closed.

The facts stand in the row whose version the dispatch mark checks, so a private read committed between a
dispatch's admission and its mark fails that mark, and "Allow, block and defer at the dispatch mark" judges them.
They do not pass to another task, and a wait or an operation that one task stores is served to another task of
its compartment with no fact; the specification leaves that open as its OQ7.
