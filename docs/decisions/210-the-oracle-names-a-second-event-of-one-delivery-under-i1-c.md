# The oracle names a second event of one delivery under I1.c
Area: Invariant tests

Clause I1.c of invariant 1 says that the store holds at most one event for each delivery id. The simulation
rig's specification (#17) left the clause without a predicate until a defect or a planted wrong kernel showed
the gap. Ticket 210 is that evidence, and this entry adds to three entries:
`24-the-oracle-s-predicates-and-end-conditions.md` (the list of `check_state` and the table of functions),
`24-the-end-conditions-and-how-a-row-and-a-task-are-found.md` (a row's event) and
`27-the-role-steps-share-one-set-of-rules-and-the-pump-is-the-fi.md` (the role core's plan rules). Each of
those keeps its bytes.

**The reason.** Before this entry, `i1_a` and `end_intake` asked that an event stands for each delivery, and two
events of one delivery met them. `Snapshot::events_by_delivery` kept, for each delivery id, the last event in key
order, and an event's key is its minted id. `end_work` found a planned row's event through that map, so with two
events of one delivery the end verdict turned on which id sorted last: with an unbound second event last the
plan found no task and the run failed I6.i, and with the second event first the map held the bound event and the
run passed. `end_operations` read its blocked tasks through the same match. A kernel whose intake stored a
repeated delivery a second time passed every listed case at the seeds 0 to 63.

**The rule.** `i1_c` is a state function. It reads one snapshot and counts one premise for each delivery id that
a stored event carries. It returns one violation for each delivery id that two or more stored events carry,
with the clause id `I1.c` and the delivery as its concern. It judges every stored event, whatever its status,
its binding and its correlation id. `check_state` runs `i1_a`, `i1_b`, `i1_c` and `i3_a` and joins their
results in that order, so the engine judges the rule on the fixture's first snapshot and at every change, and
the first snapshot that holds a second event of one delivery reports `I1.c`. It is the run's failure id where
the run holds no earlier failure and `i1_a` and `i1_b` report nothing on that snapshot. No end condition gains
a check, since every applied commit of a slot takes a snapshot. A record that a test puts through the host's
store handle, outside a slot's call, is judged with the next change that the engine judges; a put behind the
last such change reaches the end conditions alone.

| Function | Kind | Clause and condition | Premise counted |
|---|---|---|---|
| `i1_c` | state | I1.c: no two stored events carry one delivery id, whatever their status, binding and correlation id | each delivery id that a stored event carries |

The rule holds on the reference kernel for three reasons. `intake` is the kernel's one verb that stores a new
event, and it looks for a stored event by the arrival's delivery id alone, whatever the arrival's correlation
id; a completion is an arrival with a correlation id and takes the same path. Within one read, `intake` plans
only the first arrival of each delivery key and skips each later arrival of that key, so one commit stores one
event for a key that the read holds twice. Each commit that stores new
events of a source puts that source's cursor under the version read ahead of those lookups, so two intakes of
one source cannot both commit new events from one read. No verb removes an event or changes its delivery id.

**One event for a row.** A planned row's event is the one stored event of the row's delivery id, where that
event carries no correlation id. Two or more events of the delivery give the row no event, whichever sorts first
and whatever the second carries. A first row with no event gives the plan entry no task, so `end_work` reports
I6.i at the plan's ordinal, as for a plan entry with no stored task. A later row of a `Done` task with no event
is not closed, so `end_work` reports I6.g for the row's delivery. `end_operations` reads the blocked tasks
through the same match: a plan entry whose first row has two events matches no task and adds no exemption, so
I2.m stands for the `Intended` and `Dispatched` operations of its stored task unless the task is `Cancelled` or
another plan entry matches the task as blocked. A row with two operations keeps its
rule: the first in key order, with I2.c reported. The role core already resolves a row this way, by its entry's
words "two events give the row no event and the plan no task". That entry's clause "a second event of one
delivery is a defect of the router that no end condition names" stays true: a state function, `i1_c`, now names
the second event.

**The map and its callers.** `Snapshot::events_by_delivery` holds, for each delivery id of a stored event, the
one event that carries it, or `None` where two or more do. `i1_a` and `end_intake` ask whether an event stands
for a delivery and read the key alone; they keep their lines and their results, so a delivery with two events
counts as stored there and a second event is reported by `I1.c` alone. `work`, the function behind `end_work` and
the blocked-work exemptions of `end_operations`, needs the one event and reads the entry's value. `i1_c` reads
each delivery id with the fact whether one event carries it.

**The engine's case.** `a_planned_delivery_with_two_events_names_no_cancelled_task_in_either_key_order` stores a
second, unbound event of the planned delivery through the host's store handle once the first is bound, with an
id on either side of the first in key order. The next applied commit of a slot takes the first snapshot that
holds both events, and the run fails there with exactly the failure id `I1.c` in both key orders and at both
episodes' seeds. That run reaches no dispatch, so neither episode can fire in it. The case's assertion on the
two episodes keeps its expected values (episode 1 fires and episode 4 does not, in both key orders, so the
engine reads the task as not planned for cancellation). For this case the helper that it shares with two other
cases reads the episodes from a run of the same scenario and seed with the oracle off. That run ends with no
failure, and the helper counts in it a `deliver` of a `dispatch` that the fault plan answers in the fault phase
inside its bound, where episode 4 reads its trigger. It takes the same steps as the run under the oracle up to
that run's failure and then goes on to the dispatch; the engine's reading of the plan reads the store and no
result of the oracle (C6). The helper's other two cases end at `end_work`, after every step, and read the
episodes from the run under the oracle. The other way stores the second event from inside the dispatch, between
its mark and its `deliver`, so that an episode fires under the oracle ahead of the next snapshot; it needs a hook
inside a verb for one case, and this entry does not take it. The helper gains the end `AtI1c`, and its other two
cases keep their ends and their assertions.

**The acceptance cases.** `acceptance::p10::each_edited_value_is_rejected_by_exactly_its_clause` gains one edited
value for `i1_c`: a clean snapshot with a second event of a stored event's delivery, passed through the engine's
evaluation entry and rejected by exactly `I1.c`. The case now holds sixteen edits, and the count of rejected
edits in `crates/tod-sim/tests/replay.rs` reads 16. The coverage check of
`acceptance::p10::every_word_at_once_passes_the_whole_oracle` requires a premise of `i1_c`, as of `i1_a` and
`i1_b`, and the unit case of that check's list follows.
`30-the-effect-row-case-the-two-acceptance-cases-and-their-witne.md` records that the all-words case passes with
every state and step function evaluated; its list of required premises now holds `i1_c` beside the others.

**Counts in earlier entries.** `28-the-oracle-after-each-change.md` and
`28-the-oracle-switch-and-the-cost-of-a-snapshot.md` name three state functions for a change; a change now runs
four. `30-the-effect-row-case-the-two-acceptance-cases-and-their-witne.md` names an edit for each of fifteen
functions; the case now holds sixteen edits. The doc comment of `engine::evaluate` counts the state functions as
the code runs them. Decision 14's timing in the second of the entries of #28 was taken with three state
functions. With four, `i1_a` and `i1_c` each build a delivery map. A release comparison on a two-source burst
with 32 stored events found that the extra work cost more relative to `check_state` alone than to a full
snapshot and evaluation. The I1 burst case over the seed file took about 2% longer end to end on the same host.
The snapshot keeps no delivery cache: that cost does not warrant storing a second index of its records.

**Choices.**

- *A state function at every change, and no end condition.* A second event stands from the commit that stores
  it, so the snapshot of that commit names the clause, the delivery and the store time. An end check alone would
  name it only where nothing else failed first, and through a plan row only where the plan holds the delivery.
- *The predicate binds every event.* A form that binds only events without a correlation id was weighed, since
  a row's event is such an event. The row match is narrower because a completion is no row's event, while the
  clause is about the store.
- *One violation for each delivery, with the delivery as its concern.* Naming "the second" event would read key
  order, which is the defect. The failure text prints the delivery id.
- *The map changes, and no helper stands beside it.* The ticket built both forms, and both pass its unit cases:
  by its count a helper that returns the deliveries with two events is smaller by one changed production line,
  32 against 33, and the changed map leaves the module three lines shorter afterwards. The changed map is taken
  on the second count, and it leaves no value that depends on key order for a later caller.

**What stays outside.** A repeat of a delivery whose stored event is bound, `Handled` or correlated. The rig's
listed workloads repeat a delivery inside one read, or across reads while its stored event is `Pending`, unbound
and without a correlation id, so a kernel whose lookup misses a bound, `Handled` or correlated event stores no
second event in any listed case. The rule judges a second event of such a repeat wherever a workload reaches it,
and that workload is a later ticket's. The planted break of the ticket fails seeds that
`sim/seeds.txt` holds already, so the seed list gains no line. The premise rows of the witness sweeps name no
row for `i1_c`. The other clauses that the specification leaves without a predicate (I1.d, I1.g, I1.h and those
of invariants 2, 3, 5 and 6) wait for their own evidence.
