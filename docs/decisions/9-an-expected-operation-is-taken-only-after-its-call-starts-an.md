# An expected operation is taken only after its call starts, and an Intended one holds no send
Area: Invariant tests

This entry extends "Operations are compared whole at every observation point" with two rules.

- The first sight of a row by its task and destination counts only once the call that may create it has
  started. A case marks each declared operation with `Fixture::starts` immediately before the `request_effect`
  or the effect-bearing `commit_step` that may create it, so at a kill cut the row of the call that was cut may
  stand or be absent. Before that mark a row of that task and destination matches no expected operation and
  fails at the read that sees it. A kernel that stores a later request's row ahead of that request (for
  `distinct_actions_keep_distinct_ids`, the first finding's intent at the second destination stored with its
  intent at the first) is rejected at the read right after the request that stored it. `requested` and
  `stepped` fail where a case forgets the mark. `starts` judges the stored operations before it sets the mark,
  and each judged read clears the mark of an expected operation whose id is still unknown and whose row is
  absent, so a row that an earlier verb or another event's replayed step stores ahead of the call fails at the
  next read, and a retried call is marked again by its own `starts`.
- Where the script fixes an operation as `Intended`, its destination records no send and holds no write under
  its id. Only `dispatch` sends, and it commits the `Dispatched` mark before any destination call, so an
  `Intended` row beside a send under its id shows a delivery ahead of the mark, which a later `dispatch` that
  confirms by lookup would hide. The check reads the destination's send history as well as its writes,
  because a dropped request leaves a send with no write. It reads only the operation's own id, so another
  operation dispatched at the same destination passes. `stands` and the judge of every read share this check
  and the receipt check in `Fixture::holds_receipt_of`.
