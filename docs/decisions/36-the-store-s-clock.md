# The store's clock
Area: SQLite record store

`now` returns the greatest of three values: the host's clock, the handle's last reading, and the
`clock_mark` of the `meta` row, which `now` reads with one statement. Readings on one handle are
nondecreasing whatever the host clock returns, and a mark that another process wrote raises every later
reading. Across handles and restarts, a reading is at least the mark it reads, and, with marks that only rise
(the commit unit's update), at least each mark committed before the call; until the
unit that adds commits raises the mark at each commit, the mark stays 0, so a second handle or a restarted
process can read an earlier time than the first handle read. A host reading ahead of true time holds the
handle's readings there until the host passes it. `now` returns `Unavailable` when the mark cannot be read
or is negative, and leaves its last reading as it was. `now` calls the host clock before it takes the
handle's lock, so the clock function runs outside the lock and may take its time. Every constructor takes
the host clock as an `Arc<dyn Fn() -> Timestamp + Send + Sync>`, a plain function value, and the crate
exports `system_clock`, the function the wiring passes. Raising the mark inside each commit belongs to the
unit that adds commits.
