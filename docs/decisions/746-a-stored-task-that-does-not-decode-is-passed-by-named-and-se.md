# A stored task that does not decode is passed by, named and set aside by tod cancel
Area: Service

One task's row whose body `decode` refuses stopped every claim of the service with no line: the page that held it failed whole.
From this change such a row stops its own task alone. The service names it, `tod check` lists it, and `tod cancel` sets it
aside. Such a body is damaged, or of a form level above the binary's.

## The two reads

`RecordStore` gains two provided methods over `TaskRow`, which is `Sound(Versioned)` or `Undecoded { id, version }`. `task_row`
reads one task, and `due_tasks` one page of `ClaimableFrom` or `AtRestartBound` with each row's time. The SQLite store judges
the key, the version and, for a page, the time ahead of the body, and decodes the body once. A bad cell, or a body that decodes
to another key or time, quarantines as before. A body that `decode` refuses beside sound cells is an `Undecoded` row and
quarantines nothing. The kernel judges a page whole, each decoded row's time under the index included, and notes an id after that.

The answers of `get`, `scan`, each paged read and the fence stay. A caller of those holds a record or an error, and an error
says nothing of the key. Damage that a caller cannot name has to stop the handle, or it goes unseen.

The kernel and the two reads of a launch load a task by `task_row`. An `Undecoded` row is `Unavailable` in the kernel and refuses
the launch. No authority, state or owner is read out of it. The walks that pass it by are the claimable page, the kept tasks,
the retiring of a cancelled task's events, the restart alerts, the unheld alerts and the clearing of dead holds. Where a claim
answers `Unavailable`, the worker reads the row again, and goes on to the next task if the body broke behind the page.

## The three places that name it

- *A line* of the service, at the first read that holds the id and at the first that lets it go:
  `records: task <id> does not decode and is passed by: its event waits until the task is cancelled`, and
  `records: task <id>: the service no longer reports it as undecoded`. The document stands ahead of the lines. The lines of one
  pass share one deadline of five seconds, and a task's line that fails is said again at the next period.
- *The health document,* at `v` 1: `degraded` with `task_undecoded`, and while an id is held, whatever the reason,
  `"undecoded":{"store":"records","count":<n>,"tasks":[<up to 2 ids>]}`. `count` is the number of all held ids.
- *`tod check`,* the full list: a line `check task=<id> undecoded pending=<yes|no>` for each row, on standard output, and the members
  `tasks_undecoded=<n> pending_undecoded=<m>` at the end of the members of each class and of a whole root. Above 0, `m` refuses
  the root at status 1. The ticket asks for `class=task` at each such root. `task` is the last class instead, with the ids of
  at most two such tasks, so a root that fails an earlier class as well is named by that one, with both counts beside it. Where
  the body does not decode, a version below 1, a body cell that is no blob or a time of another length beside it is
  `not judged: a stored body`.

The worker and the loop's read of the alerts go through one kernel, which notes each task that any of its loads meets undecoded.
So a parked one is named too once its completion is served. In the period of its alerts the loop looks at each again. An id is
named once an open wait or a pending event names the task, and let go once the row decodes or neither does. A failed look
changes nothing.

The document shows the first reason that holds: `source_refuses_posts`, `log_pass_held`, `task_undecoded`, `operations_unheld`.

## Set aside

`Kernel::cancel` reads the root once and returns what it did, and `cancel_task` is the same act with that answer left out. For an
undecoded root it cancels the open waits and then marks each bound pending event `Handled`, in commits of at most 63 puts beside
a check of the version of the task's row. A mend that advances the version is judged anew, as a sound row. One that keeps the
version, as an edit of the bytes alone, passes the check. The word prints `task id=<id> state=undecoded` at status 0, and a
second call changes nothing. Where a sound task's body breaks behind its cancel, the word says so at status 1.

Set aside is a derived state: no open wait and no pending event names the task. Their rows stay, cancelled and handled. A stored
state needs a body to be written, and the row's own bytes are the only evidence of what broke.

## Limits

- A job that the task had submitted runs on, and its result is taken in. A hold of spend that its run left stays reserved. An
  operation that was sent may have been carried out. A child of the task keeps its state. Nothing of these is read from the row.
- A bad task with no pending event and no open wait is passed by with no line of the service. So is one that a paused service
  meets at no read: its loop reads the tasks of the first 64 pending events of each source. `tod check` names both.
- A task set aside that had an entry in the claimable index keeps it, and each walk passes over it.
- The cancel of a parent ends at a child that does not decode, and damage there quarantines the handle, as before. No shipped
  code makes a child task.
- `tod check` with a sender's record refuses such a root, as before: with `class=task`, or, where no event waits, as `not judged`
  with `a stored project` where that holds and else with `a stored body`.
- A body that breaks between a run's read of its lease and its fenced commit is damage of the guard, and ends the service.
- `Kernel::next_work`, which no part of the service calls, still ends at such a row.

## The sentences this ends or narrows

- `71-the-command-line-its-exit-statuses-and-its-lines.md`: "`cancel <task>` calls `cancel_task`, then reads the task and prints its line; an absent and a `Done` task leave standard output empty and the store unchanged, and an already `Cancelled` task exits 0."
  It calls `cancel`, and prints a task set aside from that answer, with no read behind it. The rest holds for a task that decodes.
- `215-the-seek-s-cursor-is-the-page-s-own-last-pair.md`: "`claimable_page` of `crates/tod-kernel/src/worker/mod.rs` returns each task of the page with the time at which the page listed it, and `seek` sets the cursor from the last of them."
  It returns each row, decoded or not, and the cursor is the last row's time and key.
- `528-a-run-s-start-clears-the-holds-that-dead-runs-left.md`: "Two more shapes stand: a hold whose checkpoint names a task with no row, and a hold where an entry that the pass reads at the call's position names another task or run or holds another kind."
  A hold whose checkpoint names a task that does not decode stands as well.
- `620-the-word-check-reads-across-a-stopped-root-s-stores-and-its.md`: "Rows of other kinds are passed over." The word decodes tasks.
- `653-the-word-check-reads-the-payloads-of-operations-and-trace-en.md`: "The kinds that `Stored::row` decodes are four, and it passes over the rest." They are five. "With a record and every line `done`, entry 626's eleven members follow `traces_unheld=0` and end the line."
  They follow `pending_undecoded=0`. "A refusal by the fourth read, on standard error at status 1 with nothing on standard output:" and "A landed refusal gains neither member." Each refusal by a class gains the two task counts, and the tasks' lines stand on standard output beside it.
  "The four reads found none of the six classes." There are seven.
- `660-an-effect-refused-for-a-missing-payload-raises-one-alert-and.md`: "While the list holds an alert and the file's last write reads `healthy`, the document reads `"status":"degraded","reason":"operations_unheld"`." It does where no undecoded task is held.
