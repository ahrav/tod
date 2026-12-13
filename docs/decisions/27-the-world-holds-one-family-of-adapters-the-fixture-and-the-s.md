# The world holds one family of adapters, the fixture and the snapshot builder
Area: Simulation rig

The five entries of ticket 27 stand under "World, slots and roles" (`25-world-slots-and-roles.md`), the
heading of the world and slot unit.

- **One family of adapters.** `World::new(seed, start, fixture)` builds the host handle as the first `worker()`
  value of `InMemoryPorts::new(seed)`, where the engine passes the `ports` sub-seed as `seed`. `World::fill`
  takes one further `worker()` value for each fill, in the engine's order, and nothing else calls `worker()`, so
  a slot's entropy follows the ordinal of its fill. Each fill's worker id is minted from the host handle's
  entropy at the slot's clock reading, so a fill draws nothing from the stream of the worker it builds.
- **The host handle.** No wrapper interposes on it. The rig writes the fixture through it and reads the store,
  the intake, the destination and the store clock through it; the specification calls its reading side the
  observer handle. `World::host` hands it out for these reads and for a test's setup; a push goes through
  `World::push`, which also writes the world's log of pushes, the store clock moves through `World::move_store`
  and a slot fills through `World::fill`.
- **The fixture.** A value: the sources with their staleness bounds, the destinations and the count of finding
  subjects. The world writes, at the store clock's start that its caller passes, a root scope, one scope
  delegated from the root with its own compartment for each source, each source's cursor in its scope, and the
  subjects in the root scope, in commits of at most `TRANSACTION_BOUND` puts. Every scope reads every
  compartment of the fixture and publishes to every destination, so a task's effective authority grants each
  read and each publish. `World::subject(ordinal)` gives each subject back by its ordinal. No other method of
  the world writes a record, so from the first snapshot on the rig writes none.
- **A fill.** A fresh `worker()` value, a fresh worker id, the slot's `Ports` value from `slot_ports` and a
  fresh `Kernel`. The slot's clock is set to the store clock plus the offset the caller passes, which may be
  negative; the engine sets the store clock's start above the largest offset, so a clock behind the store's is a
  valid timestamp. An offset that takes the slot's clock outside the timestamp range panics with that cause,
  at the fill or at the move of the store clock that takes it there, so a slot never runs at another offset than
  its caller gave.
- **Clock moves.** `World::move_store` moves the store clock forward only, through the store's own `set`, and
  then sets each filled slot's clock to the store clock plus its offset, so a slot keeps its offset through
  every move.
- **The snapshot.** `World::snapshot` scans every record kind through the host handle and reads, for each
  source, the pushed delivery keys from the world's own log of `World::push`, and for each destination its
  `writes` and `sends`. It reads these for the sources and the destinations of the fixture and for each further
  one that a slot's call reached at an adapter, which together are the world's names, and for every source that
  a stored cursor names. The source logs stand over the union of the world's source names and the source of each
  `SourceCursor` in the record scan, and each log's stored length comes from the scanned cursor, or is zero
  where the store holds no cursor under the name. So I1.a reads every source the world holds a name of and every
  source a stored cursor names: a commit that puts a cursor under a new source name brings that source's log
  into the snapshot that the engine takes inside its `after` for that commit, with no intake call on the source.
  Every fill's wrappers call the run's engine through the world's `Watch`, whose `after` adds the source of an
  intake call or the destination of a destination call to the world's names, releases their lock and then hands
  the call to the engine. So an acknowledgement of a source outside the fixture and a write or a send at a
  destination outside the fixture stand in the snapshot, where I1.b and I2.i read them, also in a snapshot that
  the engine takes inside its `after` for that call. A call that the rig fails or crashes ahead of the adapter
  adds no name, and a name stays through every refill. The fixture alone gives the pump its sources and a plan
  its destinations; a source that a call or a stored cursor adds enters neither. The host handle passes no
  wrapper, so the snapshot reads a name that only the host handle touched where the fixture declares it or a
  stored cursor names it. The intake's control `acked` and the cursor only give positions, which the snapshot
  resolves to lengths: a position of the in-memory intake is the ordinal of its push, so the stored length is
  the ordinal of the cursor's position and the acknowledged length the ordinal of `acked`. A position past the
  last push keeps its ordinal, as the core's `SourceLog` states, so I1.a and I1.b see a cursor or an
  acknowledgement that runs past the pushes; a count of `delivered_through` would cap both at the pushes and
  hide that. Each ordinal converts to `usize` through a checked conversion: on a target whose `usize` holds
  every `u64` it converts exactly, and on a 32-bit target the rig builds and the snapshot panics with "a push
  ordinal fits in usize" at an ordinal past `u32::MAX`, so a wide ordinal ends the case and no check reads a
  narrowed one.
- **Shared by reference.** Every method of the world takes `&self`, and the world guards its log of pushes, its
  names and its slots' clocks with locks that `ports::hold` takes and releases inside one method, so the engine
  and each role step on the stack share one `Arc<World>`.
