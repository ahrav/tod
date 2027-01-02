# A stored task that does not decode is passed by, named and set aside by tod cancel
Area: Service

One task's row whose body `decode` refuses stopped every claim of the service with no line: the page that held it failed whole.
From this change such a row stops its own task alone. The service names it, `tod check` lists it, and `tod cancel` sets it aside.
Such a body is damaged, or of a form level above the binary's.

## The two reads

`RecordStore` gains two provided methods over `TaskRow`, which is `Sound(Versioned)` or `Undecoded { id, version }`. `task_row`
reads one task, and `due_tasks` one page of `ClaimableFrom` or `AtRestartBound` with each row's time. The SQLite store judges
the key, the version and both time cells ahead of the body, and decodes the body once. A body above `MAX_BODY_LEN` counts as
one that `decode` refuses, and no read of the two holds it whole. A bad cell, or a body that decodes to another key or another
time of the page, quarantines. A body that `decode` refuses beside sound cells is an `Undecoded` row and quarantines nothing. The
kernel judges a page whole, each decoded row's time under the index included, and notes an id after that.

The answers of `get`, `scan`, each paged read and the fence stay. A caller of those holds a record or an error, and an error
says nothing of the key. Damage that a caller cannot name has to stop the handle, or it goes unseen.

The kernel and the two reads of a launch load a task by `task_row`. An `Undecoded` row is `Unavailable` in the kernel and refuses
the launch. No authority, state or owner is read out of it. The walks that pass it by are the claimable page, the kept tasks,
the retiring of a cancelled task's events, the restart alerts, the unheld alerts and the clearing of dead holds. Where a claim
answers `Unavailable`, the worker reads the row again, and goes on to the next task only if that read shows it undecoded.

## The three places that name it

- *A line* of the service, at the first read that holds the id and at the first that lets it go:
  `records: task <id> does not decode and is passed by: its event waits until the task is cancelled`, and
  `records: task <id>: the service no longer reports it as undecoded`. The document stands ahead of the lines. The lines of one
  pass share one deadline of five seconds, which is asked ahead of each write: a write that has begun can end later, also on a
  regular file. A task's line that fails is said again at the next period that finds the change, so it stands twice where the
  first write ends late, and not at all where the change is undone. A held compartment's line that fails is said at the next pass.
- *The health document,* at `v` 1: `degraded` with `task_undecoded`, and while an id is held, whatever the reason,
  `"undecoded":{"store":"records","count":<n>,"tasks":[<up to 2 ids>]}`. `count` is the number of all held ids.
  The first reason that holds is shown: `source_refuses_posts`, `log_pass_held`, `task_undecoded`, `operations_unheld`.
- *`tod check`,* the full list: a line `check task=<id> undecoded pending=<yes|no>` for each row, on standard output, with `yes`
  where a pending event is bound to the task, or completes an open wait of it: one of its compartment, bound to no other task.
  A wait under another key than its body's or at a version below 1 is none. The members `tasks_undecoded=<n> pending_undecoded=<m>`
  end those of each class and of a whole root. Above 0, `m` refuses the root at status 1 with `class=task` ahead of every other
  class, and with the ids of at most two such tasks. The counts of the reads that ran to their end stand beside it: a class of the
  first three ends the word ahead of the fourth, and its two counts are absent then, as where the fourth ends early. Where no event
  waits on such a row, the fourth's reason stands as `not judged`, and the tasks' lines beside it. A task's row is
  `not judged: a stored body`, with or without a sender's record, at a version below 1, a body cell that is no blob or a time of
  another length, and where its body has another key or time: it can close the store's handle.

The worker and the loop's read of the alerts share one set, which takes each task that any of their loads meets undecoded.
So a parked one is named too once its completion is served. In the period of its alerts the loop looks at the ids again in
their order, one at least, and starts no look behind one second. The next period begins behind the last id looked at. One
reading over 4,096 held ids took 29 ms for all of them (aarch64, a release build). Where one second does not suffice for a set, an
id waits over several periods, where item 4 has each looked at in one: this does not keep that. An id is named once an open wait
or a pending event names the task, and let go by the next look at it if the row decodes or neither does. A failed look keeps it.

## Set aside

Each plan of `Kernel::cancel`, and so of `cancel_task`, reads the root first. For an undecoded root it cancels the open waits and
then marks each bound pending event `Handled`, in commits of at most 63 puts beside the check `Expect::Undecoded`: the row stands
at the version that was read, and its body still does not decode. So a mend behind that read is judged anew, also one of the bytes
alone, and the last plan reads the row again. A commit ahead of a mend stands: where the mended task is done, the word says that
the cancel may stand in part. Ahead of the events each plan reads the task's waits by `WaitTask`, page by page, up to the first
`Open` one. Where the row is mended by then, or the index lists a wait, it begins anew. Else that wait's `open_wait_task` cell is
null: the word moves no event and ends at status 1 with `an open wait of the task stands`, ahead of the next refusal. A page that
fails is a failed cancel. A sound task's cancel has no such look. By invariant I3 an event whose correlation id names no settled
wait stays pending, and the word ends at status 1 and says so. No shipped source sends one, and box 5 is not kept there. Else it
prints `task id=<id> state=undecoded` at status 0. A second call changes no row. A sound body that breaks behind its cancel is
status 1. Each verb that adds an open wait refuses an undecoded task. The take-in binds a completion with no load of the task and
marks it `Handled` by a second commit. Where that fails, by a lost payload or a failed read, the event stays pending until a later
take-in or a second cancel. A completion of one of its waits that is bound to no task stays pending until a take-in of a start
reaches it, and `tod check` counts it for no task. On a stopped root box 5's "No event is pending" is not kept.

Set aside is a derived state: no open wait and no pending event names the task. Their rows stay, cancelled and handled. A stored
state needs a body to be written, and the row's own bytes are the only evidence of what broke. Three acts do not keep them: the
cancel of a sound task, a claim and the settlement of a wait each write the row back at the version read, over bytes broken since.

## Limits

- A job that the task had submitted runs on, and its result is taken in. A hold of spend that its run left stays reserved. An
  operation that was sent may have been carried out. A child keeps its state. Box 5 names none of these, and the row tells none.
- A bad task with no pending event and no open wait has no line of the service. Nor has one that a paused service did not meet: it
  reads a bounded count of pending events a step, and the waits due. Nor has one whose one open wait has a null `open_wait_task`
  cell: the cancel tells it. `tod check` names each. This does not keep box 4, nor item 4's "no open wait names it".
- A task set aside that had an entry in the claimable index keeps it, and each walk passes over it. Box 1 stands.
- The cancel of a parent ends at a child that does not decode, as before, and that of an undecoded task at a wait that does not,
  also a settled one. Damage there quarantines the handle. This does not keep box 5. No shipped code makes a child task.
- `tod check` with a sender's record refuses such a root, as before: with `class=task`, or, where no event waits, as `not judged`
  with `a stored project` where that holds and else with `a stored body`. Box 5's pass of the word this does not keep there.
- A body that breaks between a run's lease read and fenced commit ends the service as damage of the guard: this does not keep the
  goal that it stops its own task alone. `Kernel::next_work`, which no service calls, ends at one, so item 3 is not kept.
- On a root at form level 1, which no start of this build has raised, the store takes no event (`RecordStore::takes`). The word
  writes nothing for a task that a pending one is bound to, and its line has the act: a start raises the root, and the same word
  then sets the task aside. Until then box 5 is not kept. A task with open waits alone, all in the index, is set aside there too.
- The line `alert kind=unheld` of a task leaves also where the task's own body breaks, since that read of the alerts passes the
  task by. The payload stays lost, and the service names the task as undecoded.
- Three states stand as on the default branch, for a later ticket. `tod check` reads as whole a root where a completion names an
  open wait at version 0, with `pending=no` for its task, or where a task's `child_of` cell is not its body's parent. That wait's
  take-in and the cancel of the task in that cell then close the handle. A bad task whose one event completes a settled wait, its
  payload lost, behind 64 pending events of its source, has no line behind a start. Item 6's "full list" and boxes 4 and 5 fail there.

## The sentences this ends or narrows

- `71-the-command-line-its-exit-statuses-and-its-lines.md`: "`cancel <task>` calls `cancel_task`, then reads the task and prints its line; an absent and a `Done` task leave standard output empty and the store unchanged, and an already `Cancelled` task exits 0." It calls `cancel`, and prints a task set aside from that answer, with no read behind it. The rest holds for a task that decodes.
- `71-the-cancel-walk-processes-each-task-once.md`: "`cancel_task` keeps the set of tasks it has visited and skips a task it meets again, so a parent cycle that stored rows hold ends the walk, with every task it reached `Cancelled` or `Done`." A root set aside keeps its row, and the walk ends at it.
- `82-a-seeking-pass-reads-behind-a-full-page-of-refused-claims.md`: "Each seeking pass reads one page of `ClaimableFrom` at the worker's page limit through `due_page` of `crates/tod-kernel/src/worker/inbox.rs`" and "`due_page` judges the page against the store's contract, as it judges the due page, and the pass claims in listed order." `Kernel::due_tasks` reads and judges that page, by the same `in_contract`. `82-the-take-in-refuses-a-page-outside-the-port-s-contract.md`: "The due walk reads its page through `due_page` of `crates/tod-kernel/src/worker/inbox.rs`, which reads the store's clock once, passes that time to `records_due` as `through`, and judges the whole page with `in_contract`" and "the worker reads both of its pages through `due_page`." `settle_due_page` reads the clock once, and `rows_due` passes that time on and judges the page. `82-the-take-in-binds-what-was-left-pending-and-retires-a-cancel.md`: "Then the due walk reads one page of `DueIndex::OpenWaitDeadline` at the worker's page limit through `due_page` and settles each wait of it", which entries 288 and 480 quote. It reads the page through `rows_due`. With issue 771 beside this change `due_page` has no caller, and it is taken out.
- `138-a-denied-publish-is-explained-by-one-read-beside-the-unchang.md`: "It reads the task's row and, through the gate's walk `scope_chain`, the scope rows of the chain, and calls no port but the record store's `get`." `186-the-denial-read-names-a-pause.md`: "The read still takes no lease, judges no task state, commits nothing, calls no port but the record store's `get` and never returns `Denied`, and no verb takes its answer as an input." `402-the-host-read-kernel-identity-answers-five-ways-and-writes-n.md`: "For an answer and for each refusal, the read commits nothing, puts no blob, sets neither fact of the task, scans no kind and calls no port but the record store's `get`." Each reads the task's row by `task_row`, and every other row by `get`.
- `190-the-store-s-form-level-is-raised-at-open.md`: "A read refuses a body whose tag, in its shortest varint, is above its kind's level with `Refused` and quarantines nothing; a padded tag above the level is `NotCanonical`, which a read counts as damage." The SQLite store's `task_row` and `due_tasks` answer both as `Undecoded`, and every other read of a body answers so still.
- `215-the-seek-s-cursor-is-the-page-s-own-last-pair.md`: "`claimable_page` of `crates/tod-kernel/src/worker/mod.rs` returns each task of the page with the time at which the page listed it, and `seek` sets the cursor from the last of them." It returns each row, decoded or not, and the cursor is the last row's time and key.
- `273-a-seeking-pass-ends-at-the-first-claim-that-the-store-s-paus.md`: "A claim answered `Unavailable`, `LeaseHeld`, `RestartBound` or any other refusal is handled as before: `Unavailable` ends the pass, the walk keeps the task and goes on behind every other refusal, and the loop over a page moves on to the next listed task, with a full page whose every claim answered `RestartBound` read on." `Unavailable` passes a task by whose row reads undecoded behind the claim. So it does in entry 418.
- `384-an-event-s-payload-is-read-in-full-before-the-event-moves-to.md`: "A cancel ends the wait and leaves the event as it stands; a restore of the root ends it." and "The take-in's `retire` marks an uncorrelated pending event of a `Cancelled` task `Handled` and keeps its bytes: the task's cancel is its cause, and a guard there would leave the event of a cancelled task `Pending` with no verb that ends it." The cancel of a task that does not decode is a second move with no read of the payload. It marks each bound pending event `Handled`, a completion beside its settled wait too, also where the payload is lost. `tod check` counts that event in `unheld` where its compartment's file lacks the payload's hash, and not where other bytes stand under the hash.
- `527-an-operator-s-word-opens-the-record-store-at-the-form-level.md`: "`pause` puts `Scope` and `Note`, `resume` puts `Scope`, and `cancel` puts `Task` and `Wait`." and "Each of those kinds stands at level 1, so each word lands over a store at level 1." For a task that does not decode `cancel` puts `Wait` and `Event`, and `Event` stands at level 2, so there the word refuses a task with a pending event.
- `528-a-run-s-start-clears-the-holds-that-dead-runs-left.md`: "Two more shapes stand: a hold whose checkpoint names a task with no row, and a hold where an entry that the pass reads at the call's position names another task or run or holds another kind." A hold whose checkpoint names a task that does not decode stands as well.
- `620-the-word-check-reads-across-a-stopped-root-s-stores-and-its.md`: "Rows of other kinds are passed over." The word decodes tasks and waits, holds a task's row against its body, and passes over a wait that does not decode.
- `653-the-word-check-reads-the-payloads-of-operations-and-trace-en.md`: "The kinds that `Stored::row` decodes are four, and it passes over the rest." They are six. "With a record and every line `done`, entry 626's eleven members follow `traces_unheld=0` and end the line." They follow `pending_undecoded=0`. "A refusal by the fourth read, on standard error at status 1 with nothing on standard output:" and "A landed refusal gains neither member." Each refusal by a class gains the two task counts, and the tasks' lines stand on standard output beside it. While an event waits on an undecoded task, `class=task` stands in the place of the fourth read's refusal. "The four reads found none of the six classes." There are seven.
- `660-an-effect-refused-for-a-missing-payload-raises-one-alert-and.md`: "While the list holds an alert and the file's last write reads `healthy`, the document reads `"status":"degraded","reason":"operations_unheld"`." It does where no undecoded task is held. "It reads each task that such an event is bound to once, and passes over an absent task and one stored `Cancelled`." It passes over an undecoded one too.
- `670-the-health-document-and-two-lines-tell-a-reader-that-holds-a.md`: "A document reads one reason: the file's, then `log_pass_held`, then `operations_unheld`, which issue #660 adds." `task_undecoded` stands between the last two. "The first is written at the pass in which the document's word begins, and the second at the pass in which it ends, for each compartment that the word covers." and "A standard error that takes no byte costs the loop 5 s a line at most, by the wait of `said`, but for a regular file with no thread to write it, where that write has no bound." A line that is not written is tried again at each later pass while the change stands, and the lines of one pass share the five seconds, so such a standard error costs each of those passes up to 5 s.
- `691-the-rule-on-rests-reads-the-term-of-a-lease-from-the-two-sna.md`: "It takes the first seed of 0 to 1,023 whose run of that case grants a task that stood at more than ten grants, 451 on this tree, and judges that run with the oracle on." It takes the first of 0 to 8,191, by the second step of entry 271 at a miss. Beside tickets 743 and 764 the schedules moved, and the first such seed is 3,339. Of 8,192 seeds 4 reach the premise there, against 9 with those two alone, 15 with this change alone and 13 ahead of both. The grants of a task at 0 to 10 earlier ones stand close together on all four, over 4,096 seeds.
