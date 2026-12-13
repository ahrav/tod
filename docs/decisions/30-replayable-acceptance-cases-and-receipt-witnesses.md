# Replayable acceptance cases and receipt witnesses
Area: Simulation rig

This decision amends `30-the-effect-row-case-the-two-acceptance-cases-and-their-witne.md` and
`30-second-review-changes-to-the-tasks-scenario-s-effect-rows.md`.

After either closing verb returns `Confirmed`, the host counts the row 4 witness only where a keyed store read
shows the operation `Confirmed` with the receipt of its held write. A later retry can repair a wrong answer
before the end check reads the store, so the witness reads the record in the same role step as the call.
