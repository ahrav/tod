# A run that answers Contended without end is not live
Area: Simulation rig

Ticket 27's role core classifies `KernelError::Contended` as an attempt that may be made again once the state
moves (`27-the-role-core-s-error-classes-come-from-the-reference-kernel.md`), and this ticket owns the other half.
`roles::attempt` holds an attempt answered `Contended` in the slot's memory with the state it ended on, so the
slot does not repeat it while nothing moved, and it now also tells the slot context whether the attempt's last
answer was `Contended` (`SlotContext::answered`). At the run's end, after the liveness phase, the engine reads
`SlotContext::held_contended` of every slot: an attempt whose last answer was `Contended` and that the memory
still holds on the current state was answered `Contended` at its last opportunity with nothing moved since. The
first such attempt, in slot order and then key order, fails the run with the failure id `not-live` and names the
slot and the attempt. The check runs with the oracle on and off, as the bounds do.

`not-live` joins the closed list of failure ids of
`25-a-run-is-named-by-commit-case-and-seed-and-its-digest-covers.md` as `report::FailureId::NotLive`: the list's
`liveness-bound` names a bound reached, and this failure reaches no bound. The case
`an_attempt_answered_contended_at_every_opportunity_fails_as_not_live` runs a role step whose kernel call answers
`Contended` always.
