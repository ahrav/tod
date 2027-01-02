# Reserve a separate position range for each creation time
Area: Intake spool

This replaces the caller-side append-count condition and exhaustion rule in "Positions start from a base". For each source,
the spool issues positions from `B + 1` through `min(B + 2^20, i64::MAX)`, inclusive. An acknowledgement
does not refill this range. When the range is full, `append` returns `Refused` without accepting the delivery.
With the next millisecond's base at `B + 2^20`, even a cursor at the old ceiling reads the first new delivery.
Without this bound a later spool could issue the retained cursor itself; the kernel would then acknowledge
the new delivery without creating its event. Successful appends use the existing update and do not read a clock.
An exhausted source stops accepting arrivals, even after a prune. Resume production on a replacement spool after draining the old one.

Before rollover, stop the old producers and drain every source. Existing layout-1 spools can contain positions
issued beyond the ceiling. Keep those deliveries readable and acknowledgeable; use a replacement timestamp
whose base is at least the greatest position already issued by any source. This also applies to retained
record-store cursors when restoring from backups. If no such timestamp fits, restore the three stores together.
