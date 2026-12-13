# The fault phase ends at its bound or when every slot idles
Area: Simulation rig

The first half of decision 9 of the simulation rig's specification, as `engine.rs` builds it. Before each pick
the engine pushes the arrivals that are ready and applies the fault plan's acts between two steps
(`FaultPlan::between_steps`) at the top frame: refills in list order and clock moves. The idle slice it passes
marks a slot idle where its last step idled and nothing changed since: no commit, acknowledgement or delivery
applied, no arrival was pushed, the store clock did not move and no slot was refilled. The phase ends at
`engine::FAULT_BOUND`, 600 port calls, which fails nothing, or when every slot is live and idles on the current
state after the pushes; a crashed slot keeps the phase going until its refill. A role step that acts with no
port call counts one toward the bound, so a step that acts without end ends the phase too. The report holds the
phase's count of port calls.
