# A push during registration, row 5 by its applied commits, and a park with no open wait
Area: Tasks scenario

This entry adds to `164-witnesses-for-wait-arrivals-and-applied-registrations.md`. It replaces that entry's
definition of `wait.push_during_registration`, states where its two row 5 counts stand against the plan's entry
for this step, and adds one role action. It also replaces one figure of
`164-the-probe-s-checks-of-the-wait-cases-and-the-limits-of-their.md`. Every figure below is one run of the
release binary at each seed of 0 to 63 on the build host; the rig is deterministic, and two runs of one build
gave 448 equal report lines.

**A completion pushed during its registration.** `wait.push_during_registration` counts a push of a planned
completion that the engine takes while a `register_wait` or a `commit_step` that names the completion's wait is
in flight and the store holds no wait of that id. The earlier entry counted every push taken while such a call
was in flight. A step that names a stored wait again is such a call, so that count held 187 pushes in `sim::i3::`
and still held 186 under a plan that releases a racing completion only once its wait is stored. With the store's
reading in the count, that plan counts 0 in each wait case, and the plan as it stands counts 104 pushes at 53
seeds of `sim::i3::`, 54 at 39 seeds of the crash case and 48 at 35 seeds of the stale-holder case. The sweep
asks the count in `sim::i3::`, and `witness::a_named_seed_pushes_a_completion_while_its_registration_is_in_flight`
asks it at seed 0. The count stands in `crates/tod-sim/src/engine.rs`, a file of issue 28, by the lead's answer
to the request `164-review-racing-witness`: it adds one counter, reads the store, and changes no rule and no
schedule. The count is of the source push; the intake of the pushed completion can follow the registration.

**Row 5 by the applied commit.** The two counts follow
`28-witnesses-count-the-commit-and-grant-that-took-effect.md`. `row5.register` counts the applied commit of a
`register_wait` that creates the wait, where the verb began with its completion `Pending` and no wait stored.
`row5.early` counts, at an applied `intake` commit, each event it creates with a correlation id whose wait is
absent: row 5 of decision 12 of issue 17 names this witness "an early completion stored", and the commit that
stores it is where a kernel that discards it would differ. The plan's entry for this step named the registering
commit for both counts; the earlier entry had placed `row5.early` at the intake commit, and this entry keeps it
there. A step that registers its wait beside a pending completion counts under neither name, since the
registration rule counts a premise for `register_wait` alone; of a step's mark it reads the compartment of each
wait the step stores, with no premise. The `reorder` word lands at the same intake commit, for a completion
stored before its wait or after the wait settled, where the run enables the word.
`engine::tests::work::row_5_counts_the_applied_commits_whose_replies_are_lost` makes the store apply and report
`Unavailable` at each intake commit that stores an event and at the commit that creates the wait: each count
reads 1, the registration rule counts one premise, and the run reports `reorder` at the seed whose cohort enables
it. In the three wait cases no registration counted by `row5.register` lost its reply, and two intakes counted
by `row5.early` lost theirs, at seeds 30 and 47 of `sim::i3::`; the sweep's lines for row 5 stay as they are.

**A park with no open wait.** In the fault phase the run step offers a park once every row of the lease's task
is handled and no wait of the task stands `Open`. The call is legal and a correct kernel refuses it with
`IllegalTransition`. The role fails the step as `unclassified-error` where the park is answered `Ok`, where the
stored task reads `Waiting` behind the call, or where it reads `Pending` under the lease's token and the slot's
view read it `Running`: since ticket 174 a park of a task whose `woken` bit is set stores `Pending`. A park that
applied with its reply lost fails in either stored form.
`park.no_open_wait` counts an `IllegalTransition` answer behind which the task reads `Running`; a task that
another slot cancelled or finished inside the call counts nothing and fails nothing. The attempt rests until a
record changes, as every attempt of the rig does. The sweep asks the counter in each of the three wait cases:
it counts 62 refusals at 30 seeds of `sim::i3::`, 102 at 37 seeds of the crash case and 114 at 44 seeds of the
stale-holder case. A task of effect rows alone is offered the park too, so `sim::i2::` counts 242 refusals at 61
seeds. A scratch kernel that admits a park with no open wait fails exactly those seeds of each case, the first
at seed 2 of `sim::i3::` and at seed 0 of each `sim::i6::` case.

The offer moves the schedule of each run that reaches it: 32 of 64 digests of `sim::i3::`, 37 of the crash
case, 50 of the stale-holder case and 62 of `sim::i2::`. Every witness of the sweep is still reached. The first
seed of one line moved: `row4.record_receipt` under `sim::i2::` stands first at seed 49, where it stood at seed
3, and at 4 seeds, where it stood at 6.

**What stays unjudged.** A kernel that parks without its check of the open wait it rests on still passes every
seed of 0 to 63 of the three wait cases at the moved schedules. The unit case
`roles::waits::tests::a_park_whose_witness_a_second_settlement_overtakes_is_refused_and_the_task_stays_running`
fails that kernel: its task holds two waits, the first settles while the task runs and sets the task's `woken`
bit, and a second settler times out the park's witness ahead of the park's commit with a check of the task's
version and no put of its row, so the park's check of its witness alone refuses the commit. The earlier unit case
`roles::waits::tests::a_park_whose_wait_settles_first_is_refused_and_the_task_stays_running` passes under that
kernel since ticket 174: its one settlement puts the task's row with the bit set, so the park's commit conflicts
on the task's key and plans again.
This replaces the count of 141 parks in the probe's entry, which belongs to the schedules before this change: at
the moved schedules a scratch counter holds 140 parks applied behind an open wait (82 in `sim::i3::`, 29 in each
`sim::i6::` case), 10 answered with another error and none that a settlement overtook. That entry's statement of
the limit stands.
