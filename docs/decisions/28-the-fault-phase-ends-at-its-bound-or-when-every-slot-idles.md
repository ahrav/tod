# The fault phase ends at its bound or when every slot idles
Area: Simulation rig

The first half of decision 9 of the simulation rig's specification, as `engine.rs` builds it. Before each pick
the engine pushes the arrivals that are ready and applies the fault plan's acts between two steps
(`FaultPlan::between_steps`) at the top frame: refills in list order and clock moves. The idle slice it passes
marks a slot idle where its last step idled and nothing changed since the pick of that step: no commit,
acknowledgement or delivery applied, no arrival was pushed, the store clock did not move, no slot was
refilled, no role step acted and no slot was crashed, so a change inside an idle step leaves the mark stale and
the slot steps again.
A step that acted counts whether it stood at the top frame or was nested, and whether it made a port call, a
read alone or none: it may have enabled another slot through state the engine does not read, such as a flag
two roles share. A crash grant that the engine returns to a wrapper counts as well: the step it cuts ends
through the dead slot with no result of its own, and what that step did ahead of the crash may have enabled
another slot the same way. The phase's exit reads the same marks, so the phase ends, and the fault plan refills
the slot that episode 3 holds, only once every other slot idled behind the last step that acted and behind the
crash itself. After acts that refill
a slot or move the clock, the engine pushes the arrivals that became ready before it picks. The phase ends at
`engine::FAULT_BOUND`, 600 port calls, which fails nothing, or when every slot is live and idles on the current
state after the pushes; a crashed slot keeps the phase going until its refill. A role step that acts with no
port call counts one toward the bound, so a step that acts without end ends the phase too. The bound is checked
between steps and at every port call: a call of the fault phase made once the bound is reached, by the step in
flight or a step nested in it, takes the plain answer (`Grant::Proceed`, no clock move, no nested step) and draws
nothing from the plan, while the run's count of port calls across both phases stands below the run's cap,
`liveness::RUN_BOUND`, 1,200, and the run has not failed. Such calls count in the phase's calls, so the report's
count of the phase's port calls may pass 600 by what the step in flight made, up to the cap: the call that
brings the run's count to 1,200 reaches its adapter, and a call made once the count stands there, the suspended
call behind a nested step or claim among them, is answered with a crash, and the run fails with
`liveness-bound` (`28-the-two-phases-their-loop-and-the-four-constants-of-the-live.md`, under the run's cap).
