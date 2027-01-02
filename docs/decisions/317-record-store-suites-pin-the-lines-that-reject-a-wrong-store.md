# Record store suites pin the lines that reject a wrong store
Area: Ports

The two record store suites rejected the trial's wrong stores in all 29 groups. Tests catch 49 of 61 fixture
mutants in 24 groups: ten use faulty stores, thirteen assert fixture properties, and one tests the page budget.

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
2. With 512 rows and a limit of 2, `PageBudget::admit` admits the sizing page and refuses the next.
3. Fixture assertions compare locally built records. The trial observed the following rejections at the base.
   In `correlation_fixture` and `task_fixture`, the first page ends at the earlier id time and the next match
   has the later time and a smaller draw (a page past
   a cursor at the largest limit that keeps only greater draws; `pending events of a correlation id come in key
   order and equal a filter of scan through index_entries`, and `open waits of a task`). `correlation_fixture`: a
   pending event of the twin id stands inside the first full page (a read of every id with the asked id's draw;
   the same text); the stored cursor row is a pending event of another id (a page past a stored row that reads
   that row's id; `pending events of a correlation id: a page after a stored row of another selector starts at the
   next match`). `task_fixture`: a landed wait of the task stands in another compartment (a read of a stored
   task's waits in its compartment alone; `open waits of a task come in key order`); the stored cursor row is an
   open wait of another task (a page past a stored row that reads that row's task; `open waits of a task: a page
   after a stored row of another selector starts at the next match`). `scan_orders_ids_of_two_times`: the id of
   the later time holds the smaller draw (a scan that orders a kind's last two inserts by draw; `a scan of Subject
   returns each key once, in key order`, and `Event`). `interleaved`: each way to miss is built (`ClaimableFrom(t)`
   that adds the open waits due at `t`; `tasks claimable from a time come in key order and equal a filter of scan
   through index_entries`). `pending_events_of_a_task`: a pending event of the task holds a correlation id (a
   store that files it under one of its two entries; `the read holds the middle match before its second put`).
   `tasks_claimable_from_a_time`: the claimable misses stand one millisecond before and after the time, with a
   lease and without one (a read that adds a leased task claimable at `t - 1`, or, at a time of more than a page
   of matches, one without a lease at `t - 1` or `t + 1`); past the first full page stand a match of each class (a
   continuation past the 64th match that drops the tasks without a lease or the running ones, or a read that
   returns a leased task only where it was created at or before `t`); both by `tasks claimable from a time come in
   key order`. `open_waits_due_at_a_time`: the misses that hold a deadline entry are due at `t - 1` and `t + 1` (a
   read of a time of more than a page of matches that adds either; `open waits due at a time come in key order and
   equal a filter of scan through index_entries`).
4. Before the live write, `the stopped handle's whole due walk equals the live handle's` covers both indexes
   through the open wait's deadline. After the write the suite still compares only one task's open waits.
   Each `StoppedReadsOnlyThrough` control returns only records due exactly at the deadline. Both pass without
   the assertion and fail with it because earlier records are missing. A trial store that adds an unstored wait
   of another task also passed at the base and failed with the assertion. Both in-memory and SQLite stores pass.
5. The mutation stage reported 57 missed mutants on its reviewed revision. They are 7 in the
   in-memory adapter's code and 14 equivalent rows, which change no value a run computes; 24 unreached rows, which
   change a parity, a rotation, a padding or a message that no rule reads; and 12 rows left, where the one store
   the line alone stops mirrors the fixture or none was found. `mixed_kinds_land_together` (2) and
   `same_state_puts_keep_task_facts` (4): a store that loses every lone change of `exposed` or `read_private`
   stays rejected by `a Task keeps the facts of a put that leaves its state`. `pending_summary_counts_one_source`:
   under `3249:54` a summary that keeps every refused time stays rejected by `a refused put leaves the summary's
   count and time as they were`, and one that keeps a refused time on the stored time's side of 2^63 by `a handle
   whose last commit was refused reads a later commit of the other handle`; under `3275:23`, by a reading, one that
   skips a put that leaves the time as stored stays rejected, on a source of one event, by `an event marked Handled
   leaves the summary in the commit that marks it`; both come back with a store that reads times from 2^63 by a
   branch of its own. `land_paged` (1), by a reading: a store that refreshes a task on an indexed change alone
   stays rejected by the `ChildOf` text. `correlation_fixture` (2): a read by id time alone, or one that adds
   events of no id, stays rejected by the correlation text. `due_read_holds_its_rules` (1), by a reading: a
   continuation that reads `through` as exclusive stays rejected at the bound `t`. Each row comes back with a store
   an implementer could write that only its line stops.
