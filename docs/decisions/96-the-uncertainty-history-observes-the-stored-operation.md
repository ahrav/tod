# The uncertainty history observes the stored operation
Area: Formal evidence

`outcome` constructs the next operation map once. It assigns that map to the store and reads its row for
`outcomeObserved`. Reading the requested target instead could record `Unknown` when a faulty put actually
stored `Failed`. A dropped request leaves no destination write, so `noFalseFailure` alone cannot detect it.

On the same finite instance, under the assumptions and limits above, TLC again reported
`exhaustive-within-bounds` for `i2`, `i3` and `i6`: 28670429 states generated, 5690695 distinct states,
0 left on the queue, depth 34, status 0. Its fingerprint estimates were `7.1E-6` (optimistic) and `2.7E-6`
(actual fingerprints). The check printed `[ok] No violation found (16713ms).` All 52 directed runs passed;
all 16 negated witnesses and all 16 owed mutant runs produced the expected invariant violation. A separate
wrong-write control stored `Failed` on the dropped send with w2 dead: the history then contained `Failed`
and `unknownIfUnestablished` was false. The model with its header holds 387 lines and the tests hold 150.
