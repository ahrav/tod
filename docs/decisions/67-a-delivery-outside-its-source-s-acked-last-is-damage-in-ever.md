# A delivery outside its source's `(acked, last]` is damage in every call
Area: Intake spool

This replaces the sentences on `append`'s update and its lost-row lookup in "Check the source's base before
advancing it" and "A stored source row stands above its base and at or below its ceiling". The statement that
reads a source's row also seeks the `(source, position)` index for a delivery at or below the stored `acked`
and for one past the stored `last`, and for a source with no row, for any delivery; any such delivery is
damage, so each of the five calls answers `Unavailable`, closes the handle and writes nothing. `append` runs
that read inside its immediate transaction, refuses a full range with `EXHAUSTED` only for a row that passes
it, and then writes `last + 1`; the position it issues therefore holds no delivery, and a counter that fell
below a surviving delivery never issues a position twice. A raised `acked` beside an unacknowledged delivery
no longer lets `read` start past it and `ack` delete it unread. `read` reads only its window, since the row's
read already answers a delivery past `last`. A counter that fell or rose with no delivery left beside it shows
no evidence, and the spool serves it as stored.
