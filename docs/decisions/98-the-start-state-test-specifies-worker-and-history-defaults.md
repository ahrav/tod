# The start state test specifies worker and history defaults
Area: Formal evidence

This decision replaces the description of `startStateTest` in
`98-each-check-of-the-records-ticket-has-a-witness-and-a-control.md`. The test specifies both worker keys,
each worker's complete idle state, and the empty history independently of the constructors used by `init`.
Sharing those constructors let an incorrect default change both the actual and expected values together.
Two controls distinguish the checks: setting the idle read's `wake` flag or the initial history's `late`
flag to true fails the corresponding expectation. The directed test adds no transition to the checked model.
