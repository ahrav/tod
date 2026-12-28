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
   the store refuses that commit. A plan that does not fit ends its group. Where another row stands behind it, it is planned
   again as the first of the next group. Where it is the last row, `bind_event` binds it.
3. *The count.* With g distinct guards, n events fit if 3n + g is at most 64. When each event's scope is `ScopeId::STORE`,
   `judged_chain` adds the store guard and `scope_chain` stops at that id. With one shared guard for the unpaused store,
   21 events fit exactly. With one to three additional scopes on a shared chain, 20 fit; with four to six, 19 fit.
   Where all plans on the page bind on their first attempt under the same guards, the commit count is the number of
   unbound rows divided by that capacity, rounded up. A page of 64 such rows takes four commits in each of these cases.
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
   - A failed single bind adds 0 to `TakeIn::bound`. A failed plan writes nothing; a commit refused as `Conflict` or
     `Invalid` applies none of its puts. A commit that answers `Unavailable` may already have applied, may apply later,
     or may never apply. A later pass can bind an event that is still unbound; a read that finds its task keeps that binding.
6. *What the take-in counts.* `TakeIn::bound` rises by the bindings whose commit answered `Ok` to this take-in: the plans
   of a joined commit, and each single bind. A binding that a peer made counts 0 here, and so does each binding of a
   joined or single commit that applied while its answer was lost. The section on a lost answer gives the effect on claims.
7. *What stays.* `bind_event`, the verb `bind`, `take_event`, the retire, the read-on rule of entry 489 with its counts, the
   record store's port and its bound. A page with one unbound row goes straight to `bind_event` and makes the port calls it
   made before. The one row left behind a full group, or behind an event bound alone, goes to `bind_event` too and ends at
   its 8 attempts. A page with an unbound row still ends its source's read-on, whether the row was bound or not. No record's
   stored shape changes: a bind stores the same three rows.

**The order inside a page changes.** Each row was handled in the page's order. A page's unbound rows are now bound ahead of
its retires and its offers, among themselves in the page's order. On a handle that stays usable no rule reads the old order:
the counts that end the read-on are compared ahead of the page's rows and behind all of them, a retire reads its own task and
its own event, and an offer reads its own event, its own wait and that wait's task. A bind of an unbound row writes no task
that stood before it. The limits state what the new order does where a damaged row ends the handle.

*The order in which the new tasks are claimed can change too.* The plans of a group run with no commit between them, and each
reads the store's clock for its own task. The SQLite store's clock counts whole milliseconds, so two tasks of one group can
hold one `created_at`. The claim walk lists tasks by that time and then by task id, and the random bits of the ids decide
where the milliseconds in the ids match too. Ascending event id is no delivery order, as entry 171 says.

## A joined commit whose answer is lost

The port says of `Unavailable` that the commit may have applied. Case J4, `behind_an_answer_that_is_no_conflict_each_event_of_the_group_is_bound_alone`,
covers three outcomes: a commit that applied with its answer lost, one that answered `Unavailable` and changed no row, and
one refused as invalid. In each, every event of the group ends with one task, one first entry and one binding.

- *The read that finds the binding.* The single bind behind the failed commit starts with a read of the event's own row.
  Where the joined commit applied, that row names its task, so `bind_event` answers with it, mints no id and makes no
  commit. It counts 0, so J4's lost answer for a group of 20 leaves `bound` at 44 of 64 while all 64 events hold a task.
- *What the count of 0 does to a claim.* The first round of a seeking pass claims whatever the count reads. A later round
  claims where `bound`, `settled` or `retired` rose in it, or where a claim cursor stands. Where a lost joined commit held all
  that such a round bound, and no other ground stands, the round tries no claim. The group's tasks, up to 21 by item 3, stay
  stored for a later round with a ground or for the next pass. Before, one lost answer hid one binding.
- *A commit that lands late.* A store may still apply the joined commit behind that read. Both commits put the event under
  the version they read, and a put raises the version, so the store refuses whichever comes second. Where the single bind
  came first, the joined commit is refused whole. Where the joined commit came first, the single bind meets a conflict,
  reads the event again and finds its task. The late-commit case below checks the joined commit winning after the first
  single bind reads its event: both events end bound, the stale single bind conflicts, and `bound` stays 0.

## The limits

- *The gain.* It is at most the time of the commits left out, less what the loop then waits at the spool. An outside search
  read 175 s less in the sync of the store's log over 86,400 events, and 38 s more in those waits, which another ticket
  takes. About 35 s of the slow block it read are neither a bind nor a wait, and no ticket claims them. The search joined a
  page's binds under a raised bound, one run a row, so its figures are a preview of this form and no promise. This entry holds
  no timed reading of its own form.
- *A page in one commit* needs a bound of about 200, which is a decision of its own. The search's form bound 3,200 events by
  80 commits under a bound of 512. This form takes at least 160 at a chain of one to three scopes: item 3 rounds up page by
  page, so 160 is its count only where each page holds a multiple of 20 unbound rows.
- *One event that cannot bind* costs its group of about 20 at most 8 refused attempts, which make no sync, and then a commit
  an event. Each of the 8 plans the whole group again, and the event's own bind can then be refused up to 8 times more.
- *A group of one* that forms while more rows stand behind it runs under the group's 8 attempts and then under the 8 of
  `bind_event`. Behind an `Unavailable` or an `Invalid` that changed no row it makes a second commit in the same pass. It
  forms at a chain of 58 to 60 scopes, where one bind fits a transaction, ahead of a plan that fails, or where each other row
  is bound or paused by the time of its plan.
- *A plan that fails is run once more,* by the single bind, and once more for each conflict that refuses its group's commit.
  Where every read fails behind the listing, a page makes up to two failed reads an unbound row where it made one.
- *A damaged row holds back its group.* Over the SQLite store the read of an event or of a scope whose body is damaged
  quarantines the handle, so the group's commit behind that read fails, and each single bind too. The row behind a full
  group is planned ahead of that group's commit, so up to a whole group of sound events ahead of the damaged row stays
  unbound, where the take-in bound them before: 20 on a shared chain of one to three scopes and 19 on one of four to six. It
  repeats behind each restart until the row is repaired. By reading the code, the claim behind such a take failed on that
  handle before too, so that handle ran none of those tasks. Another handle could claim them, since their binds were durable.
- *A damaged unbound row holds back its page's retires and offers.* They run behind the binds, so on that handle they fail
  too, those of rows ahead of the damaged one among them, which committed before. This holds for a page with one unbound row as
  well. The rows stay pending, and a pass behind the repair takes them.
- *A plan that does not fit is run twice,* and once more for each conflict that refuses the commit of the group ahead of it.
  With no conflict that is three plans more on a page of 64 at a chain of one to six scopes. A deeper chain leaves a group
  less room, down to one event at a chain of 58 to 60 scopes, where nearly every event is planned twice.
- *A store that takes no commit* costs more than before. On a page of 64 at a chain of one to three scopes, where every read
  succeeds, the binds make 68 commit attempts and 131 plans where each is answered `Unavailable` and changes no row, and made
  64 and 64. Where each is refused for a conflict they make 544 and 1,048, and made 512 and 512.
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
  which reads the event itself." Now that holds for a row with a correlation id, for a page's one unbound row, for the one row
  left behind a full group or behind an event bound alone, and for each event that item 5 above sends to a single bind. Any
  other unbound row is bound by its group's commit, and its plan reads the event itself too.
- Of the same entry 489, its sentence about line 364 of entry 472: "Now `take_event` runs for each such row that is no goal
  event of a task, and `retire` for each that is one." Now `take_event` runs for each such row with a correlation id,
  `bind_events` for the unbound rows of a page together, and `retire` for each goal event of a task as before.
- Of the same entry 489, item 4: "A task becomes `Pending` as `bind_event` makes it, with a count of 0, or out of `Waiting`."
  Now a group's commit makes such tasks too, by the same plan and with the same count of 0.
- Of `276-a-held-run-s-pass-takes-in-at-a-bound-of-1-000-ms.md`: "Counted for the record store's port over in-memory
  adapters, with a page of 16 rows and the held run's own trigger pending in the source's page: a relayed read below the
  bound makes 7 calls, as before; a relayed read at the bound over one source where nothing is new makes 19, the cursor's
  commit and the second clock reading among them; each further source where nothing is new adds 6, and an arrival that the
  take-in stores and binds adds 10." Entry 489 already narrows its 19. The 10 stands for a page with one unbound row. By
  reading the code, an arrival bound in a group shares its commit with the group, and one whose plan did not fit repeats
  that plan's calls. The last row left behind a full group or behind an event bound alone makes the calls of a single bind,
  beside those of its first plan where that plan did not fit.
- Of `461-a-later-round-of-a-seeking-pass-runs-only-what-it-has-to-act.md`, step 4: "*A page's act*: the pages of step 3 bound
  an event, settled a wait or retired an event in this round, so `TakeIn::bound`, `settled` or `retired` rose." Now a joined
  commit that applied with its answer lost binds up to 21 events and raises `TakeIn::bound` for none of them.
- Of `363-the-record-store-port-lists-a-source-s-pending-events.md`: "Before updating a listed event, `bind_event` and `retire`
  fetch the event by key, then build a transaction whose put requires the version they fetched." Now each plan of a group
  does so too, and one transaction holds the puts of the whole group. An intervening update of one event refuses that commit.
- Of `205-the-verbs-write-a-task-s-first-trace-entry-and-an-outcome-s.md`: "The take-in of the worker loop makes a task through
  the same function, so its tasks have a first entry too." Now it makes them through the same plan, and one commit puts the
  task, the first entry and the event of each event of its group.
- Of the same entry 205: "A call over a stable, unpaused chain of 61 scopes makes 126 point reads, where the base made 63 and
  committed, and the take-in of the worker loop makes them at each retry of such an event." A call still makes 126. A take-in
  that plans such an event in a group and then binds it alone makes 252 for it, where no conflict refuses the group's commit.
  A page's one unbound row and the last row left still cost 126. Each such conflict can run the failing plan once more.
- Of `220-load-concurrent-is-the-binary-s-first-command-that-steps-a-w.md`: "Before each step it tops up the reserve for one
  page of event ids and one page of task ids, allowing eight transaction attempts per item." The reserve is as it was, 1,024
  draws, and eight an item is no longer the most that a step can draw. An event can be planned under 8 attempts of its group,
  under 8 of the group ahead that it did not fit, and under 8 of its single bind. Each plan that reaches the mint draws one
  id: 1,048 for the binds of a page of 64 at one scope where every commit is refused for a conflict. The load steps one worker
  over a store of its own with no second writer, so no conflict repeats a plan there, and such a page draws 67 task ids.
- Of `82-the-take-in-binds-what-was-left-pending-and-retires-a-cancel.md`: "A failed call skips its item." Now a joined commit
  that fails skips none of its events, since each goes to `bind_event` in the same pass. The sentence holds for every other
  call of the take-in.

The other sentences on the take-in of that entry stand, and so do those of the entries that narrow it:
`82-the-take-in-refuses-a-page-outside-the-port-s-contract.md`, `82-a-page-of-new-events-ends-the-scan.md`,
`82-the-pending-count-bounds-each-source-s-scan.md`, `82-due-waits-resume-their-completion-search.md` and
`82-the-retire-takes-a-well-formed-task-row-as-its-evidence.md`.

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
| a late joined commit | `a_joined_commit_applies_after_the_first_single_bind_reads_its_event` |
| J5 | `two_plans_over_two_versions_of_the_store_s_scope_commit_only_when_planned_again` |
| J6 | `a_pause_ahead_of_the_plans_or_of_the_commit_binds_no_event_of_the_page` |
| J7 | `behind_the_last_refused_plan_each_event_of_the_group_is_bound_alone` |
| a page with one unbound row | `one_unbound_row_is_bound_by_the_attempts_of_a_single_bind` |
| a page with two unbound rows | `a_page_of_two_unbound_events_binds_by_one_commit` |
| a plan whose new guard does not fit | `a_plan_whose_new_guard_passes_the_bound_starts_the_next_group` |
| a failed plan in a group that is planned again | `a_group_planned_again_takes_the_event_whose_first_plan_failed` |
| a group that changed between two plans | `the_single_binds_take_the_group_of_the_last_refused_plan` |
| a plan that fails | `a_plan_that_fails_ends_its_group_and_its_event_is_bound_alone` |
| a plan that asks to be planned again | `a_plan_that_asks_to_be_planned_again_is_bound_alone` |
| two chains in one page | `a_group_over_two_chains_guards_both_and_leaves_out_the_events_of_a_paused_one` |
| unbound rows beside other rows | `a_page_of_mixed_rows_joins_its_binds_and_still_retires_and_offers` |

The rows hold one obligation: behind every take-in, and behind a kill at any of its commits, each event that names a task
names a task of its own, with that task's row and its one first entry, and each other event stands pending with no task.
