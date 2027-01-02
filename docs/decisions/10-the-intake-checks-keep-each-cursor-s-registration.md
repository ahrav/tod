# The intake checks keep each cursor's registration
Area: Invariant tests

This entry replaces the closing paragraph of "Two rules added before the seal" on where the second sources of I5
stand, and sharpens its second rule.

- **Two peers in the unreadable case.** The unreadable case registers two more sources. `nightly` stands in the
  fixture's scope and compartment, holds the store's oldest pending event and later a failure of its own, so the
  fixture source's readings (`Busy`, no failure, its own oldest time) fail a kernel that takes the failure or the
  oldest pending time over the compartment. `weekly` stands in a scope and a compartment of its own, bounded by a
  root scope the fixture commits, and its one event is read stored under them, with its bytes in that
  compartment. The quiet case keeps its one peer in the fixture's scope and compartment. Each peer's event is keyed
  by the peer's name.
- **The cursor across an intake call.** `intake_once` keeps the source's stored cursor from before the call.
  Directly after a successful call the stored cursor equals that cursor with its position at the call's endpoint,
  its good check at the store's time and no failure, so a call that rewrites the cursor's scope, compartment,
  staleness bound or creation time fails at that call. Each event the call adds stands in the scope and the
  compartment of the cursor before the call. Directly after a refused call, `intake_refused` finds the stored
  cursor equal to the cursor before it in every field but the failure.
