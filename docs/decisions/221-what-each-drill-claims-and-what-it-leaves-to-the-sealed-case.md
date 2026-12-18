# What each drill claims and what it leaves to the sealed cases
Area: Drills and loads

Each drill draws its whole schedule from its seed through the core's `InMemoryEntropy` before its first step.
After each step of its script it hands a snapshot to the core's `check_state` and, with the snapshot before it,
to `check_step`; at the end it hands the last snapshot to its invariant's end condition, `end_intake` for
`stop-intake` and `end_waits` for `cancel-wait`. A step is one act of the script: an append to the spool, a call
of a kernel verb or a health reading.

`stop-intake` (invariant 5, fault `delay`). Its schedule holds two to four quiet checks, each behind an interval
of 1 to 60,000 ms of store time, and a burst of 1 to 8 arrivals. A quiet check moves the store's clock by its
interval, reads `intake_health`, which must answer `Quiet`, and calls `intake` over the empty spool, which stores
the cursor's good check. Then the intake stops: the drill reads its own clock, the time of the last good check, and
the cursor's stored good check must equal it; the burst is appended to the spool, the clock moves to that reading
plus `STALE_AFTER_MS`, 60,000 ms, where the reading must answer `Quiet` and `raise_alerts` must answer
no note, and to one millisecond past it, where the reading must answer `Stale`, `status` must list the stale
alert of `intake` whose onset is the bound as unrecorded, `raise_alerts` must answer the one
note of that alert and `status` must then list it, recorded, as the
one standing stale alert of `intake`. One millisecond later, still stopped, `raise_alerts`
must answer no note again. The recovery is one `intake` call, which must store the whole burst, each arrival as
exactly one event whose payload reads back from the blob store as the bytes appended; a further
`raise_alerts` must answer no note, and a last reading must answer `Busy`, since the burst stands pending. Each
reading goes to `i5_e`, which the state check does not call, so `i5_e`'s premise count equals the count of
readings, the quiet checks and three more;
`end_intake`'s equals the burst's size, and the store ends with one note, at the stale alert's id. At each raise the oldest pending event
is younger than the old-work threshold of 60,000 ms, so the old-work alert is never raised. What it claims: over
the record store, the blob store and the spool on disk, the kernel reads a stopped intake as stale one
millisecond past its bound and quiet at the bound, in its reading and in its alerts, records the stale alert once
while the stop lasts and lists it, and the recovery takes in what was appended while the intake was stopped.

`cancel-wait` (invariant 3, fault `reorder`). One arrival is taken in and bound, which makes one task, and the
drill claims that task. Its schedule draws whether a completion that carries the wait's correlation id is taken in
before the registration (an early run), the order of the completion and the timeout, and a deadline 1 to
60,000 ms after the store's time at the registration. The task registers one wait; where the completion came
early, the registration stores the wait `Completed`, and otherwise `Open`. Three settlement calls follow:
`cancel_task` first, then the completion and the timeout in the drawn order; a late completion is taken in just
before its call, and the store's clock moves to the deadline before the timeout. The cancel must leave the task
`Cancelled` with a fencing token past the claimed lease's. After the registration, after the cancel and at the
end the stored wait must carry the claimed task and the drawn deadline. Each of the two later calls must
answer `AlreadySettled` with the first settlement's state, and the stored wait's state must equal it: `Completed`
for an early run and `Cancelled` for a late one. Each take-in must store its one arrival as exactly one event,
whose id the script binds or settles with. The completion's event must read `Handled` and bound to the wait's
task after the registration of an early run and after each completion call. At the script's end the store must
hold exactly one wait. The record store removes no row, so one wait at the end is one wait at each snapshot behind
the registration, and a kernel that registers a second wait of the task and cancels both reads `fail`; the case
`a_second_stored_wait_of_the_task_reads_fail_by_a_missed_answer_alone` stores such a wait ahead of a late run,
whose cancel settles both, and reads a missed answer alone. What it claims: over the stores on disk, the cancel
takes effect, the first settlement stands and no
later call rewrites the wait, which `i3_c` judges at each step behind it, and `end_waits` finds the wait settled.
The drawn order shows in the stores of a late run alone, where the completion's event is taken in before the
deadline when the completion goes first and at the deadline when the timeout goes first; in an early run both
later calls meet a wait that the registration settled.

What each drill leaves to the sealed cases of `crates/tod-core/tests/invariants.rs`:

- The unreadable leg of invariant 5. `stop-intake` fails no read of the spool, so it never reads `Unreadable`; the
  sealed cases `unreadable_source_is_named` and `quiet_vs_broken_intake` hold that leg.
- A power cut. Neither drill cuts power or kills its process: both run in one process over stores that sync each
  commit, and they claim nothing for a power cut, as issue #209 claims nothing for one. The kill of a holder child
  is the drill `kill-after-accept` of PR7b.
- The orders of settlement. `cancel-wait` plays the cancel first, then one completion and one timeout over one
  wait; the sealed cases `first_settlement_wins` and `early_completion_matched_at_registration` hold the rule over
  the other orders and the registration's match of an early completion. The timeout meets a wait that the
  registration or the cancel settled, with the store's clock at the deadline, so the drill claims nothing for the
  instant at which a timeout comes due; the kernel's case `due_wait_times_out_once` holds a due wait.
