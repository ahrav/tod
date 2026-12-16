# A planted writer that records no cause
Area: Simulation rig

The stored-records specification of invariant 11 (issue 189) names among its wrong writers one that records no
cause. The rig plants it in its own ports, as a control of its oracle. Each filled slot has one gate, shared by
its six wrapped ports, and the gate holds the switch `no_cause`. With the switch on, the store wrapper's
`commit`, the switch's one reader, replaces the `cause` of each trace entry among the transaction's puts with
`Cause::Unrecorded` before the adapter sees the transaction; the guards, the other puts, their order and their
expectations stay. The engine sees the same call either way, since `Call::commit` carries no cause. The world
keeps the switch, and `World::wire` passes it to the gate of each slot it fills, a refill's fresh gate among
them. The kernel, its verbs and the in-memory adapters keep every line and gain no control.

The planted store stands outside the record store port's contract and outside the faults of decision 5: it is a
plant. One function sets it, `engine::planted`, which runs a scenario with the oracle on and the switch on in
every slot's gate. It is visible inside the crate alone, and only the second case calls it. No case list,
shape, profile or seed can set the switch.

The second case, `sim::i11::a_writer_that_records_no_cause_is_rejected`, runs the first case's shape with the
plant under its own name, so its streams, its banner, its report and both replay commands carry one name
(decision 10), and it judges with the oracle on whatever the oracle argument says. It turns the planted run's
verdict around: a run that failed with `I11.W7` passes; a run that passed fails with the failure id
`plant.unrejected`; a run that failed with any other id fails with that id. The rest of the report stays the
planted run's: its digest, its fault words, its witness, premise and call counts.

The case stands in `replay_cases::CASES` beside the two acceptance cases, outside the sweep's list, since the
sweep asks that a run with the oracle off judges nothing. It and the edited-value case judge whatever the oracle
argument says; the all-words case runs with the oracle the argument names. The binary replays the case where
`--case` names it, as the test `the_binary_replays_the_planted_control_of_invariant_11_where_its_name_is_given`
of `crates/tod-sim/tests/replay.rs` shows at seed 0, and a second graded test under `sim::i11::` of
`crates/tod-sim/tests/tasks.rs` grades it over that list. Every plan of this shape holds an effect row, and a
run that passes ends with a receipt or an `Unknown`, so a planted run that passes has shown a defect of the rig.
A planted run ends at its first fact, so the case shows that the engine hands a run's snapshots to the rule,
that the rule finds the writer's entries, and that a walk's fault becomes `I11.W7`. That the rule compares a
path's end with the engine's map is held by the rule's unit cases and by the probe stage's second writer.

No committed case observes the following, which a reviewer's reading holds: a refill's gate without the
switch, since a planted run fails at its first fact, which may come ahead of any refill; and that the rewrite
leaves the guards, their order, the other puts, their order and expectations, and every field of a trace entry
but its cause as they were.
