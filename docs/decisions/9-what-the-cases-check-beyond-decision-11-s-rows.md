# What the cases check beyond decision 11's rows
Area: Invariant tests

The two review rounds of the file's first draft named checks a wrong kernel could slip past. Most of the checks
added restate a rule of decision 8 directly; the bullets below record the ones that needed a reading of the
specification, and none asks more of a kernel than decision 8 does.

- `cursor_after_durable_intake` draws 3 to 8 deliveries with the repeats counted, keeps one repeat inside the
  first read at a drawn distance from its original and one across reads, both with changed bytes. Each event keeps
  the first push's bytes, since dedupe is by delivery. Deliveries 0 and 1 carry equal bytes, so on a schedule of
  four or more deliveries, which pushes both, an intake that dedupes by payload drops one. At each cut the stored
  and acknowledged positions are ones the intake issued for their prefixes, the acknowledgement covers no more than
  the stored position, the events are exactly those of the deliveries the stored position covers, and each
  event is pending and its blob holds its first pushed bytes, so an intake that commits its events and its cursor
  apart fails. The cuts fall between record commits, so the blob's state at the moment the source takes an
  acknowledgement stays outside them.
- Every takeover asserts that the grant raises the stored token and that the task stores the lease, and bounds
  the new expiry by the store's time at the claim, read through the observer, and the lease term. I6's statement
  says each grant raises the token. Decision 6 has a claim commit one put on the task, so every takeover also
  asserts that each other record and its version, and each destination's sends and writes, read just before the
  claim, stand unchanged after it. Every observer read of a task asserts that its two lease fields are both set
  or both empty, decision 3's rule, without saying which a park or a finish leaves.
- In `kill_around_accept_never_duplicates` the clean run's successor finds `Confirmed` and expects decision 8's
  behavior on a confirmed operation: `dispatch` returns `Confirmed` and writes nothing. Every successor repeats
  its request in a third wording and expects the same id, because one action keeps one id in every row. The
  observer reads the operation after each `dispatch` and `reconcile`, and a `dispatch` on an `Unknown` or
  `Confirmed` operation leaves every record and version unchanged, as does a `reconcile` on an operation already
  in the state it returns. A successor's request sends nothing and leaves an operation `Intended` in its wording,
  or, once marked, as it was. The reconcile-first script reconciles before the
  takeover, from a worker that holds no lease, since `reconcile` is unfenced. The destination's send history
  records deliveries, and a lookup on a confirmed retry leaves that history unchanged.
- `stale_fence_refused` has the new holder commit a step, register a wait, request an effect and dispatch it
  with the store's clock past that holder's own expiry and no later claim. Decision 8 says `LeaseLost` comes from
  the store's `Fenced` result alone, so a kernel that refuses a current token on time fails, and an expired
  holder that no claim replaced still commits. The stale lease is also sent through the current holder's kernel
  handle for each fenced verb, so a kernel that judges the fence by the worker's identity fails. Both handles
  call after the takeover has committed, so the case checks refusals made in sequence; a takeover that lands
  between a kernel's token read and its fenced commit stands outside the case.
- The kill-cut checks of `handled_mark_shares_transaction` and `two_workers_kill_one_other_finishes` find a
  step's continuation by its fixture key, the wait's correlation id or the step's destination, whatever task the
  stored row names, and assert that the row names the step's task. A row under another task fails at the cut
  rather than reading as absent. Each cut also reads every stored operation before it judges a step: each stands
  at the destination of an effect step and names that step's task, and each such destination holds at most one,
  so a row stored at another destination, or a second row at one, fails at the cut. At the two-workers cut the
  operation of each handled effect step names the hash of that step's own bytes, so a row that holds another
  step's bytes fails at the cut even where a later commit puts the right hash back.
- In the one-task cases of I2, `kill_around_accept_never_duplicates` and `late_receipt_settles_after_cancel`,
  each read of the operations takes every stored operation and asserts first that each names the case's one task,
  so a row under another task fails where it is read rather than reading as absent. At each kill cut of
  `kill_around_accept_never_duplicates` the first attempt's one operation names the first destination, the case's
  compartment and the hash of the first wording, before any successor runs.
- Every cut of the Dispatched sweep of `late_receipt_settles_after_cancel` is judged before the case picks its
  branch: every stored operation names the task, which holds at most one operation at each of the two requested
  destinations and none elsewhere; an absent or `Intended` first operation has no write; a `Dispatched` or
  `Confirmed` one has at most one write, under its id and in the first wording, and the receipt its state calls
  for; `Unknown` and `Failed` fail; and a second operation is `Intended` with no receipt. Each operation present
  names the case's compartment and the hash of the wording requested at its destination, and a second operation
  stands only beside the first, so an intent stored at the wrong destination or in the wrong wording fails at
  the cut even where a later commit corrects it.
- After the completions' intake and after each settlement and dispatch of the two-workers case, each effect
  step's destination holds exactly the sends of that step's own dispatch, so a verb that delivers another step's
  operation early fails at the verb that sent it.
