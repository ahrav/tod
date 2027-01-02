# Position zero is reserved for the start cursor
Area: Records

This replaces the position rule in "Small values: time, money, counters and positions". A first delivery at 0
compares equal to `START`, so a read after `START` skips it. `Position::new(0)` returns `None`. Adapters number
deliveries from 1 and decode a stored cursor of 0 as `START`.
