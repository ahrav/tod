# Two budgets of a run gain a term each for calls that the kernel is right to make
Area: Simulation rig

A run of the rig fails as `liveness-bound` where its port calls reach one of two budgets: the bound of the liveness phase
or the cap of the whole run. A search over fresh seeds met thirteen runs of the unchanged kernel that end so, 1 to 13
calls ahead of their own end. Each passes under a wider budget. Each budget lacked a term for calls that the kernel is
right to make, and each now has it. No line of the kernel, of a port or of an adapter changes, no listed case enters, and
no stored form moves.

**The words.** A *verb* is one verb of the kernel between its start mark and its end mark in one slot. A *moved row* is a
scope row that `roles::operator::moved` accepts: it holds a pause time, or it is another row than the store's and lacks
the publish grant of a destination of the fixture.

**The first cause.** In `sim::i4::a_bind_and_a_send_commit_under_the_stored_authority` an operator moves scope rows and
restores them. Where a fault takes the restore, the fault phase ends with the row still moved. The operator holds the
last slot, so each other slot steps until it idles ahead of the restore. In that time each held `bind` costs 4 calls and
each denied `dispatch` 10, and each write of a lease holder releases both to be asked again. `liveness::bound` counted
none of these calls.

**The first term.** `Run::start` asks `Run::stands_moved` at the start mark of each `bind` and `dispatch` of the liveness
phase. The question reads the host's scope rows and makes no port call. The fixture's list of destinations is at the
engine's hand, so a narrowed row counts beside a paused one. Where a row is moved, `Flight::refused_calls` counts the verb's
port calls as they are made. An applied commit of the verb drops its count, and the end mark adds what is left to
`Core::refused_calls`. `Run::phase_bound` adds both, so a refused verb never meets the bound in its middle.

- The run's cap gains nothing by it, and `credit[1]`, which both budgets hold, takes no part in it. A verb that is refused
  without end still ends the run at the cap.
- A verb of the fault phase, a verb that commits, and a verb that is refused while no row is moved add nothing. A verb that
  starts beside a moved row and commits takes its calls out of the bound again at that commit, so a phase that then stands
  at or past its bound ends at the next check.
- The text of a run that ends at the raised bound gives the term in a clause of its own, behind the landed terms, which
  keep their figures. It names the plan's figure also where no other term is added. The text of a run that counts no such
  call keeps its bytes.

**The second cause.** `sim::i6::a_step_over_the_bound_is_refused_under_its_lease` sends steps of 63 intents, one more than
a commit has room for. The kernel reads the row of each intent once to plan and once more to let its refusal stand, so
such a step costs 131 to 137 calls where nothing moves its rows, and one that plans twice more than 200. Seed
4000002598030 holds five of them, one of which plans twice, and makes 1,201 calls against the cap of 1,200.

**The second term.** Where `slot::over_bound` holds for a verb, a step whose `destinations.len() + 2` passes
`TRANSACTION_BOUND`, the verb's first read by key of each `Key::Operation` adds one call to `Core::rung_credit`, under that
credit's ceiling of 1,200, and so to the run's cap. `slot::opens` asks the same function. `Flight::first_reads` holds the
keys that a verb has read so, the rungs of a ladder among them.

- A second read and a second plan of the same step still count against the cap.
- A page of operations credits nothing: `Run::reading` asks for `Asked::Row`.
- `Run::reading` builds its `Reading` for such a step with the oracle off too, so both settings of the oracle end a run at
  one call.
- The bound of the liveness phase gains nothing by it.

Neither term draws a decision or enters a report line, so a run that passed without it keeps its digest.

**What was read.** The base is `591f4690`. Each count is one of whole runs on one aarch64 host.

| | Lines | At the base | With both terms |
|---|---|---|---|
| 1 | the thirteen seeds below, each in its case | 13 fail at the budget that its line in `sim/seeds.txt` names | 13 pass, each line byte for byte that of the base with both budgets at 2, 4 and 50 times their figure |
| 2 | the seed list with the thirteen and seed 6598, 15 cases, 1,845 lines | 1,832 pass | 1,845 pass, the same 1,832 byte for byte |
| 3 | seeds 0 to 9,215, 15 cases | 138,240 pass | the same 138,240 lines, byte for byte |
| 4 | the pause case, seeds 0 to 1,023,999, with the kernel that loads each scope row of a chain twice | 811 fail, all at the liveness phase's bound; all 811 begin that phase with a moved row | 0 fail; the 811 pass, and each other line keeps its digest |
| 5 | the step case, seeds 7100000000000 to 7100000199999, with a kernel that reads each intent's row once more ahead of the size check | 39 fail, all at the run's cap | 0 fail |

For the pause case the seeds are 4000000380314, 4000000418639, 4000000940559, 4000001057837, 4000001948101, 3000001790631,
3000003088853, 2000000544026, 2000002095954, 6000000404771, 6000001075042 and 6000002117125, and for the step case
4000002598030. Each has a line in `sim/seeds.txt`.

**The room that is left.** A scratch copy with the unchanged kernel printed, at each check of a budget, the budget less the
engine's own count: for the phase's bound its port calls and its role steps that acted with no port call, for the cap the port
calls of the run. The table gives the least of each run.

| Runs | Least room |
|---|---|
| the twelve seeds of the pause case, under the phase's bound with the first term | 75, 82, 95, 98, 96, 51, 77, 70, 107, 79, 103 and 98 in the order above |
| seed 4000002598030, under its cap of 1,515 | 314 |
| the pause case, seeds 0 to 1,023,999: 23,885 runs begin the phase with a moved row, and the first term counts calls in 21,803 of them | 23 among the 21,803, at seed 29,079: 157 against a bound of 180 that holds 12 such calls |
| the step case, seeds 7100000000000 to 7100000199999: 189,551 runs hold a rung credit, at most 377 | 360, at seed 7100000103625: 1,097 calls under a cap of 1,457 |

Each is a reading of its own seeds and bounds no other. Two of the 21,803 runs, seeds 737,575 and 947,306, end at the bound at
the base, and keep 81 and 67 here. They have no line in the list.

**What the first term gives up.** All that the liveness phase's bound read of the kernel of row 4. Each of its 811 failures
came of a run that began the phase with a moved row, and no line of the seed list reads that cost in this case. A ceiling a
verb, 4 calls of a `bind` and 10 of a `dispatch`, keeps none of them: over the same seeds that form gives the lines of the
built one, since the calls that the right kernel makes are enough to lift the bound past those runs. The run's cap still reads it in
`sim::i4::a_size_refusal_rests_on_one_state_of_the_chain`: over the seed list with both terms this kernel fails one line,
seed 4915126, at the raised cap of 1,510. Fourteen cases of `tod-sim` fail under it, most by an exact count of calls and the
others since a fixed seed takes another course. Three of the cases below are among them.

**What the second term gives up.** All that the run's cap read of the kernel of row 5. That kernel passes each of the 1,845
lines of the seed list with both terms, so no rule of the rig reads the cost there. Five cases of `tod-sim` fail under it, the
step case below among them.

**Two kernels of the entry of issue 467 that the cap reads.** c610w asks for equality in the first size test of a step's
plan, so a step over the bound stores the payload of each new intent ahead of its refusal: 126 calls more for a plan of 63, a
`BlobPut` and a `Now` for each, where the credit gives back 63. c632 asks for equality in `finds_again`. Each was planted
alone in a scratch copy of the base and in one of this change, and ran the step case with the oracle on.

| | At the base | With both terms |
|---|---|---|
| c610w, seeds 0 to 1,023 | 5 fail at the cap: 38, 470, 473, 667 and 678 | 0 fail |
| c610w, seeds 0 to 199,999 | 907 fail at the cap | 14 fail at the cap, the first at seed 6598 |
| c610w, the lines of the list ahead of seed 6598 | seed 38 fails | none fails |
| c632, seeds 0 to 1,023 | 58 fail at the cap and 2 as `unclassified-error` | 38 fail at the cap and 2 as `unclassified-error` |
| c632, the same lines of the list | 32, 57, 537, 721, 10115, 372937, 9110790 and 4000002598030 fail | 32, 57, 537, 721, 9110790 and 4000002598030 fail |

So the list lost c610w, and seed 6598 enters it. Under c610w that run ends at its raised cap of 1,389. With the unchanged kernel
it makes 700 calls and passes at the base and here. Cases hold c610w beside the seed: the step case below, by its count of calls,
and eight of the kernel's, `step_past_the_transaction_bound_stores_no_payload` among them, which fails first at its step of 62
intents that c610w refuses.

**Weighed and not built.**

- *The operator's slot steps first in the liveness phase.* It is shorter. It takes away the one place where the rig sees
  held work go on behind a restore with no fault, since the fault phase alone would then hold a standing pause.
- *No step over the bound starts without room for it.* A scratch form ahead of this ticket gave 5,043 of 20,000 runs of the
  step case another digest, and it hides the refusals that stack up: runs with four or more of them fell from 23,115 to 95
  of 200,000.
- *A higher number for either budget.* It says nothing of the next seed, and it gives the same room to every run.
- *One rule for both that asks whether the run still makes progress, in the place of a count.* It reads no cost for each
  unit of progress, so it loses the failures of rows 4 and 5 too, and it leaves the cap, which is a budget of calls, as it
  is.

**The sentences this entry changes.** Each file named here keeps its bytes. In
`664-a-verb-s-first-read-of-each-rung-of-a-ladder-raises-the-run.md`, under "The credit":

> In a fixture with no ladder no run gains the credit.

In a fixture with no ladder a run gains the credit by the steps over the transaction bound alone, one call for each intent's
row that such a step reads first. The same file, behind its quotes of the entry of issue 465 on the read hook:

> Both hold where the fixture lays no ladder.

Both hold where the fixture lays no ladder and the verb in flight is no step over the transaction bound. For such a step
`Run::reading` builds the `Reading` of each reported read with the oracle on and off, in every fixture. Under "What the
credit gives up" there:

> The bound of the liveness phase still fails that kernel, on other lines, and the credit does not reach it.

The rung credit still does not reach that bound. The first term of this entry does, and with it the bound fails that kernel
on none of the 1,024,000 lines of row 4, the 11 lines at seeds 0 to 9,215 that the file goes on to name among them. Its
sentences on the older entries, "The liveness bound still gains its phase's credit alone." and "The text of the liveness
bound keeps its bytes where no pass was credited.", hold for a run with no verb that the first term counts. Its words
"The cap of 1,200 holds for a run that marks no pass and whose verbs read no rung" hold for one that also sends no step
over the bound, and so do its words "The cap's text keeps them where no pass and no rung was." and its reason on the figures
of the entry of issue 528, "since no unit row there lays a ladder": no unit row there sends such a step. Its sentence "The
terms of the bound hold as that says." holds for a run with no verb that the first term counts. The set that the file calls
`rungs` is now `first_reads`. The cap stays at most 4,800, since both counts of the rung credit stand under one ceiling.
Under "Readings that stand" there:

> The seed 59,993 in
> `467-a-size-refusal-of-a-step-over-the-bound-is-a-refusal-only-wh.md` is one of a case that lays no ladder, so the credit
> adds nothing to its cap.

The case still lays no ladder. The rung credit now adds to the cap of a run of it one call for each intent's row that a step
over the bound reads first. The reading of that seed was taken under the cap of 1,200, ahead of the limit of two steps in
flight, and stands as that reading. It was not taken again here.

In `473-a-listed-case-steps-the-kernel-s-worker-over-the-plan-s-rows.md`, under "The hold":

> Where a pass was credited, the failure text of the liveness bound names the credit as its last term: behind the planned
> figure and the intake cost in a run that plans a task and holds an intake cost, and else behind the rest of the bound.

The credit is the last of the terms that the text names ahead of its word on silent steps. The clause of the first term
follows that word where its count is above 0, and the rest of the bound leaves that count out. In
`528-a-run-s-start-clears-the-holds-that-dead-runs-left.md`, among the figures at a `PER_WAKE` of 28:

> A liveness bound is the plan, 56 port calls for
> each task of the unit rows, plus that credit.

It also gains the calls that the first term counts. The figures of that entry's tables stand, since no unit row there sends
a `bind` or a `dispatch` beside a moved row.

In `424-an-operator-slot-moves-scope-rows-and-the-call-rule-admitted.md`, under "The case's liveness bound":

> `liveness::bound` holds no term for a scope row that the fault phase leaves moved.

The function still holds none. `Run::phase_bound` adds the term beside it, and the margins that follow there are readings
under the bound without it. They stand as lower ones for their seeds, since the term lowers no bound. In
`467-a-size-refusal-of-a-step-over-the-bound-is-a-refusal-only-wh.md`, under "Limits":

> The limit of two steps in flight keeps no run below the cap by construction.

It still keeps none. The cap now rises by one call for each intent's row that such a step of the role reads by key for the
first time and the store answers, also where the answer is that no row stands. That is 63 where a plan of the step reaches
each row and the ceiling of the rung credit leaves room, and less where the step ends ahead of its last row. It holds
whether or not the step stands in flight beside another. A step that plans up to eight times still counts each read past the
first of a row against the cap. Under "Regression seeds" there:

> The other six
> fail at seeds that the list held: g057, g058, g058s and c630w at 3, c610w at 38 and c632 at 32.

c632 still fails at 32. c610w no longer fails at 38 with both terms, and seed 6598 holds it for the list.

**Doc comments the comment check refused.** Each was refused in three wordings, so the item stands with no doc comment, and
this paragraph says what it would have said.

- `slot::over_bound`: the 2 stands for the lease's fence and the task's put. The function reads the count of effects of the
  mark alone, for a step of every ending, a finish among them. The kernel's own size check also counts waits and handled
  events, counts a repeated intent once, and leaves out an intent that needs no put. So the two can differ in either
  direction: the kernel can refuse a step that the function does not hold for, and the reverse. `slot::opens` rests on the
  same count, so a role that sends a refused step of fewer effects needs a count of its own in `Run::reading`.
- `roles::operator::moved`: the words at the head of this entry. The store's row counts by its pause alone. The operator's
  restore and the first term both rest on the function. A hung scope, the operator's other move, is no moved row.
- `Run::stands_moved`: it reads each scope row of the store and not the chain of the verb. So a `dispatch` under a lost lease,
  or a `bind` that ends with no commit for another reason, adds its calls while an unrelated scope stands paused.

**The cases.** Five stand behind the landed ones of `crates/tod-sim/src/engine/tests/caps.rs`:

- `a_verb_that_a_moved_row_refuses_raises_the_liveness_phase_s_bound_by_its_calls`: a held `bind` adds 4 and a denied
  `dispatch` 10, and in the fault phase neither adds a call; a `dispatch` under a lost lease with no moved row and a `bind`
  that commits beside narrowed rows add none, and neither do 43 reads inside an `intake` beside those rows; a `dispatch` that
  starts 5 calls under the bound ends denied; a `claim` that a pause of the store refuses makes 1 call and adds none; and the
  text at the raised bound of 80 keeps the figures of the plan and the passes and names the 24 calls.
- `a_run_of_binds_that_a_pause_refuses_ends_at_the_run_s_cap`: at 1,200 calls, with the scopes of both sources paused and
  the root as the fixture laid it, so one moved row among several is enough. The text of the cap holds no clause of the term.
- `a_bound_that_a_refused_bind_alone_raises_names_the_plan_s_figure`: one held `bind` raises the bound to 32, with no pass and
  no intake counted, and the text names the 28 of the plan and the 4 calls.
- `a_step_over_the_bound_raises_the_run_s_cap_by_its_first_read_of_each_intent_s_row`: 63 with the oracle off and on and
  where the step plans twice, 0 for a step of 62, and 1 for a finish of 63 that reads one intent's row by key and the task's
  one operation by page. The `bind` and the `dispatch` ahead of each step add none, and the phase's bound stays.
- `the_ceiling_the_start_mark_and_a_commit_each_hold_a_term_back`: a step's reads of an event's row and of a wait's row credit
  nothing, and more than 1,200 reads of an intent's row, one a step, credit 1,200; a `bind` and a `dispatch` with a pause
  laid behind their start mark add 0, a `dispatch` whose pause is lifted behind it adds 1, and one with a refused, an applied
  and a refused commit adds 0.

The landed case `a_run_with_a_rung_credit_ends_at_the_liveness_phase_s_own_bound` now reads the text of the bound up to the
round in progress, so a clause at a count of 0 fails it.
