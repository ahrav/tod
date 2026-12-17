# A rig test finds its seed by a search at run time
Area: Simulation rig

This entry adds to `29-the-tod-sim-binary-its-command-line-and-the-seed-list.md`, which gives the seed list its
rows. Each port call of a verb that the running fault plan answers takes its draws, so one such call more or one
fewer can move every schedule behind it: a seed is a schedule only for the kernel it was read on.

**A searched test.** It states the schedule it needs as a premise over one run, read from the engine's test hooks,
the trace, the witness counters and the oracle's counts of premises, never from a seed's value. It walks a fixed
range of seeds in order (the seeds below a bound whose cohort enables the fault words the premise needs, where the
scenario enables its cohort's words alone, aims no episode and forces no such fault by a hook, or of one cohort, or
of one cohort and one episode digit), takes the earliest seed whose run reaches the premise, and judges that run
under the oracle. `first_seed` (`crates/tod-sim/tests/support/search.rs`) walks on threads of the test's process,
one thread a run. A premise names the schedule and leaves the verdict and every count under test to its conclusions,
so a search runs with the oracle off and the found run runs again with it on; a count that marks the schedule, such
as one failed source read, stays in the premise and is read again on the judged run. By ticket 271's rulings the
nested step's twin keeps its verdict in its premise, the twin of the crash before the acknowledgement the four
counts its conclusion asserts again, and the twin of the lost registration reply runs a candidate with the oracle on
for the registration rule's count and ends its search at a failing one, passing over no failing run. The twin of the shared operation's row asks beside its published premise that slot 1 puts no operation behind slot 0's first commit inside the request, since the first nested step alone left it red under three changes of one port call.

**Failed-seed lines.** A failed-seed line whose defect a premise can state is guarded by a searched test, and the
line stays in `sim/seeds.txt`. The seed command runs the binary's registered cases at that seed. When the line names
a unit test, that test replays the failure. A later ticket that adds such a line adds its searched test in the same change.

**A miss.** A search that finds no seed fails with the count of seeds tried and the premise's text. Its reader reads
the change that brought it against the premise, in this order. First, the change broke what a condition of the
premise rests on: the change is wrong, and the pinned test beside the searched one, where one stands, fails with its
own message. Second, the schedule moved out of the range: the range is widened by doubling its bound, as is a range
whose search ends behind its middle. Third, the change made a condition of the premise unreachable in the rig: the
premise is restated, and the change that restates it names the condition and why the old one cannot hold. No seed is
pinned in a search's place, and no premise is narrowed to pass over a failing run.

**Pinned-seed tests.** A test that names a seed stays beside its searched twin. It may leave once the twin has stood
through a landed change of a verb's port calls, as a change of deletions alone; where a count that the rig computes
and the pinned test asserts would become a condition of the twin's premise, it leaves only behind a recorded ruling.

**A count corrected.** `194-the-oracle-judges-invariant-11-by-the-rule-fact-paths.md` and
`210-the-oracle-names-a-second-event-of-one-delivery-under-i1-c.md` say that the edited-value case holds sixteen
edits and that sixteen are rejected; it holds seventeen, the seventeenth passing the `confirmed` snapshot to
`fact_paths`, and `crates/tod-sim/tests/replay.rs` asserts 17.

**Ticket 215's count of moved cases.** `215-claim-refuses-under-the-store-s-pause.md` says that five cases of the
simulation rig's engine rest on the claim's earlier calls; seven moved with the claim's read of the store's row, and
the one that entry leaves unnamed is `a_lost_registration_reply_still_counts_the_durable_wait`, which holds seed 278
where it held 362. On the tree that holds ticket 215, six of the ten searched tests found the seed they found before
it and four found another: the seed-list test 2935 where it found 1351, and the twins of the lost claim reply (2242),
of the overtaken claim (146 and 186) and of the lost registration reply (278) the seeds that ticket 215 gave their
pinned cases.
