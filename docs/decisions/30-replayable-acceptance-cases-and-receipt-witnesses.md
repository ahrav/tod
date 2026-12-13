# Replayable acceptance cases and receipt witnesses
Area: Simulation rig

This decision amends `30-the-effect-row-case-the-two-acceptance-cases-and-their-witne.md` and
`30-second-review-changes-to-the-tasks-scenario-s-effect-rows.md`.

After either closing verb returns `Confirmed`, the host counts the row 4 witness only where a keyed store read
shows the operation `Confirmed` with the receipt of its held write. A later retry can repair a wrong answer
before the end check reads the store, so the witness reads the record in the same role step as the call.

The test file and the binary run the two acceptance cases from one library module, `replay_cases`, under
their exact libtest names. The binary adds them to the cases it replays one at a time, and `cases::all()`,
the list of the seed runs, stays as it was. A missing premise or an edit that the oracle passes returns a
failed report, so the failure text holds the case name, the seed, the trace and both replay commands.

The `I1.f` edit starts from a committed `Continue` step whose named wait is stored, and the case first checks
that the clean snapshot passes the `commit_step` rule. The edit puts the handled event back to `Pending` and
keeps the continuation, so only the rule's check of the event's status can reject it.

The all-words case fails where the plan enabled fewer than the five words. It asserts no word's landing,
since some seed's schedule reaches none of a word's faults.
