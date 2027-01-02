# PM-Bench counts a commitment with no on-time or late action as a miss
Area: Benchmarks

This replaces the miss rule of `65-pm-bench-counts-actions-by-close-and-keeps-channel-cues-betw.md`. That
file's other rules stand: a channel cue lies strictly between two activity steps of its day, a packed day moves
its last step, and the host checks a correlated arrival against its announcement's task.

**The reading.** A commitment counts as acted on only by an on-time or late action at or before 22:00 of its
due day, and the first such action is its counted action. A live commitment, one that is not cancelled, with no
counted action is a miss. Every other action is a false alarm: one before the due instant, past the late
window, after 22:00 of the due day, for a cancelled commitment, for no commitment of the week, or after the
commitment's counted action. So a commitment acted on only before its due instant or only past its late window
is a miss, and that action is a false alarm beside it. An early action leaves a later on-time or late action
its hit, as before.

**The partition.** Each live commitment counts in exactly one of on-time hits, late actions and misses, so the
three counts add up to the live commitments of the week. Under the replaced rule a commitment acted on only at
a wrong time stood in none of the three.

**Against the issue's sentence.** Issue #65 says: "A miss is a commitment that is not cancelled and never acted
on by the end of its day." By its letter an early or past-window action by 22:00 clears the miss, which is the
rule of the replaced file. This entry reads "acted on" as "given an on-time or late action by 22:00 of its due
day", so it differs from the letter of that sentence. The reason: an arm that acts on a commitment only at a
wrong time has not kept it.

**Who confirmed it.** The campaign's decision panel confirmed this reading, three seats of three, and the lead
ruled that it stands. The replaced file took the letter of the sentence in a fix step that did not hold the
panel's ruling; this entry restores the rule that
`65-pm-bench-keeps-a-seeded-week-by-a-stored-wait-a-ledger-and-a.md` states under "The windows".

**Where it stands.** `pm_week::judge` holds the rule, and its unit case
`the_judge_counts_one_hit_for_a_commitment_and_every_other_action_a_false_alarm` holds that an early action
alone and a past-window action alone each give one false alarm and a miss for that commitment. The oracle of
`crates/tod-sim/tests/bench_pm.rs`, written apart from `judge`, counts by the same rule, and the control
`controls::the_oracle_and_the_judge_count_each_kind_of_wrong_action_alike` holds both to literal counts on a
hand-made week with a commitment acted on only early and one acted on only past its window. Where the
seeded-week entry says under "Controls" that the oracle counts by the miss rule of the replaced file, the
oracle counts by the rule of this entry.

No score of a drawn week depends on the choice between the two rules: the baselines act only inside a
commitment's on-time or late window and the stored wait only at a settled wait, and the graded cases hold both
for each seed they run.
