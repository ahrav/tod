# The in-memory fixture route only raises, under a test feature
Area: Ports

This adds to `71-pause-reserves-versions-within-the-store-limit.md`, which names the fixture route of the
in-memory store and has every store state its range.

`InMemoryRecordStore::set_version` raises a row's version and never lowers it: a version at or above the row's
is stored and answers `true`, and a lower version or an absent key answers `false` and writes nothing. A
lowered version could let a put land that was guarded on an older read; after a raise that put conflicts. The
lead ruled so behind a split decision panel on finding C2 of the ticket's second delta round.

The route compiles under the feature `fixtures` of `tod-core` alone, which is off by default and which tests
alone enable. The decision panel ruled so on finding C1 of the third delta round, two seats of three: in every
build the route let any handle raise a live row to the largest version outside a commit, which leaves a paused
scope no version for its resume. `tod-core`, `tod-kernel` and `tod` enable the feature under
`[dev-dependencies]`, where Cargo gives it to a package's bench targets as to its tests. The library and the
binary build without the route, and no bench calls it.

`RecordStore::max_version` of an adapter is its exact maximum version. `conformance_max_version` holds an
adapter to that bound: the put that stores the bound lands and the put past it conflicts. A wrapper that
states a smaller bound than the store it wraps stands outside that check.
