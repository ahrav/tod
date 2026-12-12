# Check the source's base before advancing it
Area: Intake spool

This replaces the check after increment in "A source row that breaks the layout's rule is damage in every call".
The range check also enforces the spool's base: `B <= acked <= last`. The producer checks the original
row under its write lock. If the update does not advance the position, an indexed lookup distinguishes
a damaged row (`Unavailable`, handle closed) from an exhausted range (`Refused`, handle still usable).
This replaces checking only the returned, incremented row: even a saturated row can be damaged.
