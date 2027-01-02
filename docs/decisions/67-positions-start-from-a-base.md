# Positions start from a base
Area: Intake spool

This entry replaces the sentence "Adapters number deliveries from 1" of "Position zero is reserved for the
start cursor"; the rest of that entry stands, its rule that an adapter decodes a stored cursor of 0 as `START`
among it, and the core's comment on `Position` now says that an adapter numbers its deliveries upward from a
first position of its own choosing above 0. The spool's base B is the creation
time `now` in milliseconds times 2^20, and the k-th append of a source takes B + k; each source counts alone,
and its count lives in its `source` row, which an acknowledgement never deletes. A source with no row reads in
every call as `last = acked = B`. `create` refuses a `now` of 0 or of 2^43 milliseconds or more, so B stays
below 2^63 and fits the engine's signed integer; a position above 2^63 - 1 in a call is `Refused`, a read's
`max` above it is clamped, and an append to a source whose `last` is 2^63 - 1 is `Refused`. A spool created d
milliseconds later than an earlier one stands past every position the earlier one gave a source that took at
most d times 2^20 appends, so a cursor the earlier spool left reads every delivery of the later one. A source
that took more appends than that, and a spool created with an earlier or equal `now` beside such a cursor, are
the caller's error: the later spool's reads are `Refused` while its `last` stands below the cursor, and once its
`last` reaches the cursor its reads succeed from the cursor on, so the kernel's next acknowledgement prunes the
deliveries at or below the cursor unread. Nothing in the spool detects that case, since a cursor carries no
spool identity.
