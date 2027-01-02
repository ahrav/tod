# The oracle stays neutral where the contract is open
Area: Invariant tests

- `i5_e` reads the last good check, or the cursor's creation before any check, and never the time of a stored
  failure. Within `stale_after_ms` of it the one allowed state is `Unreadable` where a failure is stored, else
  `Busy` where the source has a `Pending` event, else `Quiet`. Past it `Stale` is allowed where no failure is
  stored, and `Stale` or `Unreadable` where one is: the kernel's choice, which the oracle does not judge. A wrong
  answer is I5.f where a failure is stored within the bound, and I5.e everywhere else. A source with no cursor
  allows no state. The caller judges a probe only where no commit applied and the store's time did not move
  inside the call.
- `i3_a` says nothing of a completion whose wait is already settled: one that lost to an earlier settlement may
  stay `Pending`.
- `i6_c` exempts a difference that changes exactly one record, an operation that the snapshot before holds as
  `Dispatched` or `Unknown` with no receipt and that the later one stores in another state. That commit
  records what the
  destination answered and carries no fence, as decided for the reference kernel, so the exemption lifts both
  the token and the cancel half. The exempt operation belongs to the lease's task: an outcome put on another
  task's operation is judged like any other difference. What the destination answered is an outcome, so the
  exempt commit moves the operation to `Confirmed`, `Failed` or `Unknown`, holds a receipt exactly where it
  moves to `Confirmed`, and changes no field but the state and the receipt: the
  reference kernel's outcome commit does exactly that, and a single-record commit that marks a send, rewrites
  the payload's hash, puts a `Confirmed` outcome with no receipt or a `Failed` or `Unknown` one with a receipt,
  answers an operation that already held a receipt, or puts the record again unchanged is judged like any
  other. Before the exemption is granted, the earlier snapshot's log of the operation's own destination holds a
  send of the operation's id, and for a `Confirmed` put a held write of that id with the put's receipt, as the
  lead ruled on the fourth round's C7. For a `Failed` put the log holds no write of that id: a refusal leaves
  nothing written, so a held write contradicts it (the delta round on pull request 92's head `21e7f7f`, C1). An
  `Unknown` put stays exempt beside a held write, since a lost response leaves the write held. A put that this
  evidence contradicts, such as a `Failed` put with no send or beside a held write, or a `Confirmed` put whose
  receipt differs from the held write's, is judged like any other difference. The
  snapshots and the lease are the exemption's inputs (decision 7); the logs are cumulative, so the send and the
  write may come from any earlier call, and the evidence shows a possible outcome without naming the send that
  answered.
- `i6_h` judges the commit in which a task enters `Cancelled`, and no change of the holder or the expiry, so a
  finish that clears the holder and keeps the token passes.
- No rule reads what the first `dispatch` that meets an unknown outcome returns, the order of `dispatch`'s
  refusals, or the result of a claim by the current holder or at the exact instant of expiry.
