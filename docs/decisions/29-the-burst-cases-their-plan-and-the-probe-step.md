# The burst cases, their plan and the probe step
Area: Simulation rig

This entry and the next two fill the heading that `25-burst-scenario-binary-and-seed-list.md` opened, for
decisions 11 and 13 of the simulation rig's specification.

**The scenario.** `scenarios::burst` runs three slots on the fixture of `plan::fixture`: slots 0 and 1 each
loop the pump step, slot 2 loops the probe step. The fixture holds two sources, `alpha` and `beta`, and an empty
destination and subject list. The expected work is an empty task list, so the run holds no `bind`, `claim` or
`commit_step`. Three cases stand on it in `scenarios::burst::cases`:

| Case | Shape | Drawn crashes | Words |
|---|---|---|---|
| `sim::i1::intake_never_runs_ahead_of_stored_events` | interleaved | yes | the cohort's |
| `sim::i5::burst_and_health_while_the_service_is_stopped` | stopped | no | the cohort's |
| `acceptance::p10::two_runs_of_one_seed_give_one_line_and_the_next_another_digest` | interleaved | yes | all five |

The profiles follow decision 11's table: crashes between a commit and its `ack` belong to the first case, and
the second case's profile names none. Neither case runs an episode, since all four aim at tasks. The digest case
of package 10 runs the first case's workload with all five words, since seed 0 is cohort 0.

**The plan.** `plan::burst` draws the workload from the params stream before the first step, in one fixed
sequence whatever the shape and the words: the count of pushes, 20 to 50 with repeats included; one to three
repeats inside a read and one to three across reads; whether the second source receives arrivals; a source for
each of the 50 key ordinals a plan can hold; an original for each of the six repeats a plan can hold; and the
pumps' batch range, a start of 2 to 5 and an end of 31 to 60, on both sides of the intake commit bound of 30.
Where the second source receives arrivals, each distinct key draws its source, and where every key drew one
source, the last key takes the other, so both sources receive keys. Repeats enter where the run enables
`duplicate`, as the fault table's form "a delivery key pushed again inside one read and across reads". A repeat
inside a read stands right behind its original with the original's hold, so the two are pushed one behind the
other in the same readiness pass, each a push of its own, and the first
such repeat's original is key 0, the first push of its source: a read from the source's start takes at least
the smallest batch of 2, so the original and its twin meet in one read. A repeat across reads waits until the
store holds its original's event; it is a planned arrival, so where its original is stored only in the liveness
phase, the repeat is pushed there too. The engine reports `duplicate` at an applied `intake` commit whose
consumed deliveries, read from the world's log of the source's pushes, repeat a key.
The case's words come from `faults::Profile::words`, the one rule the fault plan reads too. At most 50 pushes
keep the liveness bound, twelve port calls for each arrival, at or under 600.

- *Interleaved.* The pumps run from the start. In half the plans, by the plan's draw, both sources receive
  arrivals, and of a source's keys the first half by their order, rounded up, go at once. In the other half
  every arrival goes to the first source and its first three quarters of keys go at once, so a plan of 41 keys or more
  stands a read past the commit bound, which the kernel cuts into chunks. A later key at index `i` among all of
  its source's keys waits until
  the source has stored `i / 2` deliveries. The part that goes at once reaches every such length, so each push
  becomes ready, and the later pushes fall inside running verbs.
- *Stopped.* The burst is pushed while the first probe is in flight, and the pumps rest while fewer pushes
  stand than the burst holds; then they pump. The resting pumps are workload and run in every cohort. The
  second source receives arrivals in half the plans, by the plan's draw, and stays unread in the other half.
  A repeat across reads goes after the pumps start.

The params stream takes the same count of draws in every plan. The trace records each value the plan uses (the
counts, the share, each distinct key's source, each repeat's original and the batch range) as a decision of the
whole run, ahead of the first fill; the unused draws stay out of it, and the recorded values determine the plan,
so the digest covers it: `scenarios::Scenario` gains the list `decisions` of trace kinds and values, which the engine records
first. The kinds stand in the range of this unit, `0x0400` to `0x04ff`: `0x0400` the probe's pick and `0x0410`
to `0x0415` the plan's six kinds, named in `plan.rs`. This extends
`28-a-run-its-scenario-and-its-arrivals.md`, whose scenario held no decision of its own.

**The probe step.** `roles::intake::Probe` calls `intake_health` on one of its sources where the run's count of
applied commits or the store's time differs from what the slot's worker saw at its last probe of that source.
A probe answered `Contended` leaves that record as it was and stays in the slot's attempt memory, which holds it
until the slot's stamp moves: a commit, a move of the store's time, a push or the change of phase. So the
liveness phase probes once more a source last answered `Contended` in the fault phase, on its unchanged state,
and a second `Contended` answer there holds the attempt on the run's final state, where the not-live check,
which runs once every planned arrival stands pushed, of
`28-a-run-that-answers-contended-without-end-is-not-live.md` reads it. This extends the ticket's enabling
rule, the count of applied commits or the store's time, by the phase for a `Contended` answer alone, so that a
kernel that answers `Contended` without end fails as not-live also where nothing commits after the fault phase.
The probe leaves out a source its attempt memory holds, so every pick is followed by its `intake_health` call.
It reads the count through the slot context and never a snapshot, so it decides alike with the oracle on and
off. It lists the enabled sources in fixture order, its list sorted and without repeats, and takes one by a
draw on the slot's workload stream. A refill brings a fresh worker, which has probed
nothing. The probe returns whether it was judged (`SlotContext::probe`), and for a judged probe of a source whose
cursor holds no failure it counts row 8's two witnesses of decision 12: `row8.at_bound` where the store's time
equals the staleness bound (the good check, or the cursor's creation, plus `stale_after_ms`), and
`row8.past_bound` one millisecond past it.

**The workload's counters.** The engine counts them at an applied `intake` commit that moved its cursor, so a
later call of the verb that fails takes nothing back. `workload.split_read` counts an `intake` once where a
commit moved its cursor after an earlier commit of the same verb took exactly the commit bound of 30 deliveries
while its read found more than 30 unread past the stored cursor, a backlog the engine measures at the source
read the adapter receives, after any nested step: the kernel cut the read at the bound and read on, the
profile's batch past the commit bound at work. A first read of fewer than 30, or of exactly the 30 that stood,
counts nothing. `workload.repeat_read.inside` counts a commit whose consumed deliveries repeat a key among
themselves, and `workload.repeat_read.across` one that consumed a delivery whose key a push ahead of its read
holds; the engine reads both from the world's log of the source's pushes, and either lands `duplicate`. A
cursor that moves past deliveries the commit leaves unstored counts neither, which `I1.a` judges.

**The engine's counters.** Three changes to the table of `28-the-engine-s-witness-counters.md`, each so that a
witness of A9's list counts only where its wrong kernel would stand:

- `fault.failed_store_read.intake` counts a fail-before grant on a store read while the slot's verb in flight
  is `intake`, beside `fault.failed_store_read`, which counts such a grant in any verb. A9's list names a failed
  store read inside `intake`, and the probe's reads would meet the wider counter alone.
- `fault.ack_again` counts an acknowledgement that re-made a lost one. The engine keeps, for each source, the
  positions whose acknowledgement a fault lost, and for each slot the position that an `intake` commit moving its
  cursor wrote past the adapter's acknowledged position and that the slot has yet to acknowledge. The kernel's
  `ack` covers exactly the position its chunk's commit wrote, so that pending position is the `ack`'s target. A
  position is lost where a fail-before grant refused the `ack`, a crash grant cut it, or the commit applied
  under an apply-and-fail grant, so the verb returned before its `ack`, each where the position still lies past
  the adapter's acknowledged position read after any nested step. A commit that left its cursor where it stood,
  such as a failure record or an empty read, owes and loses nothing. An acknowledgement that moves the source's
  position retires every lost position at or below its own, and counts once where it retired one, its position
  stays at or below the stored position the `intake` found at its start mark, and no other slot's `intake` of
  the source holds a pending position at or past the highest retired one, which that slot's own `ack` covers.
  A slot whose `ack` in flight was granted a fail-before or a crash stands outside that peer check from the
  grant until the engine applies it, since that `ack` covers nothing: an `intake` nested inside it that
  acknowledges the lost position counts. The engine marks the slot once the call's grant is final, which in a
  test is behind a forced grant, and ahead of any nested step; it clears the mark where it applies the grant
  and at the verb's end mark.
  So the later `intake` acknowledges what was already stored, also where its read returned nothing new. An
  acknowledgement of new deliveries, an older acknowledgement below a later loss, and an `intake` nested ahead
  of a peer's pending `ack` that proceeds count nothing, and in those schedules a kernel that acknowledges only
  after a chunk that consumed something passes.
- `fault.crash_before_ack` counts a crash grant on the `ack` right behind the same slot's applied commit where
  the crash loses that commit's pending position, the cut between an `intake` commit and its `ack`, beside
  `fault.crash_after_commit`, which counts a crash on the port call after any applied commit. Within seeds 0 to
  63 it counts in the digest case; the first case's own runs reach `fault.crash_after_commit`.

**An arrival that is never pushed.** A run whose liveness phase ends at quiescence with a planned arrival unpushed
fails as `arrival-held`, ahead of the not-live check and the verdict, and with the oracle on its detail adds
the end conditions' finding on the final snapshot over the deliveries already pushed, which is `none` where
those all stood stored and acknowledged. A phase that ends at its bound fails as `liveness-bound` instead. `arrival-held` is a failure id this unit adds to the closed list
of `25-a-run-is-named-by-commit-case-and-seed-and-its-digest-covers.md`, and it fails the run with the oracle on
and off. The end
conditions read the pushes that happened, so without it a stopped burst that no probe released, because the
kernel's `intake_health` made no port call, would pass with nothing taken in.
