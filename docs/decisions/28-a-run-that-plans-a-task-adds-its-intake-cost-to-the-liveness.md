# A run that plans a task adds its intake cost to the liveness bound
Area: Simulation rig

This departs from the formula of issue 28's Scope and extends the intake cost of
`28-what-counts-as-liveness-progress.md` from taskless runs to every run. Issue 28 sets the bound of the liveness
phase to twice the sum of 8 port calls for each task, 31 for each wait row and 20 for each effect row, and gives
an arrival term only where the scenario holds no task. In a run that plans a task the engine checks the planned
figure plus the intake cost: eight calls for each arrival that stands unacknowledged when the faults stop and for
each arrival the engine pushes later, six for each time a source starts with or returns to a nonempty backlog,
and the six of one empty chunk for a caught-up source whose cursor holds a stored read failure at the stop. The
planned figure is the floor: a run whose liveness phase holds no such arrival and no such source keeps it, so
every bound that a case pinned before this entry keeps its value. A taskless run keeps the greater of its
planned figure and the intake cost plus one.

The reason is what the planned figure counts. In a run that plans a task it budgets for the tasks' verbs, the
bind, the claim, the steps, the dispatches and the finish, and holds no call of the pump. Deliveries that the
pump takes in during the liveness phase spend their calls beside the tasks' calls, and a repeated delivery of a
planned key adds pump calls and no planned row. The two terms therefore add, where a taskless run's planned
figure already counts its arrivals and is compared with the intake cost.

The ground is the decision panel's ruling on C4 of the short round `20261214-163924-ahrav_tod_129` on pull
request 129 (`ask:decline.20261214-163924-ahrav_tod_129.C4`). The lane had declined the finding on the issue's
formula. The panel held the decline, both holding seats named this change, and the lead took it into the lane.

The figures of the case, in `engine/tests/waves.rs`, at seed 0 with the oracle on and off: one planned task with
one effect row has a planned figure of 56. Eight deliveries of its key stand unacknowledged at the stop, behind a
pump of batch one and a worker that both rest through the fault phase. The pump makes 57 port calls, eight for
the first delivery and seven for each repeat, and the worker 29 for its bind, claim, step, dispatch and finish:
86 in all. Under the issue's formula the run failed with `liveness-bound` at 56 calls while the round in progress
still changed a record version, with eight deliveries stored and seven acknowledged. The intake cost is 70, eight
calls for each of the eight arrivals and six for the backlog, and the bound is 126; the case
`eight_deliveries_of_one_planned_key_finish_inside_the_bound_with_its_intake_term` passes at 86 calls. The
worker's figure is the reference kernel's on the default branch at 804f30c, where a bind makes six port calls
and a dispatch ten; it was 25, and the run's 82, on the kernel this entry was first written against.

The second case, `a_delivery_past_the_bound_with_its_intake_term_fails_with_liveness_bound`, holds the sum to its
value. The engine charges each arrival it pushes, so the case adds deliveries of the key that reach the source
through the world's handle, which the intake cost holds no charge for. Five of them end at 121 calls and pass.
The sixth ends the run with `liveness-bound` at 126 calls, and the failure's detail names both terms: `the
liveness phase reached its bound of 126 port calls, 56 planned and 70 for the intake of its arrivals`. The detail
names the two terms where the run plans a task and the intake cost is above zero, and keeps its earlier text
elsewhere.

The run's cap of 1,200 port calls still holds every run. The workload plans keep the planned figure at or under
600, and a bound that holds an intake cost can pass 600, as a taskless run's already can. The intake cost
promises nothing for roles outside the pump.
