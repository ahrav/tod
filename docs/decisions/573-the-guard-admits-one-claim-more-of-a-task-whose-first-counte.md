# The guard admits one claim more of a task whose first counted claim was counted behind its claiming pass
Area: Simulation rig

The rig credits a hired worker's claims of a passed task outside the ceiling of a phase up to `most_claims()`, 13, by
`500-a-worker-meets-a-task-at-the-restart-bound-and-no-grant-fall.md`, called the entry of #500 below. That entry names a
schedule of a correct kernel that makes a 14th counted claim and meets the guard. This change gives the task of that
schedule one place more in a phase where the late claim is its first counted one. No line of the kernel, the core or a store
changes, no listed case enters, and no record's stored shape moves.
Figures made from `liveness::PER_WAKE` are those of `528-a-run-s-start-clears-the-holds-that-dead-runs-left.md`, at 28.

**The place.** A *late first claim* is a task's first counted claim in a phase where the mark that counts it is of a pass
that made no claim: its run's start or its end, or the end of a claim whose run did not start. `Core::admits_claim` is told
whether the pass whose end mark counts the claim made that claim. Where a task's first counted claim in a phase is late,
`Core::late_first` keeps the task for that phase, and `Core::most_admitted` answers `most_claims() + 1` for it there. The
claim itself is counted and credited as before. Every other task keeps `most_claims()`. Each task with a late first claim has
a place of its own, in the phase that counted the claim, and none carries into the next phase. A late claim that is not its
task's first counted claim in the phase takes one of the task's places, 13 or 14, and brings none.

**The guard's sentence.** For a marked task that holds the place, a bound's failure text names claim 15, `most_claims() + 2`,
and ends in one clause more:

> ; the credit outside the ceiling of the liveness phase stopped at claim 15 of the passed task TaskId(...), where the
> restart rule grants a task that makes no step 13 claims inside one rest and the guard admits one more where the task's
> first counted claim of the phase was counted behind its claiming pass

Every other text of a bound's failure keeps its bytes.

**The place is walked, as `most_claims` is.** A late first claim is of a task that was open at its claim. Its run can commit
a step, which sets the kernel's count of the task to 0, so the walk's 13 grants stand behind that claim. The walk starts at
the last renewal of that claim's lease, which is its grant where nothing renewed it. The 13 grants stand at the terms 1 to 8,
19, 30, 51, 92 and 173 behind that start, inside the walk's window of 321 terms, and the next stands at 334. Seed 423498
shows these marks under the switch of "The rows" at `36db9d5c`: a claim of the fault phase whose run commits its step and
whose end mark counts it as the first of the liveness phase, then 13 claims at those distances behind that mark. The lease
of that claim was renewed at the store time of the mark, 345 terms behind its grant, so the mark is the walk's start there.
Where that run commits no step, the restart rule grants the task 13 claims in all at the most, and the place is room. "The
trade" states what that room costs.

**What is unproven.** That 14 is the most that the unchanged kernel reaches for such a task in one phase.

- The premise of the window is the sentence of the entry of #500 on a second rest, under "Limits": "A second rest of the open
  task inside one liveness phase was not found and is not proven absent."
- By the core's figures a phase that lasts past 10,020 s, 334 terms, behind the walk's start can hold a 15th claim. Measured
  from the grant of the late first claim, that is the earliest instant. At seed 423498, under the switch at 14 at `36db9d5c`,
  the store's last move in the phase is to 10,020 s and 14 ms behind the start, the first instant at which the restart rule
  admits a 15th claim. The phase ends there with none, and no walked line holds one. A line of the unchanged kernel with one
  hired worker that holds one is a defect ticket with its seed.
- With two hired workers the place follows the order of the end marks, which can differ from the order of the grants. One
  worker's run commits a step and its end mark is still to come; the other worker claims the task, and that claim is counted
  first. The late claim is then the second count and brings no place, so the 14th counted claim of a correct kernel can meet
  the guard. Where the late claim is counted first, an older claim of the other worker that is counted behind it can make a
  15th. Both orders are read from the code. Each listed worker case hires one worker, and the entry of #500 leaves a form for
  two to the decision panel.
- Not read: natural lines under the switch at limits of 9 to 12; `I6_WORKER` and `I6_PAGED` under it; natural lines under the
  switch at 14 past the seed 1,572,863 of the walk at `7ff3483c`; why no natural line of that walk at 15 grants or more holds
  the witness; which claimer makes the 14th claim at a limit of 13.

**The fault phase's figure stays measured.** The entry of #500 derives 13 for the liveness phase alone. The place applies in
both phases, and for the fault phase it rests on walks as the figure does.

**The unit rows** stand in `engine/tests/passed_tasks.rs`, with the oracle off.

| | The unit row | What the slot does | It ends in |
|---|---|---|---|
| M | `a_claim_of_an_open_task_takes_its_place_in_the_count_at_the_first_mark_that_reads_it_passed` | a claim whose operation is lost behind the start, then 14 claims | 1 outside at that end; the guard at the 14th claim behind it |
| N | `a_first_claim_counted_behind_its_claiming_pass_has_a_place_more_in_that_phase_alone` | three tasks, below | two `guard.over`, and the liveness bound with the sentence above for the second task |
| T | `the_text_of_the_run_s_cap_names_a_place_more_in_the_phase_that_counted_the_first_claim` | two tasks, below | the run's cap, whose text names claim 14 for the fault phase and claim 15 for the liveness phase, both of the second task |
| E | `a_claim_that_an_ending_pass_makes_brings_no_place_and_one_counted_at_an_end_with_no_start_does` | a scripted pass that claims a passed task and ends; then an open task, claimed, lost and ended with no start, claimed late once more, and 12 claims behind that | the guard at the first task's 14th claim and at the second's 15th |
| F | `a_place_of_the_fault_phase_ends_at_its_fourteenth_claim_and_the_run_s_cap_names_the_next` | a claim of the fault phase counted at its run's start, then 14 claims | the guard at the 15th, which earns nothing outside; the run's cap, whose text names claim 15 for the fault phase |
| K | `thirteen_claims_of_the_kernel_s_worker_behind_a_step_of_a_late_first_claim_meet_no_guard` | the kernel's worker claims and starts in the fault phase, commits the step in the liveness phase and loses the delivery; then 13 claims at the restart rule's distances | 14 counted claims in the liveness phase, no `guard.over` |

M is the moved row, and the five others are new. In the fault phase of N the first task makes a late first claim at its
run's end and the third one at its run's start, and each makes 13 more with no mark. In the liveness phase the second task
does as the first did, and its next claim meets the guard. The third task, late again, has 13 more admitted. The first makes
one claim that its claiming pass counts, one that is counted at its run's end and 11 more, and its 14th counts the second
`guard.over`.

T holds which phase's place the text reads, and which phase the place belongs to. In the fault phase the first task makes a
late first claim and the second, which is passed, is marked at its 14th. The second is then open again and claimed there, and
its run starts and ends in the liveness phase, so that phase counts the claim as its first. It has 13 more admitted there, and
the next is marked.

In K the count that the kernel stores for the task goes from 1 to 0 by the step that the worker's own run commits. K shows
that the worker's marks bring the place and that the 14th counted claim meets no guard. It is one schedule, and 14 as the
most of every schedule stays unproven.

The two tables leave out three more new rows of `engine/tests/passed_tasks.rs`.
`a_task_opened_again_in_the_phase_of_its_late_first_claim_keeps_its_place_there` has a second late claim behind a first one
that ended behind a start.
`the_text_of_the_run_s_cap_names_a_place_more_of_the_fault_phase_behind_the_liveness_start` reads claim 15 for the fault phase
in a text written in the liveness phase. `a_place_of_one_run_gives_the_same_task_of_the_next_run_none` makes a late first
claim in one run, and in the next run the guard marks that task's 14th claim.

Each wrong build was planted alone in a scratch copy, over the 315 cases of the package's module `engine`. A row of the table
is one build. *Landed* counts the red rows that #500 landed, the moved row aside.

| The wrong build | Red among M to K | Landed |
|---|---|---|
| the guard ahead of this change | M, N, T, E, F, K | 0 |
| a place for every task | N, T, E | 8 |
| a place of the fault phase that the task has in the liveness phase too | N | 0 |
| no place in the liveness phase for a task that has one in the fault phase | N | 0 |
| a place for every task of a phase in which one task has a late first claim | N, T | 0 |
| one kept task a phase, the first with a late first claim | N | 0 |
| one kept task a phase, the last with a late first claim | N | 0 |
| a place at a run's end alone | N, F | 0 |
| a place at any late counted claim, first or not | N | 0 |
| a sentence that names claim 14 | N, T, F | 0 |
| a text that reads the liveness phase's places for both phases | T, F | 0 |
| a text that names claim 15 where any task of the phase has a place | T | 0 |
| a place in the phase of the grant | T, K | 0 |
| the start and end flags of the mark read in place of the claiming pass | E | 0 |
| no place at an end with no start | E | 0 |
| a place that a second late claim takes away | E | 0 |
| no place for the third task of N in the liveness phase, and one for the first | N | 0 |
| no upper limit for a place of the fault phase | F | 0 |
| a text that leaves out the fault phase's places | F | 0 |
| a text with the new clause for every marked task | T | 5 |
| a text with the new clause for every task marked in the liveness phase | none | 5 |

**The control.** Here and in "The rows" and "The verdicts side by side", base means `65c0137e8a28` and head means
`ee320a695dfd`, except for the row that names `36db9d5c`. The full walks used those revisions. `e4e329c3649c` changed
how the failure text tests for the extra place, so the comparisons of the three sections were read again, once and on one
host, at `58167b990ec3` against the same base, in new scratch copies built the same way. Each reads as it did:

- *The seed run:* 1,425 lines on each side, equal byte for byte, each a pass.
- *The other walks of the table below:* equal byte for byte, each line a pass and none with `guard.over`.
- *The forced rows:* the table in "The rows" came out with the same counts, for the base and with 0 at `58167b990ec3` in every
  row. In every row but the next, each line equals the base's in every field but the witness. For the row on `36db9d5c` the
  engine's change was laid as `58167b990ec3` has it.
- *The row written at 14 at a page of 1:* 1,362 lines of the base hold the witness. 22 lines of the base fail at the liveness
  bound, and 15 of them hold it: 14 fail at a later call at `58167b990ec3`, and seed 4,321 passes. The other 7 are equal. No
  line that passes at the base fails there.
- *The wrong kernels r1 to r6:* 33, 64, 33, 32, 61 and 62 failing lines on each side, with the 1,425 lines of each equal byte
  for byte and none with `guard.over`.

With the unchanged kernel and the oracle on, each head line equals its base line byte for byte, passes and has no `guard.over`:

| The lines | Seeds | Lines of each side |
|---|---|---|
| the seed run | `sim/seeds.txt` | 1,425 |
| each of the 15 listed cases | 0 to 9,215 | 138,240 |
| `I6_RESTED`, `I6_WORKER` and `I6_PAGED` | 0 to 65,535 | 65,536 each |

**The rows.** The forced lines of the unchanged kernel, each read in a scratch copy of the rig that entered no commit.

- *The switch at L:* the role `Restarts` takes a task while its count stands under L and makes 2 L claims of it at the most.
  The landed role stops at 8 and at 16.
- *Lost:* `Wrapper::deliver` drops every request on its way to the destination, whatever the fault plan granted, so each sent
  operation ends `Unknown` with no write.
- *Written at 14:* lost, and at the end of `Run::stop_faults`, the start of the liveness phase, the count of one task is
  written at 14. The task is the first of the plan, in plan order, that has an open row, is `Pending` or `Running` and holds
  an expiry. The write goes to the store past the engine's wrappers, and the engine's last snapshot is taken again behind it,
  so the oracle judged no such write.
- *A page of p:* the case's stepper is built with `Stepper::paged` at that page. The listed page is 4.

| The row | The case and its page | Seeds | Lines with `guard.over` at the base | At the head |
|---|---|---|---|---|
| (a) natural, the switch at 14 | `I6_RESTED`, 4 | the ten held seeds | 4 of 10 | 0 |
| (a) the same, on `36db9d5c` and on it with this change | `I6_RESTED`, 4 | the ten held seeds | 10 of 10 on `36db9d5c` | 0 with this change |
| (b) lost, the switch at 14 | `I6_RESTED`, 4 | 0 to 65,535 | 77 | 0 |
| (b) lost, the switch at 20 | `I6_RESTED`, 4 | 0 to 65,535 | 117 | 0 |
| (c) written at 14 | `I6_RESTED`, 4 | 0 to 9,215 | 1,294 | 0 |
| (c) written at 14 | `I6_RESTED`, 1 | 0 to 9,215 | 1,362 | 0 |
| (c) written at 14 | `I6_RESTED`, 2 | 0 to 9,215 | 1,408 | 0 |
| (c) written at 14 | `I6_RESTED`, 8 | 0 to 9,215 | 1,288 | 0 |
| (c) written at 14, the switch at 14 | `I6_RESTED`, 4 | 0 to 9,215 | 935 | 0 |
| (c) written at 14 | `I6_WORKER`, 4 | 0 to 9,215 | 475 | 0 |
| (d) natural, and lost | `I6_RESTED`, 1, 2 and 8 | 0 to 9,215 | 0 in each of the six | 0 |

In every row but one, each line of the head equals the base's in every field but that witness. The one is the row written at
14 at a page of 1, a page that no listed case has. There 22 lines of the base fail at the liveness bound. Fifteen of them
hold the witness, and at the head their bound stands higher by the credit of the 14th claim: 14 fail there at a later call,
and seed 4,321 passes. The other seven failures are unchanged. No line that passes at the base fails at the head.
The lead's reading of Scope 5 excepts a forced line that failed at the base's liveness bound with the witness: admitting the
14th claim raises that bound. This page-1 row is the exception submitted for the decision panel's ruling.

In the rows written at 14, 3 to 8 lines of each
fail by `resume.late` on both sides alike. The write rests a task that a step had parked at a count of 0, a state that the
kernel does not store, and the rule still expects its resume. The four such seeds of the listed page pass without the write.

The search outside the repository that the ticket cites read other counts for (b) and (c), without the place: 5 and 16 for
(b), at `f5f8abcf`; 67 for (c) at the listed page and 27 for `I6_WORKER`, at `4c89a990`; 103, 73 and 65 for (c) at pages of
1, 2 and 8 and 51 under the switch, at `7ff3483c`. The change of #500 was laid on `f5f8abcf` and `4c89a990`. Ten other
choices of the written task and a drop at the engine, tried on `36db9d5c`, gave none of the search's counts. The cause of
the difference is not known, so the lines of the table are this change's own rows.

The held seeds are 423498, 645063, 778887, 1043282, 1156595, 1233314, 1263778, 1341839, 1370971 and 1378503. A search
outside the repository found them at `7ff3483c`, whose rig, kernel and core are those of `36db9d5c`, as the only lines with
`guard.over` of 1,572,864 natural lines under the switch at 14, at seeds 0 to 1,572,863. Each stands at an open task of exactly
14 grants at the start of the liveness phase, and at a limit of 13 none of those lines holds the witness. At the base the seeds
423498, 778887, 1043282 and 1378503 hold it.

*For every later lane:* a kernel change that adds a port call at a run's start gives every line of the three worker cases a
new schedule. `062425cc389a` holds one, and six of the ten seeds lost the witness with it.

**The verdicts side by side.** Each of the six wrong kernels r1 to r6 of the entry of #500, planted alone at the base and at
the head, gives the same 1,425 lines of the seed run on both sides, byte for byte. Each failing line is of `I6_RESTED`, and no
line holds `guard.over`:

| Row | It fails by | Failing lines, base and head |
|---|---|---|
| r1 | `arrival-held` 24 and `end_work(I6.i)` 9 | 33 |
| r2 | `rest.early` 32, `arrival-held` 22 and `end_work(I6.i)` 10 | 64 |
| r3 | `rest.early` | 33 |
| r4 | `rest.early` | 32 |
| r5 | `rest.early` | 61 |
| r6 | `rest.early` | 62 |

The entry of #500 has r2 at 32, 21 and 11 and r6 at 60, on a base ahead of `062425cc389a`.

**The trade.** Measured outside this lane with a scratch form of the place, on the search's own rows of `I6_RESTED` and
`I6_WORKER` with a written count, whose construction is not known to be the one of "The rows". They hold the seeds 0 to
9,215, 18,432 lines, at `4c89a990` with the change of #500 laid. With the place the guard sets fewer marks on two wrong
kernels. Both read a task once more at a run's start and clear its count: one at a count of 2 under a token that is a
multiple of 4, the other at a count of 3 and a multiple of 8. At a written count of 12 the first is marked in 36 lines
without the place and in none with it. At 14 the second is marked in 87 and in 15. No line there fails under the guard with
the place or without it.

**The sentences this file changes.** Each file named here keeps its bytes. In the entry of #500, under "The guard":

> So the credit outside the ceiling stops at the count of claims that the restart rule itself grants.

It stops there for every task but one with a late first claim in the phase, whose credit stops one claim later.

> Where a claim's count is at most `engine::most_claims()`, its three passes are credited as above. A claim past it gains none
> of the new terms, and its 16 and 26 stay in the landed sum, inside the ceiling.

The count is at most what `Core::most_admitted` answers, 13 or 14, and a claim past that keeps its 16 and 28 in the landed
sum. Under "The limit past the count":

> A claim past it keeps its landed credit under a ceiling that the term has emptied, so a kernel whose extra claims end by
> themselves passes: in the measured lines with 7 to 26 claims past the count.

The figure was measured on the guard with no place. Under "The figure is 13":

> A claim whose task was open until its start or its end takes one place of the 13 as well, so a task that is passed only then
> has 12 places left in that phase.

Such a claim takes one place of 14 where it is its task's first counted claim in the phase, so 13 are left. Behind an earlier
counted claim it takes one of the places that the task has. The paragraph "A correct kernel can meet the guard", whole:

> *A correct kernel can meet the guard*, by arithmetic. Where such a claim's run committed a step, the kernel's count of the
> task is back at 0, and the restart rule grants up to 13 further claims inside one rest. The last of them is the 14th that
> the guard counts. It counts `guard.over` and loses 7 port calls of credit, which the planned terms then carry, and a
> bound's text would call it a claim past the rule. No walked line holds such a claim. The ruled form of the guard keeps
> its count of 13.

Where that late claim is its task's first counted one in the phase, the guard admits the 14th claim now: it counts no
`guard.over` and keeps its credit. The lines that "The rows" counts at the base under (a) to (c) hold such a claim, and still
no walked line of a listed case does. The guard keeps its count of 13 for every other task. With one hired worker a correct
kernel meets it at a task that holds the place only by the 15th claim that "What is unproven" names. That section names the
orders of two workers as well. In the paragraph behind it:

> The guard reads the core's constants, so a kernel ticket that moves the figure turns red the row that asserts 13 and the
> six rows whose bounds are literals at 13.

The four new rows that read the guard's sentence are red then too, since their text holds 15 and 13 as literals.

> The row that asserts 13 is red on both, every failing line of either kernel fails by `rest.early`, and no verdict differs from
> that of a guard at a fixed 13. The price of the derived count: a kernel that holds both faults passes 455 of 110,592 edited
> lines that a fixed count fails.

The comparison and its figures are of the guard with no place too. Under "Its mark, witness and sentence":

> Each claim past the count counts one witness `guard.over`, with the oracle on and off alike.

The count is 14 for a task that holds the place.

> The engine keeps for each phase the task of the first such claim, whose number is `most_claims()` plus one, and a bound's
> failure text names both with the phase, behind the ceiling's clause:

The number is `most_claims()` plus two for a task that holds the place, and the text then ends in the clause that "The guard's
sentence" quotes. Under "The wrong kernels behind the guard":

> Under the guard alone, 19,717 of the 19,725 wrong runs of the kernel that stops counting at 7 and its two variants, on rows
> with an edited count, failed with the guard's sentence inside 3,642 port calls of the liveness phase, and eight passed.

> 6,503 of those lines fail by the liveness bound with the guard's witness inside 3,612 port calls, and 12 lines of this case at
> a count of 12 pass with claims past the guard's count. Under a stricter form, in which a claim past the count loses its 16 and
> 26 as well, those 12 fail and no other verdict moves.

These were measured on the guard with no place as well. Nobody has read again any figure that this section names so. A task with a late first claim has one claim
more ahead of its mark now. Under the unit rows' tables:

> Eleven of the 34 rows read `most_claims`, two of them through the helper `stop`.

Nineteen of 42 do.

> Six of the eleven also state a bound that holds at a count of 13 alone: 877, 793, 735, 1,428, 693 and the cap of 2,558.

At a `PER_WAKE` of 28 those are 911, 823, 763, 1,482, 719 and the cap of 2,614. They hold as they stood, and four of the
new rows state a text that holds at 13 alone. Of the moved row:

> a claim whose operation is lost behind the start, then 13 claims

> 1 outside at that end; the guard at the 13th claim behind it

It makes 14 claims behind the first now, and the guard meets the 14th. Under "The sentences that the term changes":

> The claims go to 13 inside one rest, each costs 7 port calls more than the landed terms credit, and those are credited now.

> The credit of passes on passed tasks stands outside it and stops, for each passed task, at the claims that the restart rule
> grants inside one rest, with one start and one end a claim.

Both hold behind a late first claim, which takes a place of its own. Under "Limits":

> While one task rests, the stepper does not rest for a task whose rows are all passed beside it, so the worker claims that
> task again at each end of its lease, 13 claims at the most inside one rest.

With one hired worker, a task with a late first claim whose run committed a step has that claim and 13 behind it.

> Measured outside this lane over the seeds 0 to 65,535 of the three worker cases, no grant of a hired worker met a row that
> was not stored or not bound, and the most claims of one passed task in a phase was 13, at an edited count of 14.

At `36db9d5c` the ten held lines have 14 in the liveness phase, at a natural count of 14 under the switch. At the base of
this change the four held seeds that "The rows" names have it.

> The most grants of one passed task with no step on a natural seed is 11, at a page of 1 and at a page of 2, measured outside
> this lane. So the margin under the guard's 13 is 2 claims on the walked seeds.

On those walked natural seeds the margin of a task that holds the place is 2 as well: 12 counted claims under 14. The held
lines under the switch stand at the last place, with a margin of 0.

> The round's code counts the claim of an open task that is passed at that claim's start or end, so such a task has 12 further
> claims in that phase where it had 13, and the margin on the walked seeds is at least 1. It is a walk's figure and no proof:
> "The guard" names a schedule of a correct kernel that has none.

Such a task has 13 further claims again where that claim is its first counted one in the phase. There the schedule that
"The guard" names ends at the last place, with no margin behind it. In
`528-a-run-s-start-clears-the-holds-that-dead-runs-left.md`:

> A claim past the 13 of `most_claims` earns that and sends 51, so it loses 7, as it did at 26.

So does a claim past the 14 of a task that holds the place.
