# Witnesses for wait arrivals and applied registrations
Area: Tasks scenario

This entry replaces `164-the-wait-rows-of-the-tasks-scenario-and-their-three-cases.md` for the
arrival, settlement and witness rules below. The original entry retains the design recorded in
`652c4c0`. `7eb3e62` changed settlement and plan validation; `36e4455` changed the observations
used by the sweep. The host and run still choose their actions from the seeded schedule.

**Arrival.** The plan draws early arrivals and short racing or late deadlines only when `reorder`
is enabled. A racing arrival can also be pushed after the wait is stored, so choosing the racing
class alone proves nothing about the push. `wait.push_during_registration` counts an actual push
while a slot is inside a `register_wait` or `commit_step` for that correlation ID. The I3 sweep
requires at least one such push in seeds 0 through 63. This witness concerns the source push;
durable intake can follow later.

At an applied intake commit, `row5.early` counts a newly stored correlated event whose wait is
absent. Intake before registration or after settlement reports `reorder` when the run enables it.
Intake while the wait is open does not qualify, even if a timeout beats the later settlement
offer. `row5.register` counts a `register_wait` that starts with a matching pending completion
and no wait, then creates the wait. An applied commit counts even if its caller loses the reply;
a refusal or a repeat that leaves the same wait in place cannot create another witness.

`early_first` forces the first finding-serving task's first wait to be early and registered ahead
when `reorder` is enabled. The plan rejects shapes that cannot supply a required wait or effect
row. Each later delivery uses the task bound to the first row's uncorrelated event. A cancelled
task releases its remaining racing and late arrivals even when its wait can no longer register.

**Settlement.** In the fault phase the host also offers a due timeout to a completed wait.
`row6.after_completion` and `row6.after_timeout` count the two opposite settlement refusals
separately. Only an early timeout can validly return `NotDue`. Each slot may repeat a registration
of its leased task with a deadline one millisecond beyond the ordinary request at the current
store time. An `Ok` spends that repeat; a changed stored deadline witnesses `duplicate`.

**Sweep and replay.** The crash case must witness both episode 3 and takeover from the crashed
holder. The sweep compares the oracle on and off at seed 0 and at all eight seeds of cohort 7,
superseding the single-seed comparison in `30-review-changes-to-the-tasks-scenario-s-effect-rows.md`.
The all-words case uses mixed rows: its forced first wait supplies the pending completion that the
registration rule needs. This supersedes the effect-only profile in
`30-the-effect-row-case-the-two-acceptance-cases-and-their-witne.md`. Seeds 10, 15 and 45 of I2
remain historical regression inputs; the engine's lease-expiry test exercises the clock boundary
directly. A failed graded task writes its verdict, trace tail and both replay commands to process
stderr so that libtest capture cannot hide them from a grader. The replay binary keeps its own
standard-output contract.
