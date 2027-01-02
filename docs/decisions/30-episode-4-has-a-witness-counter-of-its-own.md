# Episode 4 has a witness counter of its own
Area: Simulation rig

This entry amends `30-the-effect-row-case-the-two-acceptance-cases-and-their-witne.md` and
`30-second-review-changes-to-the-tasks-scenario-s-effect-rows.md`, and it replaces the closing paragraph of
`28-the-engine-s-witness-counters.md`. The rest of each entry stands.

**Which witness stands for which episode.** Rows 11 and 13 stand for episodes 1 and 2: the engine counts each
only where its episode took effect, as the engine's entry says. Episodes 3 and 4 have counters of their own,
`episode3` and `episode4`. Row 4's counters, `row4.record_receipt` and `row4.reconcile`, count the state: a
closing verb answered `Confirmed` after the cancel, with the operation stored `Confirmed` under the receipt of
its held write. The engine's entry said that row 4 stands for episode 4 and that episodes 1, 2 and 4 have no
counter of their own; this paragraph replaces those two statements.

**The reason.** A drawn lost answer reaches row 4's state with no episode. With episode 4 taken out of the
`sim::i2::` shape's episodes, `row4.record_receipt` still counts at seeds 3, 27 and 29 and `row4.reconcile` at
seeds 12, 18, 46 and 54, measured with the slot's role order drawn (seeds 39 and 20 under the rotation that the
draw replaced), and the sweep passed. The specification asks for a witness of each of the four episodes within the seeds 0 to 63,
so the sweep needs a counter that episode 4 alone moves. The second review of the effect rows found the gap,
and the decision panel upheld the finding, three seats of three.

**`episode4`.** The engine counts `engine::witness::EPISODE_4` in `Engine::before`, at the port call where the
fault plan fires episode 4: the first `deliver` inside `dispatch` of a task the workload plan cancels. The plan
answers that call with the apply-and-fail grant, the wrapper applies the grant to the same call, and the
destination takes the write and loses its response. The trace holds the `KIND_FIRED` decision with the value 4
from the same call. The engine's file is ticket 28's, and this ticket's edit of it is the constant and the
count. The fault plan's file stays as it is: the engine reads the firing from the plan's `fired` flag, as it
does for episode 1.

**The sweep's list.** The sweep requires nineteen witnesses: the eighteen of the second review entry and
`episode4` in a case under `sim::i2::`. `witness::episode_4_s_counter_counts_each_firing_of_the_episode` of
`tests/tasks.rs` holds the counter, at each seed from 0 to 63, equal to the count of `KIND_FIRED` decisions of
value 4 in the trace. It runs the case's shape and the shape whose profile lists episodes 1 and 3, where every
lost answer is a drawn one and the counter stays at zero.
