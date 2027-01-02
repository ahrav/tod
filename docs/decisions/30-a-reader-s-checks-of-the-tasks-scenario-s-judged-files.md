# A reader's checks of the tasks scenario's judged files
Area: Simulation rig

This entry amends the entries of ticket 30 that each paragraph below names. Where a paragraph names a rule of
one of them, it replaces that rule; the rest stands. A reader who built none of the scenario read its test
files and the checks inside its role code, and found each point as a check that passed with its subject broken.

**`row3.successor`.** This amends `30-review-changes-to-the-tasks-scenario-s-effect-rows.md` and
`30-the-effect-row-case-the-two-acceptance-cases-and-their-witne.md`, which count a request or a step. The
counter counts a `request_effect` made again on the row and answered `Ok`, where the stored payload is another
worker's encoding of the row. A step that names that stored intent counts `step.named_stored` alone. Under the
old rule a successor that stepped the row and never called `request_effect` on it earned the credit of row 3,
whose subject is the id of a repeated request. Each credit of `row3.successor` now stands beside one of
`row3.again`, and the cohort test of `tests/tasks.rs` holds that order at the seeds 0 to 63.

**`fault.receipt_again`.** This amends `30-the-effect-row-case-the-two-acceptance-cases-and-their-witne.md`.
The counter counts where the repeated call is `record_receipt`, the call answered `Confirmed`, and a keyed read
of the store behind the call holds the operation `Confirmed` with the receipt of its held write, as row 4's
counters read it. The fixture sees the slot start `record_receipt`, the verb's decision record 0 and the call
make no destination lookup, also where a nested put reopened the operation as `Unknown`; `reconcile` looks the
write up from that state. The cohort test holds each seed's count to its `record_receipt` draws.

**`episode4`.** This replaces the paragraph on `episode4` of
`30-episode-4-has-a-witness-counter-of-its-own.md`. `Engine::before` notes the slot at the port call where the
fault plan fires episode 4. `Engine::after` counts `engine::witness::EPISODE_4` behind that slot's `deliver`
where the call was granted `ApplyAndFail`, its answer is a failure and the destination holds the operation's
write. A firing whose call receives another grant counts nothing. The edit of ticket 28's engine file is the
constant, one field of the run's state and those two sites. A test of the scenario runs each firing of the
seeds 0 to 63 three times: as the plan grants it, under a forced `Proceed` and under a forced `FailBefore`.
The first run counts 1 and the forced runs count nothing.

**The slot's step.** `Slot::step_noting` tells an observer each role that the step tried and what the role
did, and `Slot::step` is that function with an observer that does nothing. The role-order test records each
role's act or idle through it and holds the draw to the record: the roles tried are the drawn order up to the
first that acted, the trace shows the same roles, and a host step that began with a `bind` enabled acted. A
test of the check itself feeds it notes that end too soon or run on behind an act, and each fails.

**A panic in a case's setup.** This amends `30-short-round-changes-to-the-tasks-scenario-s-effect-rows.md`.
`scenarios::tasks::captured` runs a case's body and returns, for a panic inside it, a failed report of the case
at its seed with the failure id `panic` and the payload's text. `run_shape` builds its plan, its scenario and
the engine's run under it, and the edited-value case runs its setup under it. A graded test whose setup panics
then fails with the failure text of its report, which holds the case, the seed and both replay commands.
