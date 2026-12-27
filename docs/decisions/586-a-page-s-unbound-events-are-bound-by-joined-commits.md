# A page's unbound events are bound by joined commits
Area: Worker loop

An *unbound row* is a row of the port's pending listing with no task and no correlation id. The take-in bound each by a
commit of its own: three puts, which are the new task, the task's first trace entry and the event, under a check of the
store's scope and one of each scope of the event's chain. The take-in now joins these binds. `Kernel::bind_events` of
`crates/tod-kernel/src/router/mod.rs` holds the rule and `take` of `crates/tod-kernel/src/worker/inbox.rs` calls it.

A *plan* is what `bind_event` plans for one event. A *group* is the rows whose plans one transaction holds.

## The form

1. *Which rows.* `take` hands the unbound rows of each listed page to `bind_events` ahead of the page's other rows. A row
   with a task goes to `retire` as before. A row with a correlation id keeps `take_event`: its bind by a commit of its
   own and then its offer.
2. *The joined transaction.* `bind_events` plans the rows in the page's order, each with the reads, the mint and the clock
   reading of a single bind. A plan that finds its event bound, or its chain paused, adds nothing. The plans join one
   transaction while it holds at most `TRANSACTION_BOUND`, 64, guards and puts. A guard that two plans share, the same key
   under the same expectation, is held and counted once. Two guards on one key under different expectations both stay, so
   the store refuses that commit. A plan that does not fit ends its group and is planned again as the first of the next.
3. *The count.* With g distinct guards a group holds the greatest n with 3n + g at most 64: 20 events at a chain of one to
   three scopes and 19 at four to six. A page of 64 unbound rows at such a chain takes four commits where it took 64.
4. *All or none.* Each put keeps its own expectation: the event at the version its plan read, the task and the entry as
   absent. The store applies a joined transaction whole or leaves every row as it was. So each event of a group gets one
   task, that task's first entry and its binding with its group, or none of the three.
5. *Behind a joined commit that fails.* A group runs under the kernel's attempts, as one bind does.
   - *A conflict* plans the group again from fresh reads, up to `ATTEMPTS`, 8. A plan that then finds its event bound
     leaves it out, and the group may take a later row in its place. Behind the eighth refusal `bind_event` binds each
     event of the group in the same pass, by a commit an event with attempts of its own.
   - *Every other answer* ends the group's attempts at once, and each event of the group goes to `bind_event`. These are
     `Unavailable`, whose commit may have applied, and `Invalid`.
   - *A plan that fails,* or that asks to be planned again, ends the group ahead of its event. The group commits, and
     `bind_event` then binds that event alone. Where the failed read ends the store's handle, both commits fail, as the
     limits state.
   - An event whose own bind fails stays pending with no task, and a later pass meets it, as before.
6. *What the take-in counts.* `TakeIn::bound` rises by the bindings whose commit answered `Ok` to this take-in: the plans
   of a joined commit, and each single bind. A binding that a peer made counts 0 here, and so does one of a joined commit
   that applied while its answer was lost.
7. *What stays.* `bind_event`, the verb `bind`, `take_event`, the retire, the read-on rule of entry 489 with its counts, the
   record store's port and its bound. A page with one unbound row goes straight to `bind_event` and makes the port calls it
   made before. A page with an unbound row still ends its source's read-on, whether the row was bound or not. No record's
   stored shape changes: a bind stores the same three rows.

**The order inside a page changes.** Each row was handled in the page's order. A page's unbound rows are now bound ahead of
its retires and its offers, among themselves in the page's order. No rule reads the old order: the counts that end the
read-on are compared ahead of the page's rows and behind all of them, a retire reads its own task and its own event, and an
offer reads its own event, its own wait and that wait's task. A bind of an unbound row writes no task that stood before it.

## A joined commit whose answer is lost

The port says of `Unavailable` that the commit may have applied. Case J4, `behind_an_answer_that_is_no_conflict_each_event_of_the_group_is_bound_alone`,
holds the three legs: a commit that applied with its answer lost, one that answered `Unavailable` and changed no row, and
one refused as invalid. In each, every event of the group ends with one task, one first entry and one binding.

- *The read that finds the binding.* The single bind behind the failed commit starts with a read of the event's own row.
  Where the joined commit applied, that row names its task, so `bind_event` answers with it, mints no id and makes no
  commit. It counts 0, so the first leg reads `bound` 44 of 64 while all 64 events hold a task.
- *A commit that lands late.* A store may still apply the joined commit behind that read. Both commits put the event under
  the version they read, and a put raises the version, so the store refuses whichever comes second. Where the single bind
  came first, the joined commit is refused whole. Where the joined commit came first, the single bind meets a conflict,
  reads the event again and finds its task. This follows from the port's contract, and no case holds it.

## The limits

- *The gain.* It is at most the time of the commits left out, less what the loop then waits at the spool. An outside search
  read 175 s less in the sync of the store's log over 86,400 events, and 38 s more in those waits, which another ticket
  takes. About 35 s of the slow block it read are neither a bind nor a wait, and no ticket claims them. The search joined a
  page's binds under a raised bound, one run a row, so its figures are a preview of this form and no promise.
- *A page in one commit* needs a bound of about 200, which is a decision of its own. The search's form bound 3,200 events by
  80 commits under a bound of 512. This form takes 160.
- *One event that cannot bind* costs its group of about 20 at most 8 refused attempts, which make no sync, and then a commit
  an event.
- *A plan that fails is run once more,* by the single bind. Where every read fails behind the listing, a page makes up to two
  failed reads an unbound row where it made one.
- *A damaged event holds back its group.* Over the SQLite store the read of an event whose body is damaged quarantines the
  handle, so the group's commit behind that read fails, and each single bind too. Up to 19 sound events ahead of the damaged
  one stay unbound, where the take-in bound them before. It repeats behind each restart until the row is repaired. By
  reading the code, the claim behind such a take failed on that handle before too, so those events' tasks did not run.
- *A plan that does not fit is run twice.* That is three plans more on a page of 64 at a chain of one to six scopes. A deeper
  chain leaves a group less room, down to one event at a chain of 60 scopes, where nearly every event is planned twice.
- *No member of the health document counts a refused commit,* as before.
- *The pass's length.* The health document's figures are as old as the pass that last ended, and a stop waits for the pass at
  work. This entry sets no bound in time on a pass. A pass over one page of unbound rows makes four commits of binds at a
  chain of one to three scopes, where it made 64.

## The landed sentences this entry changes

Each entry named here keeps its bytes. Each sentence is quoted whole, with what holds now beside it.

- Of `418-a-seeking-pass-claims-behind-each-chunk-of-its-take-in.md`, step 2: "In the first round, and in every later round in
  which a chunk consumed a delivery, the pass runs the rest of the take-in once: for each source the pending summary where
  the scan holds no counted remainder and one page of pending events with `take_event` for each, then the page of due waits
  and the walk of open calls, with the worker's cursors as they stand." Entries 461, 472 and 489 already narrow it. Its
  "with `take_event` for each" now reads: with `bind_events` for the page's unbound rows and then `take_event` for each row
  with a correlation id.
- Of `489-the-pending-scan-lists-its-pages-with-no-body-and-reads-on-p.md`, item 2: "*Any other row* is bound by `bind_event`,
  which reads the event itself." Now that holds for a row with a correlation id, for a page's one unbound row and for each
  event that item 5 sends to a single bind. Any other unbound row is bound by its group's commit, and its plan reads the
  event itself too.
- Of the same entry, on line 364 of entry 472: "Now `take_event` runs for each such row that is no goal event of a task, and
  `retire` for each that is one." Now `take_event` runs for each such row with a correlation id, `bind_events` for the unbound
  rows of a page together, and `retire` for each goal event of a task as before.
- Of `276-a-held-run-s-pass-takes-in-at-a-bound-of-1-000-ms.md`: "Counted for the record store's port over in-memory
  adapters, with a page of 16 rows and the held run's own trigger pending in the source's page: a relayed read below the
  bound makes 7 calls, as before; a relayed read at the bound over one source where nothing is new makes 19, the cursor's
  commit and the second clock reading among them; each further source where nothing is new adds 6, and an arrival that the
  take-in stores and binds adds 10." Entry 489 already narrows its 19. The 10 stands for a page with one unbound row. By
  reading the code, an arrival bound in a group shares its commit with the group, and one whose plan did not fit repeats
  that plan's calls.

The sentences of ticket 82's entries on the take-in stand.

## The cases

They stand in the module `joined_binds` of `crates/tod-kernel/tests/worker_inbox.rs`, outside every judged prefix, over the
hooked store, whose record of each applied commit gives its guards and puts. Each but the last below reads, for every event
of its page, one distinct task, that task's row in the event's scope and compartment, and one first entry a task.

| Row | Case |
|---|---|
| J1 | `a_page_of_unbound_events_binds_in_commits_of_as_many_as_the_bound_admits` |
| J2 | `a_kill_between_two_joined_commits_leaves_each_event_bound_whole_or_pending` |
| J3 | `a_peer_s_bind_of_one_event_leaves_it_out_of_the_next_plan_of_its_group` |
| J4 | `behind_an_answer_that_is_no_conflict_each_event_of_the_group_is_bound_alone` |
| J5 | `two_plans_over_two_versions_of_the_store_s_scope_commit_only_when_planned_again` |
| J6 | `a_pause_ahead_of_the_plans_or_of_the_commit_binds_no_event_of_the_page` |
| J7 | `behind_the_last_refused_plan_each_event_of_the_group_is_bound_alone` |
| a page with one unbound row | `one_unbound_row_is_bound_by_the_attempts_of_a_single_bind` |
| a group that changed between two plans | `the_single_binds_take_the_group_of_the_last_refused_plan` |
| a plan that fails | `a_plan_that_fails_ends_its_group_and_its_event_is_bound_alone` |
| a plan that asks to be planned again | `a_plan_that_asks_to_be_planned_again_is_bound_alone` |
| two chains in one page | `a_group_over_two_chains_guards_both_and_leaves_out_the_events_of_a_paused_one` |
| unbound rows beside other rows | `a_page_of_mixed_rows_joins_its_binds_and_still_retires_and_offers` |

The rows hold one obligation: behind every take-in, and behind a kill at any of its commits, each event that names a task
names a task of its own, with that task's row and its one first entry, and each other event stands pending with no task.
