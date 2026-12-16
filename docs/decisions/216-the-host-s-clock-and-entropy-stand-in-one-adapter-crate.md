# The host's clock and entropy stand in one adapter crate
Area: Service

The host's clock and entropy are one crate, `crates/tod-host-os`, of layer `adapter`, `publish = false`, with
`tod-core` as its one dependency and `#![forbid(unsafe_code)]`. `OsClock` reads a time source and answers the
greatest reading the source has given, so its readings never decrease whatever the system's time does;
`OsClock::system` reads the system's time in milliseconds since the Unix epoch. `OsEntropy` reads each draw as 16
bytes of its device, never padded or seeded, and panics with one fixed message where the device cannot fill a
draw; `OsEntropy::system` opens `/dev/urandom` for reading once and holds the descriptor. Both take their source
as a constructor's argument, so a case steps the time back and plays a short read. The crate's test file runs the
core's two suites as `conformance::clock::<case>` and `conformance::entropy::<case>`.

The service's wiring is the crate's one user: it reads the host's clock and entropy for the worker's ids and the scope's id. The four
operator commands keep the four in-memory ports of
`71-the-binary-wires-four-in-memory-ports-beside-the-two-stores.md`, since they still claim nothing and mint no
id; that file stands as it is.
