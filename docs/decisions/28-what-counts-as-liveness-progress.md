# What counts as liveness progress
Area: Simulation rig

This replaces the progress and clock rules in `28-the-two-phases-their-loop-and-the-four-constants-of-the-live.md`,
and gives the round, wave and cap rules that entry points to.
A successful commit with at least one put changes a record version. A successful guard-only commit still spends
a port call and counts as an applied commit, but does not by itself start another liveness round. When a bound
interrupts liveness, the report names the bound and says whether this round and the last completed round changed
a record version. This applies to the phase budget, the run-wide port budget and the clock-and-entropy budget.

A round in which a role step returned `Did::Acted` starts another round, whether or not a record version
changed. This departs from issue 28's loop rule, which ends the rounds after one that changed no record version.
A role's step can enable an earlier slot through state the engine does not observe, and the phase reaches its
closing sweep, its clock move and its verdict only after a round in which every slot idled at its first step.
A step that acts with no port call counts one against the liveness bound, so a role that acts without end
still ends the run at that bound.

During the fault phase the engine reserves room for the largest possible clock skew because a refill may draw
a new offset. After the final refill it uses the actual slot offsets. It moves past each lease expiry and wait
deadline that `reachable_past` accepts before deciding whether work remains. An instant that `reachable_past`
refuses gets no move past it, and the last millisecond of the reach is refused as well, since no millisecond
past it is in reach; the next paragraph gives the move onto a wait's deadline there. An open wait whose refused
deadline stands at or after the store's time when the phase would end fails as `not-live`; a refused lease
expiry alone does not. A valid deadline near the upper limit of an identifier's
timestamp can therefore release work on a run whose slots have no skew.

The reach ends at the last millisecond at which the furthest-ahead slot clock still reads a time an identifier
can hold. A wait due at that millisecond is the one departure from issue 28's rule that the clock moves one
millisecond past an instant: no millisecond past it is in reach, and the kernel times a wait out once the
store's time stands on its deadline, so in the liveness phase the clock moves onto the deadline itself and the
roles run there. A wait that is still open with the clock on that deadline fails as `not-live`, and a lease
expiry at that millisecond gets no move, since a lease is live at its expiry.

In every run, the planned bound remains a floor. The engine budgets eight calls per unacknowledged arrival
at the phase boundary or later push, plus six calls for each time a source starts with or returns to a nonempty
backlog. A source that has no unacknowledged arrival at the phase boundary but still needs the pump, since its
cursor holds a stored read failure, takes one empty chunk of six calls, which the engine charges there; a
source with a backlog at the boundary takes no second charge, since its backlog's six calls cover its closing
empty read. A separate wave can require a separate empty read before the pump returns. For a taskless run the
engine takes the greater of the planned bound and this intake cost plus one: reaching the bound exactly stops the
run. For a run that plans a task it takes the planned bound plus this intake cost, since that run's planned bound
budgets for its tasks' verbs and holds no call of the pump
(`28-a-run-that-plans-a-task-adds-its-intake-cost-to-the-liveness.md`). The run-wide cap
still applies. Two deliveries on one source in separate waves can therefore use their full 28 calls.

The engine checks both bounds before every gated call, after every step of either phase, behind a nested step or
claim that `before` runs, and before it records a role step's error or a nested claim's classified error; the
liveness phase also checks them before it stops the faults. A fault-phase step whose last call is the run's
1,200th ends the run with `liveness-bound` there, whatever the step returns, an error among them: no arrival is
pushed, the phase does not change and no liveness role runs behind it. Where a nested step or claim makes the
run's 1,200th call, the suspended call that ordered it is answered with a crash, so it reaches no adapter, and a
failure recorded inside the nested frame, by the oracle or by a role, stays the run's failure (C5 of the
liveness draft's second delta round). The cases
`a_fault_step_that_ends_at_the_run_cap_starts_no_arrival_and_no_liveness_role` and
`a_nested_step_that_ends_at_the_run_cap_leaves_the_outer_commit_unapplied` run them with the oracle on and off.

The first failure closes admission to both fallible and infallible port adapters. The clock and entropy wrappers
and the record store's wrapped version query, `RecordStore::max_version`, share one atomic counter: each
admitted call consumes one unit, and a recorded failure closes the counter.
This keeps a resumed outer verb from consuming another entropy draw after a nested failure. The version query
is the record store's one infallible method. It joined the counter with C7 of the eighth short round on pull
request 129: until then it reached its adapter behind the run's first failure and counted against no bound.
`the_version_query_refuses_the_first_call_after_an_oracle_failure` runs the call behind a failure, and
`a_version_query_asks_the_engine_ahead_of_its_adapter` shows that a refused query reaches no adapter.
