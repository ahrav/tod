# The two phases, their loop and the four constants of the liveness bound
Area: Simulation rig

Decision 9 of the simulation rig's specification, as `engine.rs` and `liveness.rs` build it.

- **The fault phase.** Before each pick the engine pushes the arrivals that are ready and applies the fault
  plan's acts between two steps (`FaultPlan::between_steps`) at the top frame: refills in list order and clock
  moves. The idle slice it passes marks a slot idle where its last step idled and nothing changed since: no
  commit, acknowledgement or delivery applied, no arrival was pushed, the store clock did not move and no slot
  was refilled. The phase ends at `engine::FAULT_BOUND`, 600 port calls, which fails nothing, or when every slot
  is live and idles on the current state after the pushes; a crashed slot keeps the phase going until its refill.
  A role step that acts with no port call counts one toward the bound, so a step that acts without end ends the
  phase too.
- **The liveness phase.** The fault plan stops (`FaultPlan::stop`), every slot takes the phase `Liveness` and
  each crashed slot is refilled. A round takes each slot in slot order and runs its role steps until one idles.
  After a round that changed no record version (no commit applied), the engine pushes each held arrival whose
  condition holds; where it pushes none and a task that is neither `Done` nor `Cancelled` stores a lease expiry,
  or an `Open` wait a deadline, that the store's time has not passed, the store clock moves one millisecond past
  the nearest, one trace record of kind `0x0302` with the target; else the phase ends. A clock move or a push
  starts another round.
- **The bound.** `liveness::bound` is twice the sum of `PER_TASK` (8) port calls for each planned task,
  `PER_WAIT_ROW` (31) for each wait row and `PER_EFFECT_ROW` (20) for each effect row, or of `PER_ARRIVAL` (6) for
  each arrival where the expected work plans no task. The port calls of the phase count, with each step that
  acted with no port call. A run that reaches it fails with `liveness-bound`; the end conditions still run with
  the oracle on, and the failure's detail holds their violations and whether the last round changed a record
  version. The constants are the ticket's figures, taken from the contract's text before the reference kernel's
  code stood. A run that fails at the bound while its last round changed a record version shows a constant that
  is too small, and a later entry corrects it; one that fails with no change in its last round is a finding.
- **The verdict.** Where the liveness phase ends below its bound, an attempt held as answered `Contended` fails
  the run as `not-live`; else, with the oracle on, the four end conditions run once on a final snapshot with the
  expected work. The report holds each phase's count of port calls.
