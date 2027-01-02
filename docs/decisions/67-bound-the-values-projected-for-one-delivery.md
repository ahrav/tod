# Bound the values projected for one delivery
Area: Intake spool

This replaces the read-bound claim in "The engine loads no stored row past 4,194,304 bytes". SQLite can
read individual overflow columns below the connection limit even when their sum exceeds it. The read checks
the aggregate size in its existing ordered query before returning the values to Rust. The bound covers the
delivery values, not SQLite's on-disk record headers, its page cache, or the sum of several deliveries in a batch.
The `rusqlite` `functions` feature adds no dependency. A connection-local scalar accepts six lengths and the
remaining byte budget, so SQLite can reject an oversized row before projecting its values.
