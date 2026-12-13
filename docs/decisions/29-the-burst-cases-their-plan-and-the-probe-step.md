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
Repeats enter where the run enables `duplicate`, as the fault table's form "a delivery key pushed again inside
one read and across reads". A repeat inside a read stands right behind its original with the original's hold,
so both go in one push; a repeat across reads waits until the store holds its original's event. The pump
reports `duplicate` where its `intake` counted a repeated delivery, which is where the repeat changed an event.
The case's words come from `faults::Profile::words`, the one rule the fault plan reads too. At most 50 pushes
keep the liveness bound, twelve port calls for each arrival, at or under 600.

- *Interleaved.* The pumps run from the start. In half the plans, by the plan's draw, both sources receive
  arrivals, and of a source's keys the first half by their order, rounded up, go at once. In the other half
  every arrival goes to the first source and its first three quarters go at once, so a plan of 41 keys or more
  stands a read past the commit bound, which the kernel cuts into chunks. A later key at index `i` waits until
  the source has stored `i / 2` deliveries. The part that goes at once reaches every such length, so each push
  becomes ready, and the later pushes fall inside running verbs.
- *Stopped.* The burst is pushed while the first probe is in flight, and the pumps rest while fewer pushes
  stand than the burst holds; then they pump. The resting pumps are workload and run in every cohort. The
  second source receives arrivals in half the plans, by the plan's draw, and stays unread in the other half.
  A repeat across reads goes after the pumps start.

Each draw enters the trace as a decision of the whole run, ahead of the first fill, so the digest covers the
plan: `scenarios::Scenario` gains the list `decisions` of trace kinds and values, which the engine records
first. The kinds stand in the range of this unit, `0x0400` to `0x04ff`: `0x0400` the probe's pick and `0x0410`
to `0x0415` the plan's six kinds, named in `plan.rs`. This extends
`28-a-run-its-scenario-and-its-arrivals.md`, whose scenario held no decision of its own.

**The probe step.** `roles::intake::Probe` calls `intake_health` on one of its sources where the run's count of
applied commits or the store's time differs from what the slot's worker saw at its last probe of that source.
It reads the count through the slot context and never a snapshot, so it decides alike with the oracle on and
off, and it picks among the enabled sources in fixture order. A refill brings a fresh worker, which has probed
nothing. The probe returns whether it was judged (`SlotContext::probe`), and for a judged probe of a source whose
cursor holds no failure it counts row 8's two witnesses of decision 12: `row8.at_bound` where the store's time
equals the staleness bound (the good check, or the cursor's creation, plus `stale_after_ms`), and
`row8.past_bound` one millisecond past it.

**The pump's counter.** `workload.split_read` counts an `intake` that consumed more deliveries than one intake
commit holds, the profile's batch past the commit bound at work.

**The engine's counters.** Two changes to the table of `28-the-engine-s-witness-counters.md`, each so that a
witness of A9's list counts only where its wrong kernel would stand:

- `fault.failed_store_read.intake` counts a fail-before grant on a store read while the slot's verb in flight
  is `intake`, beside `fault.failed_store_read`, which counts such a grant in any verb. A9's list names a failed
  store read inside `intake`, and the probe's reads would meet the wider counter alone.
- `fault.ack_again` counts an acknowledgement that moves a source's position, after an earlier one of that
  source was lost, only where the acknowledged position stays at or below the stored position the `intake`
  found at its start mark: the later `intake` acknowledges what was already stored, also where its read
  returned nothing new. An earlier acknowledgement is lost where a grant failed it, a crash grant cut it, or
  the `intake`'s commit applied under an apply-and-fail grant, so the verb returned before its `ack`. Where a
  later read returns new deliveries, its acknowledgement covers the lost one too, and a kernel that
  acknowledges only after a chunk that consumed something passes there; that schedule no longer counts.

**An arrival that is never pushed.** A run whose liveness phase ends with a planned arrival unpushed fails as
`arrival-held`, a failure id this unit adds to the closed list of
`25-a-run-is-named-by-commit-case-and-seed-and-its-digest-covers.md`, with the oracle on and off. The end
conditions read the pushes that happened, so without it a stopped burst that no probe released, because the
kernel's `intake_health` made no port call, would pass with nothing taken in.
