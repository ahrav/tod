# A stored source row stands above its base and at or below its ceiling
Area: Intake spool

This replaces the paragraph on layout-1 spools with positions past the ceiling in "Reserve a separate position
range for each creation time", and extends "Check the source's base before advancing it". No released spool
predates the ceiling, so a stored row keeps `B <= acked <= last` and `B < last <= min(B + 2^20, 2^63 - 1)`, and
each of the five calls answers a row outside that rule as damage. A crate-written row never holds `last = B`:
the first append writes `(B + 1, B)`. `append`'s update also requires both stored counters to be integers,
so a row the guard skips reaches the range check, which answers damage before exhaustion. Where the update
inserts a new row, `append` looks for a stored delivery of that source in the same write transaction: one
standing shows a lost row, and the append answers damage and writes nothing. A lost row whose deliveries were
all pruned leaves no evidence, and an append then starts the source at B + 1 again. With every position at or
below its spool's ceiling, a later spool's base stands at or above every position an earlier spool issued and
every cursor a kernel kept from it, and its first delivery past each, so `create`'s later `now` is the whole
replacement rule. `last`, `acked`, `read` and `ack` also answer damage for a source with no row and a stored
delivery.
