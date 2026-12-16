# A repeated registration counts a witness of its own
Area: Tasks scenario

This entry adds to `164-witnesses-for-wait-arrivals-and-applied-registrations.md` and to
`164-a-push-during-registration-row-5-by-its-applied-commits-and.md`, and replaces none of their statements. It
comes from the short review round behind the step 164-probe-rest (finding C7).

**The witness.** Decision 11 of issue 17 gives `sim::i3::` a repeated registration. The run step makes one where the
run enables `duplicate`: `register_wait` again for a row whose wait the lease's task has stored, with a deadline one
millisecond past the one a first request would carry at the store's time. Until this entry no counter recorded that
the call happened, so a plan or a run step that offered no such call passed the sweep. `wait.again` now counts each
repeated registration that the kernel answers `Ok`, in `roles::waits::register`, where `row3.again` counts the
repeat of an effect row's request. A first registration, a step that names a stored wait, a refused call and a call
that no lease value backs count nothing.

**Where it is asked.** The sweep lists `wait.again` under `sim::i3::`. The plan test
`the_repeats_and_the_closing_verb_follow_the_cohort` runs each of the three wait cases at seeds 0 to 63 and reads 0
at every seed whose cohort lacks `duplicate`, and a count above 0 at some seed of each case.

**Figures.** One run of the release binary at each seed of 0 to 63 on the build host; the rig is deterministic, and
two runs of one build gave 448 equal report lines. `wait.again` counts 102 at 27 seeds of `sim::i3::`, 53 at 28
seeds of the crash case and 67 at 30 seeds of the stale-holder case, first at seed 2 in each. The count is a witness
alone: the trace holds no record of it, so no digest moved. Of the 448 report lines of the binary's seven cases, 85
gained the name in their witness list and differ in nothing else; the other 363 are equal.
