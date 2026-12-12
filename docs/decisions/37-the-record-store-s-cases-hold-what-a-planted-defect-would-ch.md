# The record store's cases hold what a planted defect would change
Area: SQLite record store

This entry adds to "One contract transaction is one SQL transaction", "The rollback rule", "What a read returns"
and "A failed writer is quarantined". A probe planted defects in the adapter one at a time and ran the cases
against each. The cases caught 206 of 228 at the head before this entry, and the cases below are the ones a
faulty adapter passed without.

- **Two more races of two handles.** The case `two_handles_at_once` keeps its race of 64 rounds, in which each
  commit checks the key the other puts. It gains a race on one key, where both commits of a round put the same
  key under `Absent` and, a round later, under `Version(1)`, and a race on one task's lease, where both commits
  are fenced under the token the task holds and put the task with the next token. In each round exactly one
  commit applies; the other returns `Conflict` of the key, or `Fenced` of the task, or `Unavailable` with no fault
  where its start was busy. An adapter that reads a put's expectation or a fence before `BEGIN IMMEDIATE` and
  trusts it inside the transaction passes the first race and fails these two.
- **A read fails once its index is gone.** Each indexed read names its index, so a handle that is open while a
  peer drops the index returns `Unavailable` from that read. The engine picks the same index for a statement that
  names none, so the answers and the restart case's counts alone cannot tell the two statements apart.
- **The error's text.** `fault()` and the detail of a read's error read `<step> failed: <class> error, code
  <code>`, the step, the class and the engine's code, with no message text of the engine. The quarantine case
  compares the text after each of its three faults and after the scan of the damaged page, and the interrupted
  read compares its detail.
- **Numbers at their edges.** A put under a version above `i64::MAX` conflicts also where its low 63 bits equal
  the row's version. An invalid transaction is `Invalid` ahead of a last reading that fits no engine integer. A
  `meta` row whose layout number or form level is below the handle's quarantines the next commit, as a higher one
  does.
- **The first error stays the fault** where a `ROLLBACK` fails after an engine error inside the transaction: the
  test denies the clock mark's update through the caller's authorizer, then ignores or denies the `ROLLBACK`.
- **A row is its kind with its key bytes.** A subject and a task whose keys hold the same bytes stand in two
  rows, and an update of one leaves the other.
- **An event at the body bound** lands with all four event index columns set: a pending event of exactly
  `MAX_BODY_LEN` bytes with a source of 256 bytes, a delivery key of 236 bytes or more and a correlation id.
  The wait-only task column remains null. Updating the event to handled clears its pending columns.

Three limits stand. The restart case counts the engine's steps for `from_connection`, `get` and the four indexed
reads; the reads a commit makes for its own guards and puts are uncounted. No case reads the connection's
`synchronous` setting after a commit: the store file's unit reads it at adoption, and a missing sync is outside
what a killed process shows. A summary whose count and time disagree and a read on a connection whose
transaction stays open are states the adapter's own statements and its rollback at the start of each call
exclude, so no case reaches the two branches that answer them.
