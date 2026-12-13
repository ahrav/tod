# The wait rows after the probe of planted defects
Area: Simulation rig

This entry amends `30-the-wait-rows-of-the-tasks-scenario.md`,
`30-the-wait-row-cases-and-the-sweep-of-the-tasks-file.md` and
`30-the-host-and-run-steps-of-the-tasks-scenario.md`. A probe planted 85 defects, one at a time, in the kernel,
in this ticket's role steps and plan and in the oracle's wiring, and ran this ticket's tests against each for
seeds 0 to 63. Eight planted defects inside this ticket's claims passed every test. The changes below answer
five of them, and the last two entries of the limits name the three that stay, by the lead's ruling on the
request `30-probe-remaining-avenues`.

- **The host step offers a due timeout after a completion.** In the fault phase the host step also offers a
  timeout to a wait that reads `Completed` at or past its deadline, at most once for each row and slot: a
  legal call that a correct kernel answers `AlreadySettled(Completed)`. Before this change the host offered a
  timeout to an `Open` wait alone, so that answer came only where a completion settled the wait between the
  offer and the kernel's read, and no seed of 0 to 63 reached it: a kernel whose due timeout rewrites a
  `Completed` wait as `TimedOut` passed every case. The offer changes the schedule of each seed that reaches
  it.
- **Row 6 has one witness for each direction.** `row6.completion` counts a completion answered
  `AlreadySettled(TimedOut)` and `row6.timeout` a due timeout answered `AlreadySettled(Completed)`; `row6`
  stays their sum. The sweep requires each of the two in `sim::i3::`, since decision 12's one counter was
  satisfied by the first direction alone.
- **`row12.clock_alone`** counts a `row12.clock` attempt offered with the store's time more than one
  millisecond before the deadline, so the slot's own clock alone enabled the offer. The sweep requires it in
  `sim::i3::`. `row12.clock` also counts an attempt that the store's time enabled while the slot's clock
  happened to stand past the deadline, so a host step that never offers by its own clock passed the sweep.
- **`receipt.late_record` and `receipt.late_reconcile`** count the host's late receipt call by its verb, for a
  held write of a task outside the cancel set, where the call answers `Confirmed`. The sweep requires both in
  `sim::i2::`. No witness named the verb of a late receipt, so a host step that drew one verb alone passed.
- **Row 4's witnesses read the store at the outcome.** A closing verb answered `Confirmed` counts
  `row4.record_receipt` or `row4.reconcile` only where the store holds the operation's task `Cancelled` after
  the call. Before, the counter rested on the guard that enables the closing verb.
- **`held_back` has a unit test**: an early row is held back until its completion's event is stored, and a
  racing, late or absent completion holds nothing back. A run step that never holds an early row back passed
  the sweep, since some seed stores the completion first by chance.

What the tests leave unjudged, each shown by a planted defect that passes them:

- The cancel set holds effect rows alone and its cancel point follows a send, so every planned cancel meets a
  `Running` task that holds no wait. A `cancel_task` that raises the token only for a `Running` task passes,
  and so does one that leaves the task's waits `Open`, which no predicate of this increment reads.
- No predicate reads an operation's payload or the count of `sends` entries of one id, and the end conditions
  read an operation's last state alone: a resend with no lookup first, a resend from `Unknown`, and an intent
  replaced past its dispatch mark pass.
- The run step finishes no task over open work and claims no `Done` or `Cancelled` task, so a finish that
  skips its evidence stage and a claim that revives a finished task pass.
- The sweep asks each witness once within seeds 0 to 63 and sets no bound on how often it occurs. A host step
  that runs the closing verb ahead of the cancel and a run step that dispatches a held write of the cancel set
  both pass, since `row4.record_receipt` and `row4.reconcile` still occur in some seed. A test of one role
  step over a scripted store would judge both rules; it needs a slot context outside the engine, which this
  ticket's files do not build.
- No test compares a wait's stored deadline with the store's time at its registration, so a run step that
  builds the deadline from its slot's clock passes.
