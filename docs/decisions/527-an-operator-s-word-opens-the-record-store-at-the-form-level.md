# An operator's word opens the record store at the form level it finds, and a start alone raises it
Area: SQLite record store

This entry corrects "The store's form level is raised at open" (`190-the-store-s-form-level-is-raised-at-open.md`)
and "tod status judges a service's data directory as a start does and counts the spool"
(`370-tod-status-judges-a-service-s-data-directory-as-a-start-does.md`), and it completes one step of "One contract
transaction is one SQL transaction" (`37-one-contract-transaction-is-one-sql-transaction.md`). It also corrects one
sentence each of `305-a-root-has-one-owning-process.md`,
`419-the-tasks-at-the-restart-bound-are-a-third-due-entry.md` and
`491-tod-replace-spool-replaces-a-drained-spool-on-a-stopped-root.md`. The tables below quote each sentence. The six
files keep their bytes, and the rest of each stands.

*The level* is the form level of the record store's `meta` row. *The binary's level* is the core's `FORM_LEVEL`. *A
word* is `status`, `pause`, `resume`, `cancel` or `replace-spool`.

## The reason

Every open raised the store, and a word opened it by the same road as a start. So `tod status` of a newer binary
raised a stopped root's store that an older binary had served, and the older binary then refused every word and its
own start with `NewerFormLevel`. The raise now belongs to the service's start. Ahead of that start a word of the newer
binary leaves the level, so the older binary can start again under the condition of the next paragraph. Behind a start
that raised, only a copy of the store taken before the raise takes the earlier binary back, as
`190-each-record-kind-has-its-own-stored-form-level.md` says.

Over a store that no start has raised, the two binaries read each other's rows where their stored shapes and the values
they accept differ by raises alone. Until the end event of that entry two changes move no level that this rule could
keep: by its clause (b) a stored shape may change in place, and by its clause (c) a variant joins a stored enum, or a
new kind enters at level 1, with no raise. The earlier binary reads a body that holds a value it does not know as
damage.

## Two ways into a standing store

- **The raising open.** `SqliteStore::open` and `from_connection` keep their signatures and their conduct: they run
  the pending layout steps and raise a lower level. `stores::open`, `stores::open_on` and `setup::judge` call `open`.
  The service's start takes this road through `setup::set_up_named`. The loads and the drills take it too, each over a
  directory that it made at the binary's level.
- **The as-found open.** `SqliteStore::open_as_found` runs every check of `open` and calls no `migrate`. Where the
  layout is whole and the level is at or below the binary's, the handle stands at the level found and the open leaves
  the `meta` row's bytes. A store above the binary's level or layout is refused as `open` refuses it. The open empties
  a log that holds frames and syncs the store directory, as
  `277-open-and-from-connection-empty-a-log-that-holds-bytes-before.md` has it: that step belongs to the admission and
  writes no level.
- **A pending layout step** refuses the as-found open with the error that `migrate`'s last check gives for a store
  short of the binary's layout: `Failed` at "run the pending layout steps", class `Other`, code 0. The refusal comes
  ahead of the step that empties the log, so the main file and the log keep their bytes. A later `open` runs the step
  or refuses the store by `migrate`'s own checks, among them `PopulatedOlderLayout` for a store below layout 2 that
  holds a record and `LogBudget` for a step past its log budget.
- **The words.** `stores::open_as_found` and `stores::open_as_found_on` are the twins of `open` and `open_on`, and
  `setup::judge_as_found` is the twin of `judge`. `leased` calls the first, and `wire::judged` calls the last. So each
  word opens the record store as found, on a service's data directory and on a root of two stores. An earlier entry
  that names `stores::open` as a word's road (those of tickets 71, 220, 305, 370, 386, 392, 429 and 482 do), or
  `setup::judge` as the judgment of `tod status`, now means the twin.

## The put's refusal

A handle keeps the level that its open found or raised, and `SqliteStore::form_level` returns it. `commit` answers
`CommitError::Invalid` where a put's kind has a `RecordKind::level` above that level. The check stands behind
`Transaction::is_valid` and ahead of the first statement, so nothing of the transaction is applied and the handle
holds no fault. A handle at the binary's level refuses nothing by this check, since `FORM_LEVEL` is the highest level
of any kind.

`Invalid` leaves every record unchanged, as the port says, and it carries no kind and no detail. `Conflict` and
`Fenced` name a key and a task whose state differs from what the caller expected, and here no state does.
`Unavailable` would leave the outcome open, and a caller would read the store again to learn it. The port's file stands
as it is: its text on `Invalid` lists the causes that every adapter shares, and this one belongs to a handle of this
adapter below the binary's level.

Reads are the same on both handles: a body at level 1 reads filled, and a body above its kind's level is refused. A
read judges a body by its kind's level and not by the handle's, so a level 2 body under a `meta` row at level 1 reads.
No binary writes that pair; a case that lowers the `meta` row by hand makes it.

`status` puts `Note` where it raises an alert, and `SourceCursor` where it sets or empties the cursor's
`pending_alert_at`. `pause` puts `Scope` and `Note`, `resume` puts `Scope`, and `cancel` puts `Task` and `Wait`.
`replace-spool` puts no record. Each of those kinds stands at level 1, so each word lands over a store at level 1. A
later raise of one of those kinds makes the word's put over a lower store `Invalid`, and the change that makes it owes
that word a line of its own. The check compares a kind's level alone, so a put of a shape of clause (b) or a value of
clause (c) passes it.

## What changes for an operator

- A word raises nothing. `tod status` or `tod pause` of a newer binary leaves a lower store at its level, and the
  binary of that level opens the store and starts over it as before, where the word wrote no shape of clause (b) and no
  value of clause (c) that this binary does not read. Every store that a service of the default branch made stands at
  level 2, so the first store that this keeps is one that meets the next raise.
- A start commits a pending layout step and the raise inside its open of the stores. A later refusal of the same start,
  at the blob root, the spool, the sink, the registration or the listener, leaves that commit in place. So a copy that
  takes the earlier binary back is taken, with every connection closed, ahead of the newer binary's first attempt at a
  start.
- A word of a newer binary over a store with a pending layout step ends at status 1. Before this change the word ran
  the step and moved the store, or was refused by `migrate`'s own checks. On a service's data directory the start of the
  newer binary still does. A root of two stores has no start: a program that calls `stores::open` under the duties that
  its module states runs the step there, and that open also raises a lower level and can refuse the store by
  `migrate`'s own checks.
- Over a whole layout at a lower level a word ran the raise before this change and could be refused there, by a held
  write lock for one. It now opens at the level found. Beside a log that holds bytes its open still takes the write
  lock, to empty the log.
- The `store` line of `tod status` on a service's data directory prints the level found. The endpoint's `status`
  prints the binary's level, which its own start raised the store to. The layout on that line stays the binary's, since
  both opens return a handle over a whole layout alone.
- `tod version` prints the binary's level as before, so the two lines side by side tell whether a start will raise the
  store.

## The replaced sentences

Of `190-the-store-s-form-level-is-raised-at-open.md`:

| Landed sentence | How it reads now |
|---|---|
| The title, "The store's form level is raised at open" | It holds for the raising open: `open` and `from_connection`. The as-found open leaves the level. |
| "`validate` enters `migrate` where a layout step is pending or the `meta` row's form level is below the binary's." | `validate` does so for `open` and `from_connection` alone. For the as-found open it keeps a lower level and refuses a pending layout step. |
| "A fence counts a task row whose body is above the task kind's level as damage, unlike a read: the `meta` row read in the same transaction holds the binary's form level, and each raise of a kind takes the next form level, so a writer of such a body would first have moved that row above this binary's form level." | The `meta` row read in a commit's transaction holds the handle's level, which is at or below the binary's. A writer of such a body would have moved the row above the binary's level and so off the handle's level. The commit then stops at the comparison of the `meta` row, and the fence's rule stands. |
| "The rustdoc of `judge` keeps "since the `meta` row read in this transaction holds the binary's form level", which the paragraph above corrects, since the check refused its deletion." | That rustdoc now says "holds the handle's form level". |
| "The last check commits only where it finds the whole layout and the binary's level, and the handle takes the `meta` values of that check" | It holds for an open that migrates. An as-found handle takes the `meta` values of the one check that its open runs. |
| "`commit`, every read and the in-memory adapter keep their code." | `commit` gains the comparison of each put's kind with the handle's level. The reads and the in-memory adapter keep their code. |
| "A put of `Event` or `TraceEntry` writes level 2, a level 1 body of either kind keeping its bytes until a put writes the record again, and a put of each of the ten other kinds writes level 1." | It holds through a handle at level 2, with eleven kinds in the place of the ten, since `RecordKind::level` puts `Connection` at level 1 too. Through a handle at level 1 a put of `Event` or `TraceEntry` is `Invalid` and writes nothing. |
| "The step text "run the pending layout steps" stands in the open error's public field `step` for a `Failed` answer of the transaction's `BEGIN IMMEDIATE` or `COMMIT`, of a pending layout step, of the raise, and of a last check that finds the store short of this binary's layout or form level, also where no layout step was pending." | The same text also stands for an as-found open of a store with a pending layout step, which starts no `BEGIN IMMEDIATE`. |

Of `370-tod-status-judges-a-service-s-data-directory-as-a-start-does.md`:

| Landed sentence | How it reads now |
|---|---|
| "`tod status` on a service's data directory judges the root as the next start judges it" | It does, with two differences: a start raises a lower level and runs a pending layout step, where the word keeps the level and refuses the pending step. |
| "`wire::judged`, which builds without the listener's feature, resolves the path, reads the run's user once by `stores::run_user` (a failed read or resolution answers `stores: <data>: <the error>`), calls `judge` over the host's own functions and the system's clock, and then checks the registration by the start's own function with the empty publish set, as a start does." | `wire::judged` calls `judge_as_found`. The other steps stand. |
| "the refusal is the text that a start prints behind `tod serve: `" | It holds for a refusal of the checks that both run, and over a store at the binary's layout and level. Over a pending layout step or a lower level a start enters `migrate` and can refuse the store there, at "run the pending layout steps" or by `migrate`'s own checks. The word refuses the pending step and keeps the lower level, so the two lines can name different steps. |
| "The `store` line prints the binary's form level and the record store's layout." | The word's line prints the level found and the record store's layout. |
| "A passed open makes them the store's, since the record store's open returns a handle only at this binary's layout and form level." | A passed as-found open shows that the layout is the binary's. The level comes from the handle. |
| "`status` cannot show the level a store stood at ahead of the word, since the word's own open raised it." | `status` shows that level, since its open leaves it. |
| "`pause`, `resume` and `cancel`, and `status` on a bare store root, open as before." | They open through `stores::open_as_found`. |

Lines 153, 168 and 169 of that entry say the first of these again, and lines 185 and 186 the last. They read the same
way.

Of `305-a-root-has-one-owning-process.md`:

| Landed sentence | How it reads now |
|---|---|
| "the four commands open the stores as before" | They open the record store as found: the level stays, and a pending layout step is refused. |

Of `419-the-tasks-at-the-restart-bound-are-a-third-due-entry.md`:

| Landed sentence | How it reads now |
|---|---|
| "Each open of the record store by this binary commits the step, an operator command's open of a stopped service's root among them." | `open` and `from_connection` commit the step where `migrate`'s own checks pass. An operator command opens as found: it refuses a store with the step pending, and the store keeps its layout. |

Of `491-tod-replace-spool-replaces-a-drained-spool-on-a-stopped-root.md`:

| Landed sentence | How it reads now |
|---|---|
| "So the word judges a service's data directory as `tod status` and a start do" | It judges the directory as `tod status` does, through `judge_as_found`. A start raises a lower level and runs a pending layout step, where both words keep the level and refuse the pending step. |

Of `37-one-contract-transaction-is-one-sql-transaction.md`:

| Landed sentence | How it reads now |
|---|---|
| "The transaction is invalid, or `encode` refuses a put", the cause of `Invalid` in step 1 | A third cause stands behind these two in the same step: a put's kind has a level above the handle's. The handle stays usable and no lock was taken. |

## What stays open

- No word raises a store on purpose.
- The refusal of a pending layout step prints the adapter's own error. A text of its own comes with the next change
  that adds a layout step.
- A start and a word take the lease of the data directory, so neither opens a store that the other holds. A program
  that opens the store beside them and raises the level changes the `meta` row. A commit on the older handle
  quarantines it when it compares that row with the handle's level. A put above the handle's level returns `Invalid`
  before the comparison and leaves the handle usable.
