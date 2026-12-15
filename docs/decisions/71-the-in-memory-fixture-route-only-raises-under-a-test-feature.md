# The in-memory fixture route only raises, under a test feature
Area: Ports

This adds to `71-pause-reserves-versions-within-the-store-limit.md`, which names the fixture route of the
in-memory store and has every store state its range.

`InMemoryRecordStore::set_version` raises a row's version and never lowers it: a version at or above the row's
is stored and answers `true`, and a lower version or an absent key answers `false` and writes nothing. A
lowered version could let a put land that was guarded on an older read; after a raise that put conflicts. The
lead ruled so behind a split decision panel on finding C2 of the ticket's second delta round.

The route compiles under the feature `fixtures` of `tod-core`, which is off by default. The decision panel
ruled so on finding C1 of the third delta round, two seats of three: in every build the route let any handle
raise a live row to the largest version outside a commit, which leaves a paused scope no version for its
resume. The workspace requests the feature only through `[dev-dependencies]`, in the manifests of `tod-core`,
`tod-kernel` and `tod`. A build that compiles no test or bench target and selects the feature by no flag
leaves the method out of the library and the binary. An invocation that builds a test or bench target of one
of the three, or passes `--all-features`, builds one `tod-core` with the route for every target of that run.
No code outside the tests calls it.

`RecordStore::max_version` of an adapter is its exact maximum version. `conformance_max_version` holds an
adapter to that bound: the put that stores the bound lands and the put past it conflicts. A wrapper that
states a smaller bound than the store it wraps stands outside that check.
