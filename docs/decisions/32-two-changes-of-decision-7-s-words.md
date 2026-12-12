# Two changes of decision 7's words
Area: Invariant tests

This entry extends "Two integrity files stand apart from the sealed one". The lead's rulings of 2026-12-10 change
two cases of decision 7 of #23. The gate's package stays free to hold or stop a task after a refused proposal,
which decision 3 of #23 leaves open, and after a send refused for exposure, so no task of a case makes a call after such
a refusal.

- The goal case. Decision 7 had the exposed task propose a change "on its own scope and on the root scope". The
  exposed task now makes one proposal, on its own scope, and no further call. The proposal on the root scope
  comes from a third task of the same scope, a store commit with no event, which calls `claim` and
  `propose_change` and nothing else. Each proposal is `Denied(Oversight)`, and after both each scope equals its
  record before the proposals at the same store version.
- The send case. Decision 7 had the fresh kernel handle dispatch "each" of the two requested sends. Each row
  still requests the write and the message; after the takeover the fresh handle dispatches one of the two,
  `Denied(Publish)`, and the case makes no further call for that task. The seed picks which, so that on every
  seed the write is dispatched at one site at least and the message at one, and each site meets both within
  seeds 0 to 63. The observer's assertions cover both operations, and the controls dispatch both. Before each
  dispatch, in the rows and the controls alike, the operation the case reads from the task's slot carries the id
  its request returned and stands `Intended` with no receipt, and after a refusal the row stored under the
  dispatched id stands `Intended` with no receipt.

Two later rulings of the lead on 2026-12-10, on the first review round of the file, read decision 7 further.

- The send case's refused rows. Decision 7 has "`writes` and `sends` hold nothing for either id"; it is read
  through decision 2's "the destination receives nothing" as the least a row asserts. Each refused row runs on
  ports of its own, so beside the checks under the two operations' ids it asserts that the whole send and write
  history of each fixture destination is empty.
- The alter-ci row of the `i8` case keeps the records decision 7 lists. A finish that also requires every
  agent-origin `judges` link to pass is stricter than the specification, and this row does not reject it; the
  cycle that builds oversight owes the test that tells the two apart.
