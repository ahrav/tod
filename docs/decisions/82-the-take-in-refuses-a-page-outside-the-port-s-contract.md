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

The due walk and the completion search take the same rule (finding C5 of the third review round on pull request
151). The due walk reads its page through `due_page` of `crates/tod-kernel/src/worker/inbox.rs`, which reads the
store's clock once, passes that time to `records_due` as `through`, and judges the whole page with `in_contract`
before the walk takes the saved correlation position or acts on a row. The page holds at most
the page limit of rows. Each row is an `Open` wait, by `DueIndex::time_of`, whose deadline is at or before `through`.
Each pair of deadline and key sorts strictly after the pair before it, and the first after the due cursor. A page
that fails one of these counts as a failed due read: the due cursor and the saved correlation position stay as the
walk found them, no wait of the page is searched, offered or timed out, and the next take-in reads the page again.

`completion_of` in `crates/tod-kernel/src/tasks/mod.rs` ends with `Unavailable` on a row whose correlation id differs
from the wait's or whose status is not `Pending`. It judges every row of every page, also behind its first match, so
`next_work`, the registration of a new wait and the due walk take no event outside
`IndexEntry::PendingCorrelation` of the wait's id as a candidate. Before, a pending event of another correlation id
that stood first in a page came back as the completion, `settle_wait` refused it `NotCorrelated`, and the due walk
then committed the timeout while the wait's own completion stood pending. The due walk passes a wait whose search
fails and reaches it again after the walk wraps.

`completion_of` also ends with `Unavailable` on a correlation page that holds more rows than the limit of its read,
before it judges a row of that page (finding C1 of the fifth review round on pull request 151, whose decline the
decision panel did not confirm). Before, the search walked such a page whole: a page of 65 rows whose one eligible
completion stood last had that completion offered by `next_work` and settled by the due walk, past the one page that
each of them reads for a wait. The refusal holds for every caller of the search: `next_work`, the registration of a
new wait and the due walk. `Kernel::next_work` lists the rows of its own two first pages, `ClaimableFrom` and
`OpenWaitDeadline`, as the store returns them; the worker reads both of its pages through `due_page`.

The case `a_due_page_outside_the_ports_contract_settles_nothing_and_keeps_the_cursor` of
`crates/tod-kernel/tests/worker_inbox.rs` bends one due page six ways through a store wrapper whose point reads are
truthful: a page that starts before the cursor, a page in descending order, one row more than the limit, a wait shown
with a deadline past `through`, a wait shown `TimedOut` and a task row. Each page opens with a wait the walk could
time out. For each, the take-in counts nothing, every wait row stands as it was, and the next read carries the same
cursor and times out the page's waits. `a_correlation_page_outside_the_ports_contract_offers_nothing` answers one
correlation read with another correlation's pending event ahead of the wait's completion, and one with the
completion shown `Handled`: the take-in counts nothing and changes no event and no wait, and a later walk completes
the wait by its own completion. `a_correlation_page_longer_than_its_limit_is_refused` answers one correlation read
with 65 rows, 64 pending events of the id bound to another task and the wait's completion last: `next_work` answers
`Unavailable`, the take-in counts nothing, every event, wait and task row stands as it was, and later walks complete
the wait by its completion. `a_correlation_page_longer_than_its_limit_stores_no_wait` answers the same 65 rows to
the search for a wait that is not stored yet, once under `register_wait` and once under a `commit_step` that creates
the wait: each call answers `Unavailable`, no wait row is stored, every event and task row keeps its version, and
over pages within the limit the same call stores the wait `Completed`.
