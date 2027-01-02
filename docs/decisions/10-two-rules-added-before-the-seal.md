# Two rules added before the seal
Area: Invariant tests

Two rules bind the cases of I3, I4 and I5 before the file is sealed. Each is carried by a helper of part two, so
a case cannot make the call without the check.

- **The state between two verbs.** Every case of part two that requests an effect and dispatches it later does
  both through `requested` and `dispatched` of the I4 module. Directly after `request_effect` the operation stands
  `Intended` with no receipt, and every destination of the fixture holds the sends and writes it held before the
  call; for the publish case's label, the first effect of the run, that is every destination quiet. Directly
  after an admitted `dispatch` the operation stands `Confirmed` with the receipt of its one write, its
  destination saw exactly one more send, of the operation's id, and holds exactly one more write, under that id,
  and every other destination holds what it held before. Directly after a denied `dispatch` the operation keeps
  its record and its store version, and every destination holds what it held before. A kernel that sends at
  request time and only confirms at dispatch fails at the request.
- **Every intake call.** Every successful intake call of part two goes through `intake_once` of the I5 module:
  the burst's waves, the drains of `intake_checked` (the I3 completions and the unreadable case's first batch),
  the drain of `finding_task_checked`, which the I3 and I4 cases use in place of part one's `finding_task`, the
  second source's intake, the quiet case's empty polls and the unreadable case's good read. Directly after the
  call the position it returns equals the position the source's stored cursor holds and the position the source
  acknowledges, and only then does `stored_new_events` judge the events it added. Every refused intake call of
  part two goes through `intake_refused`, after which the source acknowledges the position its stored cursor
  holds. A kernel that returns or acknowledges a position past its stored cursor fails at the call that did it.

The unreadable case's second source stands in a scope and a compartment of its own, bounded by a root scope the
fixture commits, and its one event is read stored under them, with its bytes in that compartment. The quiet
case's second source keeps the fixture's scope and compartment, so a health answer that counts pending events by
compartment instead of by source still fails there.
