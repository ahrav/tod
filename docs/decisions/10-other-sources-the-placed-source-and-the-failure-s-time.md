# Other sources, the placed source and the failure's time
Area: Invariant tests

This entry extends "The intake checks keep each cursor's registration" with three checks of the I5 cases and
corrects one sort of the burst case, before the file is sealed.

- **Every other source across an intake call.** Right before each intake call, `intake_once` and
  `intake_refused` read every other source's cursor with its store version and the source's acknowledged
  position; right after the call they require each unchanged. A call that also rewrites another source's
  cursor, or acknowledges another source past its stored position, fails at that call. Every intake call of
  this part of the file goes through one of the two helpers.
- **A failure of the placed source.** The unreadable case fails one read of `weekly`, the source with a scope
  and a compartment of its own, through `intake_refused` and within its bound, and reads its health with its
  own evidence. The failure stands on `weekly`'s cursor under the scope and the compartment of `weekly`'s own
  event, apart from the fixture's, so a failure commit that copies another cursor's placement onto `weekly`
  fails.
- **The failure's time.** The step draw of the unreadable case leaves one millisecond after the good read, and
  `nightly` and `weekly` fail at that millisecond, strictly after the fixture source's good check. The fixture
  source still reads `Busy` with no failure, so a health reading that takes the compartment's newest failure
  only when it is strictly newer than the queried cursor's good check fails. Before the fixture source's good
  read, while it still holds its last failure, an empty good read of `nightly` through `intake_once` leaves the
  compartment a good check newer than that failure, and the fixture source still reads `Unreadable` with its own
  failure's time, so a health reading that reports `Unreadable` only where the failure is newer than the
  compartment's newest good check fails.
- **The burst's last scan and the returned ids.** The two lists of the final scan are sorted by the delivery key
  alone, through a destructuring closure, and compared whole. `stored_new_events` requires as many returned ids
  as added events and finds each added event's id among the returned ones by equality, which holds exactly when
  the returned ids are the added events' ids, each once. No set or sort of this part of the file orders an event
  id, and no line reads a tuple field by `.0`.
