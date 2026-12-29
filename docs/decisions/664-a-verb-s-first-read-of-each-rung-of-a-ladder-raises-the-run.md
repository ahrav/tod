# A verb's first read of each rung of a ladder raises the run's cap by one call
Area: Simulation rig

A run of the rig ends as `liveness-bound` once its port calls reach the run's cap. The fixture of the listed case
`sim::i4::a_size_refusal_rests_on_one_state_of_the_chain` lays two ladders of 56 and 6 rungs, a verb of the kernel reads
each scope row of its chain by a port call of its own, and on some seeds the unchanged kernel needs more than 1,200
calls for right work. The run's cap now gains one call for the first read of each rung in each verb, so the length of
the chain no longer counts against the kernel. No line of the kernel, of a port or of an adapter changes, no listed case
enters, and no stored form moves.

**The words.** A *verb* is one verb of the kernel between its start mark and its end mark in one slot. A *rung* is a
scope whose id `World::ladders()` holds.

**The credit.** `Flight`, the engine's record of a slot's verb in flight, holds `rungs`, the rungs that this verb has
read. `start` makes the record and `end` removes it, so a verb that a nested step runs in another slot has a set of its
own. `Run::reading` adds a rung to the set at a read of its row by key that the engine granted and the store answered.
`Reading` is the one form in which the engine sees the key of such a read. A page lists no scope row, since no index
entry's kind is a scope. Where the set did not hold the rung, `Core::rung_credit` gains one call, up to
`liveness::PASS_CREDIT`, 1,200, over the whole run. `Run::fail_at_bound` adds the sum to the run's cap.

- The count is one of its own. `Core::credited` takes no part in it, and neither does `credit[1]`, which the liveness
  phase's bound adds, so that bound stays as it was. No seed that was read needs a higher one.
- Another scope row credits nothing, the scopes of the sources and the store's own among them. A read outside a verb
  credits nothing. In a fixture with no ladder no run gains the credit.
- A second read of a rung inside one verb still counts against the cap, and so does each read that a fault refuses.
- The credit draws no decision and enters no report line, so it moves no digest.
- The text of a run that ends at the cap gives the raised cap. It has no clause on the rung credit, also where that
  credit stopped at its ceiling.

**What was read.** The base is `54dc0a39`, whose rig, kernel, core and seed list hold the bytes of `92e8ff88` and
`3bc34ded`. Rows 1 to 5 were read on this change, and rows 6 to 8 outside it at `92e8ff88`, the last two of them on a
scratch form of this credit. Each row is a sample of its own seeds.

| | Lines | At the base | With the credit |
|---|---|---|---|
| 1 | the 13 seeds below, the size case | 13 fail at the cap of 1,200 | 13 pass, with 1,200 to 1,238 calls and 204 to 423 of room under the raised cap |
| 2 | the 13 seeds, the 14 other listed cases | 182 pass | the same 182 lines, byte for byte |
| 3 | the seed list ahead of this change, 15 cases | 1,425 pass | the same 1,425 lines, byte for byte |
| 4 | seeds 0 to 9,215, 15 cases | 138,240 pass | the same 138,240 lines, byte for byte |
| 5 | seeds 0 to 65,535, the size case | 65,536 pass | the same 65,536 lines, byte for byte; 54,554 of them hold a credit, at most 572, and each of those kept 316 calls or more |
| 6 | seeds 65,536 to 9,371,647, the size case | 9,306,112 lines, of which the 13 seeds fail at the cap and none by a clause | not read |
| 7 | further seeds | not read | 1,032,192 lines pass, and each line with a credit kept 297 calls or more |
| 8 | 138,253 lines of the wrong kernel that the next paragraph names | 10 fail at the cap | 1 of the 10 fails |

The 13 seeds are 130758, 372937, 764278, 1054142, 2699014, 2852822, 4915126, 5359935, 5754294, 6716235, 6856905, 7234441
and 9110790. Each has a line in `sim/seeds.txt`, so the seed run makes 1,620 runs.

**What the credit gives up.** The cap read one wrong kernel by its cost alone: one that loads each scope row of the chain
twice. The cap failed it on the 10 lines of row 8, by its count of calls and by no rule. The credit passes 9 of them, and
no rule takes the cap's place, so the rig reads no doubled walk by its cost. A rule against a second read of a rung would
fail right work, since the unchanged kernel reads a rung again inside one verb by right: behind a refusal by size, for
one. A verb that starts again and again still ends at the cap, at most 1,200 calls later than ahead of this change.

**Weighed and not built.** A higher number for the cap passes the 13 seeds from 1,239 on. It says nothing of the next
seed, and it gives the same room to a run whose verbs walk no chain. Of the 10 lines of row 8 it passes 4.

**The sentences this entry changes.** Each file named here keeps its bytes. In
`473-a-listed-case-steps-the-kernel-s-worker-over-the-plan-s-rows.md`, under "The terms":

> The liveness bound gains its phase's credit, and the run's cap is 1,200 plus the credits of both phases.

The liveness bound still gains its phase's credit alone. The run's cap is 1,200 plus the credits of both phases plus the
run's rung credit.

> The credit of a phase stops at `liveness::PASS_CREDIT`, 1,200, so the liveness bound and the cap stay finite whatever
> the passes report, and the cap is at most 3,600.

The cap is at most 4,800: 1,200, at most 1,200 of landed credit in each of the two phases, and at most 1,200 of rung
credit in the run. The credit of passes on passed tasks stands outside that figure, as
`500-a-worker-meets-a-task-at-the-restart-bound-and-no-grant-fall.md` has it. Its sentence on the first form,

> The bound and the cap stay finite, and the cap can stand above 3,600.

now reads with 4,800 in the place of 3,600. Under "The hold" of the entry of issue 473:

> The cap's text gives the raised cap. Both keep their bytes where no pass was credited.

The text of the liveness bound keeps its bytes where no pass was credited. The cap's text keeps them where no pass and no
rung was. Under "The sentences this entry changes" there:

> In the entries of issue 28 on the bound the cap of 1,200 and the terms of the bound hold for a run that marks no pass. A
> run that marks passes adds the credit of its phase to the bound and the credits of both phases to the cap.

The terms of the bound hold as that says. The cap of 1,200 holds for a run that marks no pass and whose verbs read no
rung, and a run whose verbs read rungs adds the rung credit to the cap. Each sentence of the entries of issue 28 that this
one binds is read so. Under "Doc comments the comment check refused" there:

> The doc of `liveness::RUN_BOUND` keeps its base wording: a run that marks passes adds the credits of both phases to the
> figure, at most `PASS_CREDIT` each.

A run whose verbs read rungs adds the rung credit too, at most `PASS_CREDIT` a run. The doc keeps its base wording still.
In `528-a-run-s-start-clears-the-holds-that-dead-runs-left.md`, among the figures at a `PER_WAKE` of 28:

> The run's cap is 1,200 plus the credits of both phases.

The rung credit joins that sum. The figures of that entry's tables stand, since no unit row there lays a ladder.

**A doc comment that stays.** The doc of `liveness::PASS_CREDIT` names the landed credit of a phase alone, and the figure is
now the ceiling of the rung credit too. The ticket keeps this change of the rig inside `engine.rs` and its cases, so the
second use stands here.

**Readings that stand.** The margin of 221 calls in
`426-a-size-refusal-of-a-bind-a-mark-and-a-finish-is-a-refusal-on.md` is a reading of the size case at seeds 0 to 1,023
under the cap of 1,200. The seed 59,993 in
`467-a-size-refusal-of-a-step-over-the-bound-is-a-refusal-only-wh.md` is one of a case that lays no ladder, so the credit
adds nothing to its cap. Each is a reading of its own seeds, and neither ends here.

**The cases.** Four cases stand behind the landed ones of `crates/tod-sim/src/engine/tests/caps.rs`, over ladders of two
rungs and one, and each reads the cap from the port calls of a run that ends there and from the failure's text:

- `a_verb_s_first_read_of_each_rung_raises_the_run_s_cap_by_one_call`: each rung once credits 3, a rung twice in one verb
  1, the rung again in the slot's next verb 2, and the scopes of both sources with the root 0;
- `a_nested_verb_of_another_slot_leaves_the_outer_verb_s_second_read_of_a_rung_uncredited`: the nested verb reads no rung
  in one form and the outer verb's rung in the other;
- `a_rung_read_in_the_liveness_phase_raises_the_cap_and_leaves_the_phase_s_bound`;
- `the_credit_of_a_run_s_rungs_stops_at_the_ceiling_across_both_phases`: the fault phase's verbs read 1,203 rungs and one
  more read follows in the liveness phase, and the cap is 2,400.
