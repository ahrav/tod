# The record store has four indexed reads
Area: Ports

A kernel verb finds the records it needs without walking a whole kind. `RecordStore` gains four required
methods, each named for the verb of issue #1 that will call it: `event_by_delivery(delivery)` for `intake`,
`pending_event_summary(source)` for `intake_health`, `pending_events_by_correlation(correlation, after, limit)`
for `register_wait` and `commit_step`, and `open_waits_of_task(task, after, limit)` for `cancel_task`. The reads
that cycle 1 deferred with no verb to call them (operations by task, due waits, claimable tasks) wait for the
ticket of the verb that needs them, so each read lands with its caller's shape and no read stands unused.

The core's pure function `index_entries(&Record) -> Vec<IndexEntry>` is the one definition of what the reads
find. `IndexEntry` has four variants: an event's delivery id, the source of a pending event (the source alone),
the correlation id of a pending event, and the task of an open wait. An event yields its delivery entry in every
status, and while `Pending` its source entry and, where it carries a correlation id, its correlation entry; a
wait yields its task entry while `Open`; every other kind yields none, by a match that names every kind and every
status and state. The function decides which records each read matches: exactly the records of its kind whose
entries hold the wanted entry; which of them a read returns, how many and in what order is each method's own
rule. The in-memory adapter filters
its rows through the function, and the SQLite adapter fills its index columns from it at every put, so the two
adapters cannot drift apart on what a read finds.

`event_by_delivery` returns the event whose delivery id equals the argument, source and key, and of two such events
the one with the least key, since the port holds no uniqueness rule on the delivery id. `pending_event_summary`
returns a `PendingSummary`: the count of the source's pending events and the least `created_at` among them, both
from one state, and a count of 0 with no time for a source with none. The count is a `usize`, the type of the
pending count in `IntakeHealth`, the result of the `intake_health` verb of issue #1, which the wiring work defines
and this branch does not hold yet; the verb then takes the port's count with no conversion. Its constructor refuses a positive count with
no time and a count of 0 with one. The two paged reads return the matching records whose key is greater than
`after`, in key order, at most `limit`; `PageLimit` holds 1 to `PAGE_BOUND`, which equals the transaction bound of
64, so no adapter needs a rule for 0 or 65, and `PageLimit::MAX` is a full page. A page shorter than its limit is
the last one, and the caller continues by passing the last key it got as `after`. With `after` of `None` a read
starts at the least matching key; a supplied `after` is an exclusive bound compared by key, so it may name a
record that has left the read or a key that was never stored, and a caller that settles each record it reads
still pages through the rest.

What a read promises. Its answer comes from one committed state that holds every commit completed, on any
handle, before the read was called. An `Err` from an indexed read is a failed read and carries no answer about
which records match; a summary with a count of 0 is an answer. A read promises nothing about the caller's later commit: the transaction's
guards protect that commit, since the state can move between the read and the commit.

The second suite function, `conformance_indexed(store, other, stopped, run)`, stands beside the first,
public and unconditional. It takes the adapter, a second handle over the same records and a stopped handle, each
as `&dyn RecordStore`, compares their data addresses and refuses two equal ones, and mints every source, delivery key,
correlation id and task id it reads by from the store's clock and `run`, so its rules hold on a store that
already holds other records. Its name says what it checks beside `conformance`: the indexed reads. Its
precondition is that the store's other rows use none of the keys and indexed values it mints, which rows of
earlier runs meet, and that only the suite commits to the store during the call, since several rules compare
whole reads and scans. When it settles a record that a page returns, it settles the fixture's own record under
that key, and refuses a page that returns any other row, so its writes stay under the minted keys. After each
walk it puts every settled record back under the version its settling stored, which resets the fixture for the
next limit; that step is the suite's, and the wait state machine holds no transition from a settled state back
to `Open`. A stopped handle reads the store's records and refuses every commit with
`Unavailable`, applying nothing: the core's case passes an in-memory handle killed before its first commit, and
the SQLite case passes a quarantined handle. The function asserts eleven rules. Seven cover the reads: an event
found by its delivery id through the second handle and an unknown id that finds none; the least key of two events
with one delivery id; the summary of one source; the pending events of a correlation id and the open waits of a
task in key order, each equal to a filter of `scan` through `index_entries`; a handled event and a settled wait
that leave their reads in the commit that settles them; and pages of 1, 2 and 64 over `PAGE_BOUND` plus two
records with no record twice and none missed, the last record of each page settled before the next is asked
for. One covers the stored form: a put whose record's `schema_version` is not `SchemaVersion::INITIAL` is
`Invalid` and applies nothing, also beside a guard that would fail. Three cover gaps a real adapter exposes: a
scan returns key order for ids minted at two times with the later one put first; a reading of `now` on the second
handle after a commit through the first is not earlier than the first handle's reading before that commit; and
the stopped handle refuses every commit, applies nothing and answers every read while the live handle commits;
after each refusal the live handle's whole scan of `Subject` equals its scan before, and before and after the
live write the stopped handle's whole scan of `Subject` equals the live handle's, beside the reads of the
fixture's keys, so a refused commit that adds, drops or changes another subject's row fails, and so does a
stopped handle whose scan leaves out another subject's row.
The twelfth rule stands in the core's case beside the two kill rules: a killed handle still answers the four
reads. The two key-order rules take their expected values from `index_entries`, and the rules on the delivery
read, the summary and settling state their expected values directly, so an error in the function itself fails
the suite.

Cases a probe of planted defects added to the eleven rules, each because a faulty store passed without it. The
delivery read and the summary miss a text that differs from a stored one by a leading space, a trailing NUL, an
accent written as two characters, or the last byte of a text of 256 bytes with a NUL inside; the delivery read
also misses an id with source and key exchanged, an id that lacks a text's last character, and an id that joins
to a stored id's text around any one character of a stored source. A stored delivery key read as a source has a
count of 0. Once the least key of a delivery id takes another id, the next key is returned. The summary counts
two pending events of one delivery id, keeps a least `created_at` of 0, stays as it was after a refused put that
would lower its time, and counts 1,001 pending events of one source with the least time on the greatest key,
so a summary that reads one page of 1,000 fails. The count follows the first function's scan of more than 1,000
subjects. Events of the delivery, summary and correlation fixtures carry a task, subjects and a scope of their
own, and waits of the task fixture a scope of their own, since `index_entries` reads none of those fields, and
one candidate of each paged fixture carries an id of millisecond 0. Each paged
fixture holds nonmatching rows whose task or key holds the wanted id's bytes. After each walk the read holds
exactly the records that were not settled. A wait put `Open` again from each settled state joins its read. A
change of indexed values is read in both directions between the two handles, and a handle whose last commit was
refused reads a later commit of the other handle. The stopped handle also refuses a transaction of one fence.
The unit cases refuse a page limit and a summary count that are valid only in their low 8 or 32 bits, and take
`index_entries` of an event and a wait with every optional field set. Each case added to the suite has a fault
control in the port file's test module, and each rule of the function has one that fails when the rule is left
out.
