# The two phases, their loop and the four constants of the liveness bound
Area: Simulation rig

Decision 9 of the simulation rig's specification, as `liveness.rs` builds its second half; the first half, the
fault phase, stands in `28-the-fault-phase-ends-at-its-bound-or-when-every-slot-idles.md`.

- **The liveness phase.** The fault plan stops (`FaultPlan::stop`), every slot takes the phase `Liveness` and
  each crashed slot is refilled. A round takes each slot in slot order and runs its role steps until one idles;
  before each step the engine pushes the arrivals that are ready, as it does inside every `before`. A round that
  applied a commit with at least one put starts another round; a guard-only commit spends its call and starts none
  (`28-what-counts-as-liveness-progress.md` gives the round's rule). A round in which a role step returned
  `Did::Acted` starts another round too, whatever it changed. This departs from issue 28's loop rule, which reads
  record versions alone: a step can enable an earlier slot through state the engine does not observe, such as a
  flag two roles share, and that slot would stand runnable at the verdict (C4 of pull request 129's third round;
  the case `a_round_in_which_a_role_acted_starts_another_in_either_slot_order`). After a round in which no role
  acted, the engine pushes each held arrival whose condition holds (the closing sweep); a push made at any point
  of the round, before a step, inside a `before` or
  by the closing sweep, read as a move of the world's count of pushes, starts another round. Where none was made
  and a task that is neither `Done` nor `Cancelled` stores a lease expiry, or an `Open`
  wait a deadline, at or after the store's time, the store clock moves one millisecond past the nearest that
  `reachable_past` accepts, one trace record of kind `0x0302` with the target, and another round starts; else the
  phase ends. An instant equal to the store's time counts, since the kernel holds a lease live at its expiry. An
  instant that `reachable_past` refuses, `u64::MAX` among them, gets no move past it. `reachable_past` accepts
  an instant only where one millisecond past it lies in the reach of the store clock, so it refuses each instant
  past that reach and the reach's last millisecond as well, where the clock can stand and which it cannot pass
  (`28-what-counts-as-liveness-progress.md` gives the reach). One move departs from issue 28's rule of one
  millisecond past: the kernel times a wait out once the store's time stands on its deadline, so for an `Open`
  wait whose deadline is later than the store's time and within the clock's reach, while one millisecond past it
  is not, the move lands on the deadline itself, where no move past an accepted instant comes earlier. A lease
  expiry keeps the move one millisecond past it. A wait still `Open` with the clock on its deadline and no
  millisecond past it in reach is refused, as one whose deadline no clock can reach (C3 of pull request 129's
  third round, by two seats of the decision panel; the case
  `a_wait_due_at_the_clock_s_reach_is_settled_by_its_timeout_at_the_deadline`). Where the phase would end while an
  `Open` wait's refused deadline lies at or after the store's time, it ends with `not-live` and names the
  deadline, with the oracle on and off, since the engine reads the deadline from the store without a snapshot (C2
  of the liveness draft's first round). A refused lease expiry alone ends the phase as quiet, by the lead's ruling
  on that finding. The cases `a_wait_whose_deadline_no_clock_can_reach_ends_the_liveness_phase_as_not_live` and
  `a_lease_expiry_that_no_clock_can_reach_alone_ends_the_liveness_phase_as_quiet` run the two. The stopped plan
  answers every call of the phase plainly, so `before` makes the store reads of a call's fault context in the fault
  phase alone.
- **The bound.** `liveness::bound` is twice the sum of `PER_TASK` (8) port calls for each planned task,
  `PER_WAIT_ROW` (31) for each wait row and `PER_EFFECT_ROW` (20) for each effect row, or of `PER_ARRIVAL` (6) for
  each arrival, with `MIN_ARRIVALS` (2) arrivals at least on each source that receives one, where the expected
  work plans no task. The port calls that reach the engine's gate count, with each step that acted with no port
  call; `Clock::now` and `Entropy::next_u128` reach no gate and count toward no phase bound, and the bound of the
  next paragraph counts them. The engine checks the count at every gated call of the phase, before the call
  reaches its adapter, after every step, after a role that idles before the step tries the next role, and before
  it records a role's error: a run whose count reaches the bound fails with `liveness-bound` at the next check.
  The call that brings the count to the bound reaches its adapter, and a call made once the count stands at the
  bound is answered with a crash, so it reaches no adapter and its slot is dead. The bound the engine checks holds
  the intake cost that `28-what-counts-as-liveness-progress.md` gives: for a taskless run it is the greater of
  `liveness::bound` and the intake cost plus one, and for a run that plans a task it is their sum
  (`28-a-run-that-plans-a-task-adds-its-intake-cost-to-the-liveness.md`). The end conditions still run once with
  the oracle on; their premise and accepted counts join the report, and the failure's detail holds their
  violations.
- **The run's cap.** Decision 14's time budget, `liveness::RUN_BOUND`, 1,200 port calls across both phases,
  holds every run, by the lead's ruling on the engine's and the liveness draft's review rounds: a verb that
  keeps calling a port inside one step reaches no phase bound between steps. The engine checks the cap at every
  gated call, before the call reaches its adapter, after every step of either phase and behind a nested step or
  claim (`28-what-counts-as-liveness-progress.md`); a run that reaches it fails with `liveness-bound`, whose detail
  names the cap. The 1,200th call reaches its adapter, and a call made once the count stands at 1,200 is answered
  with a crash, the suspended call behind a nested step or claim among them. The list of failure ids stays closed.
  The workload plans of the `burst` and `tasks` scenarios keep the planned liveness bound at or under 600. A
  taskless run's
  bound is the greater of the planned bound and its intake cost plus one, and the bound of a run that plans a task
  is their sum (`28-what-counts-as-liveness-progress.md`
  gives the intake cost and the cap's check points). Either can pass 600, a taskless run's with 631 for 45
  single-arrival waves, so a run
  within both phase bounds can still reach the cap, and the cap then fails it with `liveness-bound`. The case
  `a_verb_that_keeps_calling_a_port_ends_the_run_at_its_cap` runs it with the oracle on and off. The run's
  `Clock::now` and `Entropy::next_u128` calls, of a live slot or a dead one, count against `liveness::LOCAL_BOUND`,
  decision 14's figure of 1,200, on a counter of their own, by the lead's ruling, which takes the change the
  decision panel's seats named on C6 of the liveness draft's second round: each call reaches the engine through
  `Engine::local` ahead of its adapter, outside the fault gate, and draws nothing from the fault plan or the
  schedule (decision 1); the call past the bound panics ahead of its adapter, and the run fails with
  `liveness-bound`, whose detail names that bound, so a verb that loops on the clock or the entropy port ends its
  run. `RecordStore::max_version`, the record store's one infallible method, passes the same gate with no draw
  and counts on the same counter, so a verb that loops on it ends its run as well (C7 of the eighth short round
  on pull request 129). The counter stands apart from the cap's: over the seeds 0 to 63 of each case of the
  crate's tests a run made
  at most 222 clock and entropy calls, 228 over every seed the tests run, and a run below the cap at most 1,110
  port, clock and entropy calls together. Measured again on this branch's cases with the version query counted,
  the three figures stand and no run's count moved: the kernel asks for the version bound in its spend
  reservation alone, which no case of the crate runs. The cases
  `a_verb_that_calls_the_clock_or_the_entropy_port_in_a_loop_ends_its_run_at_the_bound` and
  `a_verb_that_asks_for_the_store_s_version_bound_in_a_loop_ends_its_run_at_the_bound` run it with the oracle on
  and off. The local bound replaces three clauses of `25-the-rig-interposes-at-the-six-called-ports.md` (that
  `Clock::now` and `Entropy::next_u128` pass through, that they neither fail nor count, and that the engine
  trait has four methods, `local` being its fifth) and one clause of
  `25-a-crash-is-fail-stop-at-the-port-layer.md` (that a dead slot's `Clock::now` still answers, which now holds
  inside the bound and ahead of the run's first failure), because a verb that loops on either port has to end
  its run and a frame resumed behind a failure has to reach no adapter; both entries stand in every other
  clause, and the two calls still take no fault grant and no draw and stay outside a dead slot's 64 fallible
  calls.
- **What the bound's detail says.** A round changed a record version where a commit with at least one put applied
  in it, as `28-what-counts-as-liveness-progress.md` states. The detail names the round in progress, cut by the
  bound, and the last completed round, `none` where no round completed. `yes` for the round in progress shows a run
  still writing at the bound: a constant is too small, and a later entry corrects it. `no` for the round in
  progress with `no` or `none` for the last completed round is a finding that follows A12. `no` with `yes` does not
  decide: a bound that fell before the round's first commit and a step that acts without end both give it, and a
  replay of the seed tells them apart. The constants are the ticket's figures, taken from the contract's text
  before the reference kernel's code stood.
- **The arrival floor.** The ticket's figure of 6 for each arrival is too small for a lone arrival: one intake of
  one delivery with a batch above one takes 14 port calls of the reference kernel's intake (two for the
  delivery, six for its chunk and six for the closing empty chunk), past the bound of 12. One of n deliveries
  with batch 1 takes 8n, and with a batch above one 2n and six for each chunk with one closing chunk. Twice 6 for
  each arrival covers one backlog for every n from 2 on, and the floor of two arrivals for each source with
  arrivals covers one lone intake on each source: 28 port calls for one arrival on each of two sources, under
  48. The planned bound alone covers n arrivals that reach the phase in w separate waves of at most one chunk
  each only while `2 * n + 12 * w` stays below `12 * n`, that is in fewer than `5 * n / 6` waves, since each wave
  can end with a closing empty chunk: seven arrivals in six waves at a batch of three take 86 port calls against
  a planned bound of 84. The intake cost of `28-what-counts-as-liveness-progress.md` covers the waves past that,
  and for a taskless run the engine checks the greater of the planned bound and the intake cost plus one; the
  intake cost promises
  nothing for roles outside the pump. The floor also gives a scenario with no task and no
  arrival a bound of 24 that an idle phase does not reach. The `burst` plans of 20 to 50 arrivals over two sources
  keep their planned bound of 240 to 600. The cases
  `one_arrival_held_until_the_liveness_phase_passes_below_the_bound` and
  `one_arrival_on_each_of_two_sources_held_until_the_liveness_phase_passes_below_the_bound` run them.
- **The verdict.** Where the liveness phase ends below its bound, the not-live check of
  `28-a-run-that-answers-contended-without-end-is-not-live.md` runs with the oracle on and off, and `not-live`
  stays the run's failure where an end condition also fails. With the oracle on the four end conditions run
  once on a final snapshot with the expected work, on every exit of the phase: alone, beside `not-live` or beside
  `liveness-bound`. With the oracle off no end condition runs and no final snapshot is built. A role step's
  failure ends the phase at once, with no clock move and no verdict. The report holds each phase's count of port
  calls.
