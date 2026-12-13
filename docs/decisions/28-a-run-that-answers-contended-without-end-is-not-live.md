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

The state an entry is held on is the slot's stamp: a count of commits, the store's time, the pushes and the
phase. In the liveness phase the count is the run's applied commits that put at least one record, the round's
notion of progress in `28-what-counts-as-liveness-progress.md`, so a guard-only commit of any slot spends its
call, counts as applied for the probes, moves no stamp and releases no held attempt, and an attempt whose own
commit is guard-only is held unmarked. In the fault phase the count is every applied commit, as ticket 27 laid
it down. For the liveness phase this replaces the run's applied commits in the held state of the memory item of
`27-the-slot-context-marks-each-verb-and-judges-each-probe.md` and of the hold rule of
`27-the-role-core-s-error-classes-come-from-the-reference-kernel.md`. The verdict then holds in either slot order
(round three's `C4`): the case
`a_guard_only_commit_of_another_slot_releases_no_contended_attempt_in_either_slot_order` runs an attempt
answered `Contended` always beside another slot's guard-only commit in both orders with the oracle on and off,
and `an_attempt_whose_own_commit_is_guard_only_is_held_in_the_liveness_phase` one whose own commit is
guard-only.

`not-live` joins the closed list of failure ids of
`25-a-run-is-named-by-commit-case-and-seed-and-its-digest-covers.md` as `report::FailureId::NotLive`: the list's
`liveness-bound` names a bound reached, and this failure reaches no bound. The case
`an_attempt_answered_contended_at_every_opportunity_fails_as_not_live` runs a role step whose kernel call answers
`Contended` always, and `an_attempt_answered_contended_once_and_then_done_passes` one that answers it once.
