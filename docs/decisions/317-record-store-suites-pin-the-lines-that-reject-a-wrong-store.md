# Record store suites pin the lines that reject a wrong store
Area: Ports

The suites `conformance` and `conformance_indexed` of `crates/tod-core/src/ports/record_store.rs` rejected each
wrong store that a mutation run of the file placed against them, yet 61 lines of their own code could be weakened
with no case failing. 24 groups of those lines now carry a check, so a case fails under 49 of the 61 mutants: 10
groups take a control, 13 a fixture assertion and one a unit case. One gap of the second suite closes beside
them. No rule text of the base changes, no suite function gains a parameter, and no adapter changes.

1. A control is a variant of `Fault` in the wrapper `Faulty` and a row of a table case. First suite: stores that
   write a Link, or a Claim, with no evidence (`each Link landed`, `each Claim landed`), and three values of
   `RefusesAStored` that refuse a Wait in `TimedOut`, an Operation in `Unknown` and a Link of origin `Agent` (`a
   Wait lands in a state its fixtures leave out`, and the same with `Operation` and `Link`). Pending summary: a
   count of every pending event with the least `created_at` of the first 1,000 (`the summary counts past 1,000
   pending events and takes the least created_at of the last key`). Paged reads: a correlation page under the
   largest limit that holds at most half the page bound (`pages of 33, each last record settled before the next
   page, hold every record once`). Stopped reads: a due read that leaves out a record at `through` (`the stopped
   handle answers every read as the live handle does`). Equality and due reads: a `ChildOf` read that leaves out
   a running child that holds a lease, or that adds the parent (`children of a task come in key order and equal a
   filter of scan through index_entries`); a due index that keeps a refused put that moves a record's time, a row
   for each index (`tasks claimable from a time: a refused commit changes no indexed read`, and `open waits due at
   a time`); an operation that a put moves to another task and that then stands under no entry (`operations of a
   task: a record that moves is read under its new entry after that commit`); a claimable read that drops each
   task created past `through` (`claimable tasks: a walk through 1099511627777 in pages of 64 equals a filter of
   scan in time order`).
2. The unit case `a_page_budget_admits_the_page_that_sizes_it_and_refuses_the_next` holds `PageBudget::admit`:
   sized from 512 rows at a limit of 2, the budget admits the page that sizes it and refuses the next.
3. A fixture assertion compares records that its helper built, reads no answer of a store and states the property
   in the port's terms. This ticket's trial planted each wrong store once at the base, and the suite rejected it by
   the text named; no case shows that rejection now. `correlation_fixture` and `task_fixture`: the first full page
   ends below the later id time and the next match lies above it with a smaller draw (a page past a cursor that
   keeps only greater draws; `pending events of a correlation id come in key order and equal a filter of scan
   through index_entries`, and `open waits of a task`). `correlation_fixture`: a pending event of the twin id
   stands inside the first full page (a read of every id with the asked id's draw; the same text); the stored
   cursor row is a pending event of another id (a page past a stored row that reads that row's id; `pending events
   of a correlation id: a page after a stored row of another selector starts at the next match`). `task_fixture`:
   a landed wait of the task stands in another compartment (the task's compartment alone; `open waits of a task
   come in key order`); the stored cursor row is an open wait of another task (`open waits of a task: a page after
   a stored row of another selector starts at the next match`). `scan_orders_ids_of_two_times`: the id of the
   later time holds the smaller draw (a scan that orders a kind's last two inserts by draw; `a scan of Subject
   returns each key once, in key order`, and `Event`). `interleaved`: each way to miss is built
   (`ClaimableFrom(t)` that adds the open waits due at `t`; `tasks claimable from a time come in key order and
   equal a filter of scan through index_entries`). `pending_events_of_a_task`: a pending event of the task holds a
   correlation id (a store that files it under one of its two entries; `the read holds the middle match before its
   second put`). `tasks_claimable_from_a_time`: the claimable misses stand one millisecond before and after the
   time, with a lease and without one, and past the first full page stand a match of each class (a read that adds
   a task claimable at `t - 1` or `t + 1`, or a continuation that drops a class; `tasks claimable from a time come
   in key order`). `open_waits_due_at_a_time`: the misses that hold a deadline entry are due at `t - 1` and `t + 1`
   (a read that adds either; `open waits due at a time come in key order and equal a filter of scan through
   index_entries`).
4. The gap: `stopped_handle_refuses_commits` compared the stopped handle's due read for one task's open waits
   alone. It now asserts for each due index that `the stopped handle's whole due walk equals the live handle's`
   through the open wait's deadline. Its two controls, `StoppedReadsOnlyThrough` of each index, answer by
   `records_with` over the time entry of `through`: the suite accepts each without the assertion and rejects each
   with it. The trial's stopped handle that adds an open wait of another task that the store never held is
   accepted by the base and rejected by the assertion; it is no control, since its row stands behind the page's
   last row only at a store clock below `through`. The in-memory and SQLite adapters pass under the assertion.
5. A mutation run of the file at this ticket's head is to list 57 rows of the first run as missed; the builder's
   run under the cases that name `record_store` found the 36 of the last two classes missed. They are 7 in the
   in-memory adapter's code and 14 equivalent rows, which change no value a run computes; 24 unreached rows, which
   change a parity, a rotation, a padding or a message that no rule reads; and 12 rows left, where the one store
   the line alone stops mirrors the fixture or none was found. `mixed_kinds_land_together` (2) and
   `same_state_puts_keep_task_facts` (4): a store that loses every lone change of `exposed` or `read_private`
   stays rejected by `a Task keeps the facts of a put that leaves its state`. `pending_summary_counts_one_source`
   (2): a summary that keeps a refused time stays rejected by `a refused put leaves the summary's count and time
   as they were`, and the store these lines alone stop reads times from 2^63 by a branch of its own. `land_paged`
   (1): a store that refreshes a task on an indexed change alone stays rejected by the `ChildOf` text.
   `correlation_fixture` (2): a read by id time alone, or one that adds events of no id, stays rejected by the
   correlation text. `due_read_holds_its_rules` (1): a continuation that reads `through` as exclusive stays
   rejected at the bound `t`. Each row comes back with a store an implementer could write that only its line stops.
