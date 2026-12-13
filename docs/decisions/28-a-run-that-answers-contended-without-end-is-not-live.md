# A run that answers Contended without end is not live
Area: Simulation rig

Ticket 27's role core classifies `KernelError::Contended` as an attempt that may be made again once the state
moves (`27-the-role-core-s-error-classes-come-from-the-reference-kernel.md`), and this ticket owns the other half.
`roles::attempt` holds an attempt answered `Contended` in the slot's memory with the state it ended on, so the
slot does not repeat it while nothing moved, and marks the entry as answered `Contended`
(`SlotContext::remember_contended`). An answer other than `Contended` holds the attempt unmarked where it changed
nothing (`SlotContext::remember`) and drops it where it changed the state (`SlotContext::forget`); a refill
empties the memory. At the run's end, after the liveness phase, the engine reads `SlotContext::held_contended`
of every slot: an attempt that the memory holds marked on the current state had the last answer `Contended`,
and nothing has moved since. The first such attempt, in slot order and then key order, fails the run with the
failure id `not-live` and names the slot and the attempt. The check runs with the oracle on and off, as the
bounds do; with the oracle on the end conditions still run once, and their counts and violation join the report
as they do at the bound.

`not-live` joins the closed list of failure ids of
`25-a-run-is-named-by-commit-case-and-seed-and-its-digest-covers.md` as `report::FailureId::NotLive`: the list's
`liveness-bound` names a bound reached, and this failure reaches no bound. The case
`an_attempt_answered_contended_at_every_opportunity_fails_as_not_live` runs a role step whose kernel call answers
`Contended` always, and `an_attempt_answered_contended_once_and_then_done_passes` one that answers it once.
