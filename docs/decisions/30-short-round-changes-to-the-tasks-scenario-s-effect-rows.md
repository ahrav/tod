# Short round changes to the tasks scenario's effect rows
Area: Simulation rig

This entry amends the entries of ticket 30 that each paragraph below names. Where a paragraph names a rule of
one of them, it replaces that rule; the rest stands. The review panel's short round on the second review's
fixes found each point.

**A panic in the edited-value case.** This amends `30-replayable-acceptance-cases-and-receipt-witnesses.md`.
The case's body runs under the engine's panic capture. A panic in the setup, in an edit or in an evaluation
returns a failed report of the case at its seed, with the failure id `panic` and the payload's text, so the
runner prints the failure text with both replay commands and the binary exits with status 1. A payload other
than text is leaked, as the engine's handler leaks it, since its destructor could panic outside the capture.
The engine's `text`, which reads a payload's text, is `pub(crate)` for this use.
