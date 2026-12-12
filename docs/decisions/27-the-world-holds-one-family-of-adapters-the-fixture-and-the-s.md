# The world holds one family of adapters, the fixture and the snapshot builder
Area: Simulation rig

This entry and the next four stand under "World, slots and roles" (`25-world-slots-and-roles.md`), the
heading of the world and slot unit.

- **One family of adapters.** `World::new(seed, start, fixture)` builds the host handle as the first `worker()`
  value of `InMemoryPorts::new(seed)`, where the engine passes the `ports` sub-seed as `seed`. `World::fill`
  takes one further `worker()` value for each fill, in the engine's order, and nothing else calls `worker()`, so
  a slot's entropy follows the ordinal of its fill. Each fill's worker id is minted from the host handle's
  entropy at the slot's clock reading, so a fill draws nothing from the stream of the worker it builds.
- **The host handle.** No wrapper interposes on it. The rig writes the fixture through it and reads the store,
  the intake, the destination and the store clock through it; the specification calls its reading side the
  observer handle.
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
  valid timestamp.
- **Clock moves.** `World::move_store` moves the store clock forward only, through the store's own `set`, and
  then sets each filled slot's clock to the store clock plus its offset, so a slot keeps its offset through
  every move.
- **The snapshot.** `World::snapshot` scans every record kind through the host handle and reads, for each
  source of the fixture, the pushed delivery keys from the world's own log of `World::push`, and for each
  destination its `writes` and `sends`. The intake's controls only resolve positions to lengths: the stored
  length is the count of `delivered_through` the cursor's stored position, the acknowledged length the count of
  `delivered_through` the position `acked` returns.
- **Shared by reference.** Every method of the world takes `&self`, and the world guards its log of pushes and
  its slots' clocks with locks that `ports::hold` takes and releases inside one method, so the engine and each
  role step on the stack share one `Arc<World>`.
