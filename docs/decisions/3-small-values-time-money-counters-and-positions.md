# Small values: time, money, counters and positions
Area: Records

The small value types hold a private number and are ordered where a later ticket compares them: `Timestamp`
(milliseconds since the epoch), `Cost` (billionths of a dollar), `Budget` (a cap in `Cost`), the three counters
`FencingToken` (from 0), `GoalVersion` (from 1) and `SchemaVersion` (from 1), and
`Position` (opaque to the kernel). The counters share one definition: `INITIAL` is the first value, `new`
refuses a value below it, and `successor` returns `None` at the largest value instead of wrapping, so a
successor is always greater. `FencingToken::new` therefore accepts every value; the shared `Option` keeps one
definition for the three. The type keeps no history: a stored counter rises because the writers that the
specification names (claim and cancel for the token, revocation for the goal version) store the successor
under the version they read. The original position rule used 0 for `Position::START` and let the adapter
construct a delivery position from any `u64`, including 0.
