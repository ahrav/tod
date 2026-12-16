# The host's clock and entropy stand in one adapter crate
Area: Service

The host's clock and entropy are one crate, `crates/tod-host-os`, of layer `adapter`, `publish = false`, with
`tod-core` as its one dependency and `#![forbid(unsafe_code)]`. `OsClock` reads a time source once for each
reading, outside its lock, and folds the reading into the greatest one seen so far under the lock, which it
answers; successive readings of one value never decrease whatever the system's time does. Overlapping calls can
each read the source before either folds its reading in. The guarantee holds for one value's life: a new value
carries no reading of another, so the times of two starts over one root order nothing. `OsClock::system` reads the
system's time in milliseconds since the Unix epoch. `OsEntropy` reads each draw as 16 bytes of its device, never
padded or seeded, and panics with one fixed message, after it releases the device's lock, where the device
cannot fill a draw; `OsEntropy::system` opens
`/dev/urandom` for reading once and holds the descriptor. Both take their source as a constructor's argument, so a
case steps the time back and plays a short read. The crate's test file runs the core's two suites as
`conformance::clock::<case>` and `conformance::entropy::<case>`.

At this pull request's head no crate depends on the crate. The service's wiring of the stacked second pull request
of issue 216 is its one user: it reads the host's clock and entropy for the worker's ids and the scope's id.
`system_millis` makes the conversion of the record store's `tod_store_sqlite::system_clock`, which stays in its
crate, since the crate depends on `tod-core` alone. The four operator commands keep the four in-memory ports of
`71-the-binary-wires-four-in-memory-ports-beside-the-two-stores.md`, since they still claim nothing and mint no id;
that file stands as it is.
