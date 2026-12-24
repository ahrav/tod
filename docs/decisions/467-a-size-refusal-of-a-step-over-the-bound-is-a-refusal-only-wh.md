# A size refusal of a step over the bound is a refusal only where its ground held at the last new reading ahead of the call's last read
Area: Simulation rig

The rig's twelfth case, `sim::i6::a_step_over_the_bound_is_refused_under_its_lease`, has its run steps send three
steps with more intents than one commit holds, and the role judges the kernel's `TooLarge` of such a step by the
states of the store inside the call. The rules are obligations on the states that the case reaches, and the entry
adds no record to the catalog of issue 17. With the oracle off no window opens and a size refusal is taken as
answered, so both settings give one digest.

**The ground.** `Ground::Step { task, park, wait }` has stage `Size`. `slot::opens` names a step that parks or
continues where `destinations.len() + 2 > TRANSACTION_BOUND`: one entry for each intent, the lease's fence and the
task's put pass the bound of 64 from 63 intents on. Under a lease `slot::grounds` gives such a step one ground,
with the lease's task, `park` for `StepEnd::Park`, and `wait` as the first wait that the step names. It holds in a
snapshot where the task's row is `Running` and the step is one of three:

- a step that continues;
- a park that names a wait with no stored row, where no `Pending` event of the task's compartment, unbound or bound
  to the task, carries that wait's correlation id;
- any other park, where an `Open` wait of the task stands.

The three cases read the first wait that the step names. They are the states in which the kernel may answer such a
step by its size where the step names one wait at most, under a correlation id that the plan gives to the lease's task
alone, which is every step that the role sends: the task runs, and a park is one that the kernel would admit. Two other
parks are ones that the kernel admits and this ground does not hold for: a park that lists the pending completion of
the new wait it names beside another `Open` wait of its task, and a park that names a settled wait ahead of a new one
where no `Open` wait of its task is stored. A role that sends either brings its arm.

**The cut.** `engine::Held` gains `at`, three answers of its ground, and `reads`, the distinct readings of the
call. `at[0]` is the answer in the latest state that `take` saw. `at[1]` is that answer as of the call's last new
reading. `at[2]` is `at[1]` as it stood ahead of the call's last read. At the start mark all three hold the answer
in the start state. `Held::read` copies `at[1]` into `at[2]` and then, for a reading equal to none before it,
copies `at[0]` into `at[1]` and keeps the reading. Readings are equal by what was asked and by each row's key and
version, as `465-a-settlement-wakes-its-wait-s-task-a-finish-stands-on-a-stat.md` states. `Run`'s `reading` hands
each reading of a slot with a verb in flight to the slot's first held ground of stage `Size` and to the watch of
that entry, and builds the `Reading` once. `Engine::window(slot, Stage::Cut)` answers for that ground a window with
`refused` as `at[2]` and `passed` as its negation. `Cut` is the stage of no ground, so what decision 426 says of
`Stage` and of `Run`'s `window` holds for `Protected` and `Size`. The two bits of the landed window stay as they were.

The refusal rests on rows that the kernel reads a second time and finds as they were. While the lease stands, the
ground of a step that the role sends never turns from failing to holding inside the call: a task that stopped running
runs again under a new token alone, a wait under an id that the plan gives to one task is registered under that task's
lease alone, a settled wait does not open again, and the pending completions of an absent wait only grow. So a ground
that holds as the kernel makes those second reads
held at the last new reading, which is one of them or lies ahead of them, and the judge asks it there. The third
answer has a reason of its own: behind a size refusal the kernel reads the lease's task row once more, so that a lost
lease answers by the fence. The refusal did not rest on that last read, and where the row moved ahead of it the read
is a new one.

**The role form.** `TaskPlan` gains `bulk`, false from `TaskPlan::new` and in every other listed case.
`plan_tasks::BULK` is `TRANSACTION_BOUND - 1`, 63, and `bulk_request(n)` is an intent of kind `bulk<n>` to the first
destination. In the fault phase of a plan with `bulk`, `roles::tasks::Run::step_row` sends three forms, each at most
once a slot and each with `BULK` distinct intents:

- form 0, where every row of the lease's task is handled and an `Open` wait of the task stands: a park that names no
  wait, in the place of the landed park;
- form 1, at the first row whose event is not handled, where that event is `Pending` and bound to the task: a
  continuing step that handles the event and, at a wait row, names the row's wait;
- form 2, at that row once form 1 is spent, where the row's wait has no stored row: a park that handles the event and
  names the row's wait.

A form is spent at its pick. The choice reads the plan's order, and no minted id and no scan's order. The run roles of
one scenario share the count of their steps over the bound that stand in flight, and no form is picked while `STANDING`,
2, of them do. One such step makes 131 to 137 port calls where nothing moves its rows, and three frames may stand. Ahead
of that limit the unchanged kernel failed the case at seed 59,993 as `liveness-bound`, at the run's cap of 1,200 calls:
three such steps stood at once and the fault phase made 1,046 calls against its bound of 600. A form passed over at the
limit keeps its flag.
`over_the_bound` makes the call under the slot's lease with the attempt key `("bulk", plan ordinal, row)`, and
`MAX_ROWS` as the row of form 0. A pick whose key the slot's memory holds on the current stamp (the run's commit
count, the store's time, the count of pushes and the phase) makes no call: it spends the form, and the row's own step
goes on in the same role step. A move of any part of the stamp, by any slot, releases the key.

**The judge and the witnesses.** `TooLarge` counts the form's witness and goes to the landed `windowed` with the
window of `Stage::Cut`: a refusal where that window is absent or `refused`, and else a failure of the run as
`unclassified-error`. The witnesses are `STEP_TOO_LARGE`, by form `bound.park_too_large`, `bound.step_too_large` and
`bound.named_too_large`. Every other error counts `STEP_OTHER`, `bound.step_other`, and takes the landed class of a
step's error. `step_moved` reads `IllegalTransition` there as a precondition that moved where the task no longer runs,
or where the step parks and the store behind the call admits no such park. For a park that names a wait with no stored
row that is where `Ground::Step` does not hold, beside a pending completion of the wait. For any other park it is where
no `Open` wait of the task stands, under the named id where the park names one. The ticket reads every park by the
`Open` wait alone. A refused park stores nothing, so for a new wait that reading is true in every state, and an
`IllegalTransition` in the place of an owed `TooLarge` would pass. An `Ok` is taken as a step that committed, and a
park that answers it gives up the slot's lease value. The
role form alone asks for `Stage::Cut`; the landed judges of a bind, a mark and a finish keep `Stage::Size`. The
table `WITNESSES` of `tests/tasks.rs` asks each of the four counters at a dev seed of the case.

**The case.** `scenarios::waits::I6_BOUND` is evidence for invariant 6 and stands behind the two landed cases of
`sim::i6::`. `I6_BOUND_SHAPE` is `I6_CRASH_SHAPE`, mixed rows with drawn crashes, on two to three slots with a cancel
set of one. Its run draws the shape's plan, sets `bulk` and runs the `tasks` scenario under `captured`.

**The sentences this entry changes.** Each stands in
`426-a-size-refusal-of-a-bind-a-mark-and-a-finish-is-a-refusal-on.md`, which keeps its bytes.

> A continuing step and a park over the transaction bound have no size window and keep the wildcard arm.

With the oracle on, a step of 63 intents or more that parks or continues now has a size window, and the role that sends
it judges its `TooLarge` by the cut. The sentence still holds for a step of fewer intents that passes the bound by its
other entries.

> At the start mark of a verb that `slot::opens` names, a bind, a dispatch or a finishing step, with the oracle on, the start hook builds one snapshot of the world, opens one `Held` for each ground that `slot::grounds` gives the verb there, and takes that snapshot as the window's first state; every start mark removes the slot's earlier windows.

`slot::opens` now also names a step of 63 intents or more that parks or continues.

> The cost is one snapshot of the world at each bind, dispatch and finishing step with the oracle on, and no decision is drawn for it; with the oracle off no window opens.

The snapshot is now built at a step of 63 intents or more that parks or continues as well, and with the oracle on a
verb with a size ground builds one `Reading` for each read that the wrapper reports.

> Every other verb gets no size ground.

A step of 63 intents or more that parks or continues under a lease now gets `Ground::Step`.

> `TooLarge` of a bind, a dispatch and a finish now passes the judge `windowed` ahead of `classify`; in every other verb it keeps the wildcard arm.

`TooLarge` of a step that `over_the_bound` sends now passes `windowed` too. The role's steps under the bound keep
the wildcard arm.

**Limits.** The cut serves a step over the bound alone. No role sends a step of 63 named intents of which some are
stored. The case `sim::i4::a_size_refusal_rests_on_one_state_of_the_chain` does not set `bulk`, since its plan draws
effect rows alone and no park of it has a witness wait. Forms 1 and 2 share one attempt key at a row, so a form 2
picked in the state that form 1 left is spent with no call. An `Ok` of a step over the bound is judged by no clause of
this entry. The landed rules judge what an applied commit of such a step leaves: `commit_step` reads the store behind
the call's first applied commit, and `end_operations` fails I2.m for each operation left `Intended`, unless its task is
cancelled or the operation stands behind a blocked row. The store refuses a commit over the bound, so no such commit is
reachable with the kernel and the store as they stand. The limit of two
steps in flight keeps no run below the cap by construction. Over seeds 0 to 219,999 the unchanged kernel passes the
case, and its largest run makes 1,151 port calls, at seed 64,729; that is a sample and bounds no other seed. A limit of
one leaves more room, and six of the 13 distinct planted kernels below then pass every seed of 0 to 1,023.

**Regression seeds.** The 15 planted changes of the kernel's step plan that ticket 467 lists each fail the case, in
a scratch copy of the kernel of `e50ddda5` with the rig of the commit that writes this sentence. The first review of the
draft changed when a form is picked, so the walk was made again there. Seven fail at no seed that the list held ahead
of the ticket, and three lines hold them, each the first failing seed of its rows among seeds 0 to 1,023, all as
`unclassified-error`:

- seed 721: g059, the second read of the guards and waits behind a size refusal made and its answer left unused;
  c606w, the check of a park's stored witness wait left out for a park; c607w, that check kept only where the step also
  puts the wait; and g055, that check dropped as it is added;
- seed 537: g060 and g060s, that second read not made, which are one kernel;
- seed 438: g061, the second read of the intents, the handled events and the task made and its answer left unused.

The probe of the ticket planted one more change: the size branch answers `TooLarge` with none of its three second
reads made. It fails the case at 22 seeds of 0 to 1,023, as `unclassified-error`, and at none that the list held, so
seed 115, the first of them, is a fourth line. Seven other changes of the probe pass the case at each of those
seeds, so the case judges none of them: the second read leaves out the task's row, the intents or the handled events,
or reads the guards and no put, or reads the completions of one page; the size test refuses from 64 entries on; the
read of the lease behind the refusal is left out. The ground reads the task's state, a park's `Open` wait and a new
wait's pending completions, and no version of a row that the step puts.

The seven ticket rows listed under seeds 721, 537 and 438 fail by form 0, the park that names no wait.
c619w fails at 537 and c620w at 721. The other six
fail at seeds that the list held: g057, g058, g058s and c630w at 3, c610w at 38 and c632 at 32. The unchanged kernel
passes the case at every seed of 0 to 1,023. For each of the eleven cases that the list held ahead of the ticket and
each of those seeds, the whole output line, digest and verdict included, equals that of the default branch at
`e50ddda5`: 11,264 of 11,264.

**Doc comments the comment check refused.** Each was refused by the worker's comment check, so the item stands with no
doc comment, and this entry says what it would have said. `plan_tasks::BULK`: with the lease's fence and the task's
put, `BULK` intents pass `TRANSACTION_BOUND` by one entry. `plan_tasks::bulk_request`: an intent of kind `bulk<n>` at
the destination of fixture ordinal 0. `slot::oversized_step`: the three steps of the paragraph "The ground".

**What waits.** Each has no line here. A clause on a step over the bound that commits comes back with a row or a
wrong build that makes such a step commit: the store refuses a commit over the bound and the role calls the kernel
itself, so the clause would be failed by nothing. The clause `reads.room`, on a finishing commit's reads of the
counted rows past its room, waits for the probe of the rig's rows once both tickets of this round have landed, or
sooner for a kernel ticket that changes what a finishing step reads. A role that steps one worker of the kernel over
its slot's gated ports waits for a later ticket of the round. A clause on a timeout stored beside an unread answer
waits for the decision panel's words, asked on a built clause and its rows with the worker role's ticket. A scenario
with a stray role waits for a scenario of the landed rig. The other rows of the rig's list of later work, among them
the cut for a bind, a mark and a finish, wait each for the ticket that first changes its code.
