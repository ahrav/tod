# The record store port lists a source's pending events
Area: Ports

`RecordStore` gains a second listing of a source's pending events:

```rust
fn pending_of(
    &self,
    source: &SourceId,
    after: Option<EventId>,
    limit: PageLimit,
) -> Result<Vec<PendingEvent>, PortError>
```

It answers the `Pending` events whose delivery id names `source`, the records that hold
`IndexEntry::PendingSource(source)` by `index_entries`, whose id is greater than `after`, in key order, at most
`limit` of them. Each row is a `PendingEvent`: the event's `id`, its `task` where it has one, its
`correlation_id` where it has one, and its `compartment`. The cursor and the limit are those of the port's other
paged reads: `after` of `None` starts at the least matching id, a supplied `after` is an exclusive bound compared
by key, so it may name an event that has left the read or an id that was never stored, a caller asks for the next
page with the last id it got, and a page shorter than its limit is the last one. For the same source, cursor and
limit on one committed state, the rows are those of `records_with(&IndexEntry::PendingSource(source), after,
limit)` in the same order, each holding the four fields of that record's event.

A row carries neither the event body nor its store version. Before updating a listed event, `bind_event` and
`retire` fetch the event by key, then build a transaction whose put requires the version they fetched. An
intervening update causes a conflict at commit.

## Why the port gains a read

The kernel's take-in lists a source's pending events on every pass through `records_with` under the entry
`PendingSource`, which hands back each event's whole record, and of most rows it uses four small facts: the id, the
task, the correlation id and the compartment. An event carries its subjects in its record, and the intake admits
65,280 subjects an arrival, so one record can hold about 1 MiB. An outside measurement on the default branch
counted the cost: one start of the service over 64 such arrivals is handed 4,416 event records, 4,399 MiB, through
the port, 2,080 of them by this listing, and takes 30.9 to 31.0 s, where 64 arrivals with no subject take about
1 s. The port's reads were fixed when the first milestone began, and a new read of a port is ordered by a recorded
ruling: the decision panel's ruling `ask:port-record-store-pending-of` of 18 December 2026 ordered this read, with
four members, key order, an exclusive cursor and a default body that maps `records_with`. The port grows by an
addition, and no method, result or suite rule that stands changes.

## The answer's type

`PendingEvent` has four public fields, named as the record `Event` names them, and one constructor,
`PendingEvent::of(&Event)`. It was weighed against the two types the port already answers with. `Versioned` is a
whole record with its store version, and this read hands back neither. `PendingSummary` is the same subject, a
source's pending events, as a count and a time; the new type is one row of that subject and takes its name from the
same family. A tuple of four was weighed and not taken, since two of its members are options of ids that a caller
could swap. The cursor is an `Option<EventId>`, the type `pending_events_by_correlation` takes for the same kind of
key; a typed id names a key of the event kind alone, so the read needs none of the rules `records_with` holds for a
cursor of another kind.

## The default body

The trait holds the read's one body, its first default body: it calls `records_with` under the source's entry with
the same cursor and limit and maps each row to its four fields. A row of that page that is no event, or whose
`index_entries` lack the entry, fails the whole read with `PortErrorKind::OutcomeUnknown`, the kind whose rustdoc
names a response that fails validation and reads on a read as a failed read, and the read returns no row of that
page. `Unavailable` was weighed, the SQLite adapter's word for a damaged row and by its rustdoc a condition that can
pass, and so was `Refused`, by its rustdoc a call the port rejected definitively. Over the SQLite adapter the default
body meets no such row, since that adapter's `records_with` fails such a row first.

Entry `56-two-general-indexed-reads-and-eight-index-entries.md` weighed a default body over `scan` for its two reads
and left it, since such a body lets an adapter that forgets a read scan in silence. That reason still holds for a
default over `scan`. This default maps `records_with` under the same entry, a required indexed read, so an adapter
that writes no body of its own answers at that read's cost and with that read's answers. This entry amends no
landed entry.

## The rules

The rules stand in the second suite, `conformance_indexed`, as one function that the suite calls last, so every
adapter that calls the suite runs them with no change of its own tests, and each rule and control that stands meets
its own text first. The function holds nine rules, each text behind the prefix `pending events of a source: `: the
order, the cursor, the limit, the task, the correlation id, the compartment, an event that leaves the read between
two pages, the equality with `records_with`, and the handles; one more assertion under the same prefix holds the
fixture itself to events with a task and with none, with a correlation id and with none, in more than one
compartment, and to an event with a task and no correlation id. The rules also read the source in upper case, with
a trailing space, with a trailing NUL and with its accent decomposed, and a source with no event, and each answers
an empty page; and they put one event back with another task, correlation id and compartment, and its row answers
the new fields. They then land one pending event under each of the four changed names and put that event back
under the source with no event: the first source answers its other events, and each of the five sources answers
its one event. The updated event has a distinct correlation id, so copying another row's correlation id fails
the field comparison. Twenty-two wrong stores, each a
variant of `Fault` under the test wrapper `Faulty` with a row of the table case
`the_second_suite_catches_a_wrong_pending_of`, are each rejected by the rule text they aim at; three of them are
wrong `records_with` answers that the default body follows. The case
`the_default_pending_of_refuses_a_row_outside_its_entry` hands the default body a page that holds a pending event
of another source, a handled event of the source and a task row, and each answers `OutcomeUnknown`; a failure of
`records_with` reaches the caller as it stands.
The seeded comparison of the SQLite adapter with the in-memory adapter,
`both_reads_answer_as_the_in_memory_store`, compares `pending_of` for each source of its events and for a source
that holds nothing, with every event cursor it uses, at each limit and each point where it compares the other reads.
For each seed, one answer it compares holds events of two compartments.

## What stays as it was

No caller changes with this entry: the take-in and the host verb `pending_events` list by `records_with` until the
kernel's own ticket moves them. The in-memory adapter, the SQLite adapter and the simulator's wrapper answer by
the default body, and so does every test store but two: the suite's wrapper `Faulty` answers its wrong stores by a
body of its own, and `GetOnly` of the kernel's test support fails the case that calls the read. A wrapper that
forwards each read to an inner store, such as the simulator's wrapper, answers `pending_of` by the default body over
the inner store's `records_with`; once an adapter holds a body of its own, such a wrapper forwards `pending_of` to
reach it. The SQLite adapter's own body, by its index of pending events with no event body
read, is the next ticket's (#364), which uses this read and runs it under the same rules.
