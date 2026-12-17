# A rig test finds its seed by a search at run time
Area: Simulation rig

This entry adds to `29-the-tod-sim-binary-its-command-line-and-the-seed-list.md`, which gives the seed list its
rows. Each port call of a verb that the fault plan answers takes its draws, so one such call more or one fewer in a
verb can move every schedule behind it: a seed is a schedule only for the kernel it was read on.

**A searched test.** A searched test states the schedule it needs as a premise over one run, which reads the
engine's test hooks, the trace, the witness counters and the oracle's counts of premises, and never a seed's value.
It walks a fixed range of seeds in order (the seeds below a bound whose cohort enables the fault words the premise
needs, where the scenario enables its cohort's words alone and aims no episode, or of one cohort, or of one cohort
and one episode digit), takes the earliest seed whose run reaches the premise, and judges that run under the oracle.
`first_seed` of `crates/tod-sim/tests/support/search.rs` walks on threads of the test's own process; each run uses
one thread. A premise names the schedule and leaves the verdict and every count the test asserts to its conclusions,
so a search runs with the oracle off and the found run is made again with the oracle on. Ticket 271 rules three
exceptions: the nested step's twin keeps its run's verdict in its premise; the twin of the lost registration reply
runs a candidate with the oracle on for the registration rule's count and stops at one whose run fails; and the twin
of the crash before the acknowledgement keeps in its premise the four counts its conclusion asserts again.

**Failed-seed lines.** A failed-seed line whose defect a premise can state is guarded by a searched test, and the
line stays in `sim/seeds.txt` as the record of what failed and at which seed; the seed run keeps replaying it. A
later ticket that adds such a line adds its searched test in the same change.

**A miss.** A search that finds no seed fails with the count of seeds tried and the premise's text. Its reader reads
the change that brought it against the premise, in this order. First, the change broke what a condition of the
premise rests on: the change is wrong, and the pinned test beside the searched one, where one stands, fails with its
own message. Second, the schedule moved out of the range: the range is widened by doubling its bound, as is a range
whose search ends behind its middle. Third, the change made a condition of the premise unreachable in the rig: the
premise is restated, and the change that restates it names the condition and why the old one cannot hold. No seed is
pinned in a search's place, and no premise is narrowed to pass over a failing run.

**Pinned-seed tests.** A test that names a seed stays beside its searched twin. It may leave once the twin has stood
through a landed change of a verb's port calls, and then as a change of deletions alone. Where an assertion of the
pinned test is a count that the rig computes and would become a condition of the twin's premise, the pinned test
leaves only behind a recorded ruling.

**A count corrected.** `194-the-oracle-judges-invariant-11-by-the-rule-fact-paths.md` and
`210-the-oracle-names-a-second-event-of-one-delivery-under-i1-c.md` say that the edited-value case holds sixteen
edits, and the first says that `edits.rejected` counts sixteen; the case holds seventeen, the seventeenth passing
the `confirmed` snapshot to `fact_paths`, and `crates/tod-sim/tests/replay.rs` asserts 17.
