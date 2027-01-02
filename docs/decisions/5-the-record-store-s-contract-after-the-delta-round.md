# The record store's contract after the delta round
Area: Ports

This entry replaces two sentences of "The record store's contract after review" and adds to the suite's
entries, because the delta review of the record store found the first overstated what a read proves and the
second let a persistent store expose a commit before it was durable.

It replaces "A read after an `Unavailable` that shows the puts proves they applied". A read after an
`Unavailable` shows the current state and not which attempt wrote it: another handle can write the same rows,
and separate reads share no snapshot. A read that lacks the puts still does not prove they never land. A caller
that needs to know whether its own attempt applied relies on an adapter's guarantee or on a record unique to the
attempt that the same commit writes, and otherwise reconciles through stable ids and guards.

It replaces "A store that outlives its process returns `Ok(())` only once the whole commit survives a restart of
that store". Such a store makes a commit visible to any read or later commit judgment, and returns `Ok(())` for
it, only once the whole commit, its records and their versions, survives a restart of that store. A reply lost
after that point leaves the commit durable and the caller with `Unavailable`. The ticket of the first persistent
adapter adds one more test to the three the earlier entry names: it drops the writer's reply, lets a peer read the
batch, stops the store abruptly and reopens it from its persistent state alone to find the whole batch at its
versions. The suite still checks no durability.

The suite compares each reading of `now` it takes, the one its keys are minted from included, with the reading
before it, across both passes, so a clock that goes back between the mint and the first pass or between the two
passes fails it. It runs on every store clock: on a store whose clock reads past 2^48 - 1 ms, the last
millisecond an id holds, its ids carry that millisecond and its records keep the store's reading. The core's unit
cases run the suite at 2^48 - 1 ms, 2^48 ms and `u64::MAX`, and on a scripted clock that goes back once at the
mint's reading and once at the second pass's opening.
