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
  keep their figures.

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
| 2 | the seed list with the thirteen, 15 cases, 1,830 lines | 1,817 pass | 1,830 pass, the same 1,817 byte for byte |
| 3 | seeds 0 to 9,215, 15 cases | 138,240 pass | the same 138,240 lines, byte for byte |
| 4 | the pause case, seeds 0 to 1,023,999, with the kernel that loads each scope row of a chain twice | 811 fail, all at the liveness phase's bound; all 811 begin that phase with a moved row | 0 fail; the 811 pass, and each other line keeps its digest |
| 5 | the step case, seeds 7100000000000 to 7100000199999, with a kernel that reads each intent's row once more ahead of the size check | 39 fail, all at the run's cap | 0 fail |

For the pause case the seeds are 4000000380314, 4000000418639, 4000000940559, 4000001057837, 4000001948101, 3000001790631,
3000003088853, 2000000544026, 2000002095954, 6000000404771, 6000001075042 and 6000002117125, and for the step case
4000002598030. Each has a line in `sim/seeds.txt`.

**What the first term gives up.** All that the liveness phase's bound read of the kernel of row 4. Each of its 811 failures
came of a run that began the phase with a moved row, and no other rule of the rig reads that cost in this case. A ceiling a
verb, 4 calls of a `bind` and 10 of a `dispatch`, keeps none of them: over the same seeds that form gives the lines of the
built one, since the calls that the right kernel makes are enough to lift the bound past those runs. The run's cap still reads it in
`sim::i4::a_size_refusal_rests_on_one_state_of_the_chain`: over the seed list with both terms this kernel fails one line,
seed 4915126, at the raised cap of 1,510.

**What the second term gives up.** All that the run's cap read of the kernel of row 5. That kernel passes each of the 1,830
lines of the seed list with both terms, and no other rule of the rig reads the cost.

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
over the bound. The set that the file calls `rungs` is now `first_reads`. The cap stays at most 4,800, since both counts of the rung credit stand under one ceiling.

In `424-an-operator-slot-moves-scope-rows-and-the-call-rule-admitted.md`, under "The case's liveness bound":

> `liveness::bound` holds no term for a scope row that the fault phase leaves moved.

The function still holds none. `Run::phase_bound` adds the term beside it, and the margins that follow there are readings
under the bound without it. In `467-a-size-refusal-of-a-step-over-the-bound-is-a-refusal-only-wh.md`, under "Limits":

> The limit of two steps in flight keeps no run below the cap by construction.

It still keeps none. The cap now rises by 63 for each such step of the role, whether or not it stands in flight beside
another, and a step that plans up to eight times still counts each read past the first against the cap.

**The cases.** Three stand behind the landed ones of `crates/tod-sim/src/engine/tests/caps.rs`:

- `a_verb_that_a_moved_row_refuses_raises_the_liveness_phase_s_bound_by_its_calls`: a held `bind` adds 4 and a denied
  `dispatch` 10, and in the fault phase neither adds a call; a `dispatch` under a lost lease with no moved row and a `bind`
  that commits beside narrowed rows add none, and neither do 43 reads inside a verb of another kind beside those rows; a
  `dispatch` that starts 5 calls under the bound ends denied; and the text at the raised bound of 80 keeps the figures of
  the plan and the passes and names the 24 calls.
- `a_run_of_binds_that_a_pause_refuses_ends_at_the_run_s_cap`: at 1,200 calls, with the scopes of both sources paused and
  the root as the fixture laid it, so one moved row among several is enough.
- `a_step_over_the_bound_raises_the_run_s_cap_by_its_first_read_of_each_intent_s_row`: 63 with the oracle off and on and
  where the step plans twice, 0 for a step of 62, and 1 for a finish of 63 that reads one intent's row by key and the task's
  one operation by page. The `bind` and the `dispatch` ahead of each step add none, and the phase's bound stays.
