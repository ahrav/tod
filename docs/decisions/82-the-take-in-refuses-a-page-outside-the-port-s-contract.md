# The take-in refuses a page outside the port's contract
Area: Worker loop

This narrows `82-the-take-in-binds-what-was-left-pending-and-retires-a-cancel.md`, which reads one page of a source's
pending events and acts on each row: the take-in acts on a page only where the page keeps the contract of
`RecordStore::records_with`. The decision panel did not confirm the decline of review finding C58 of round 1 on pull
request 151, and the lead took the change.

Before `Worker::take_in` sets the source's cursor or acts on a row, it judges the whole page (`in_contract` in
`crates/tod-kernel/src/worker/inbox.rs`). The page holds at most the page limit of rows. Each row holds the entry
`PendingSource` of the source it was read for, by `index_entries`, so it is an event, `Pending`, whose delivery id
names that source. Each key sorts strictly after the key before it, and the first after the cursor, by `advances`, the
rule of the kernel's other paged reads. A page that fails one of these counts as a failed read of that source: the
scan keeps its cursor and its count of pages left, no row of the page is bound, offered or retired, and the take-in
goes on to the next source and to the due waits. The next take-in reads the page again.

The ground: step 2 of #82 names the page by the port's contract, and both adapters keep it. The worker takes its
record store as a trait object, though, and `bind` loads an event by its id with no source to compare, so a page that
held another source's pending event had that event bound, and a page out of key order or past its limit set the scan's
cursor from a row that the contract excludes. The kernel's other paged reads end with `Unavailable` on a key that
fails to advance.

What the check leaves: it reads the rows of the page alone. A store whose page keeps the contract and holds rows the
store does not hold, or whose `get` disagrees with its index, stands outside it; each verb the take-in calls loads its
own row again and guards its commit. A row's store version is not judged.

The case `a_page_outside_the_ports_contract_binds_nothing_and_keeps_the_cursor` of
`crates/tod-kernel/tests/worker_inbox.rs` hands the worker one page of each kind through a store wrapper whose point
reads are truthful: a pending event of another source behind a row of the worker's source, a row shown `Handled`, one
row more than the limit, a page in descending key order and a page that starts at the cursor's own key. For each, the
take-in counts nothing, every event and task row stands as it was, and the next read carries the same cursor and binds
the page's events.
