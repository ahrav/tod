# The wiring is three types
Area: Ports

The wiring stands in `crates/tod-core/src/ports/wiring.rs`, named as `tod_core::ports::wiring`, and the kernel's
handle in `tod-kernel`; `ports/mod.rs` gains the line `pub mod wiring;` in its alphabetical place and stays a list
of modules, so the wiring is named by its path and no port file changes.

- `Ports` is a plain struct with one public `Arc<dyn Trait>` field for each of the six called ports, named by the
  port key (`record_store`, `blob_store`, `clock`, `entropy`, `intake`, `destination`). It derives `Clone` and is
  not `#[non_exhaustive]`, so a crate outside the core, such as the simulation rig, builds a `Ports` value from
  six trait objects of its own, each wrapping an adapter. A provisional port takes a field when a verb first
  calls it.
- `InMemoryPorts::new(seed)` builds the six in-memory adapters of a first worker over one fresh store: a
  store, a blob store, an intake and a destination that its workers share, and the worker's own clock, reading
  0, and the entropy stream of `seed`. `worker()` builds a further worker over the same rows, store clock, blob
  store, intake and destination, with a further store handle (`InMemoryRecordStore::worker`, so its own commit
  counter and kill control), a clock of its own reading 0 and an entropy stream of its own. `ports()` hands out
  the worker's `Ports`, and `record_store()`, `clock()`, `intake()` and `destination()` give the concrete
  adapters with their controls. The store clock moves by the store's `advance` and `set`, each worker's clock by
  its own, so a test moves the store's clock apart from every worker's clock.
- `Kernel { ports, worker }`, built by `Kernel::new(ports, worker)`, holds the ports of one worker and its
  `WorkerId` and nothing else, so a handle has no place to keep a grant, a lease or a cursor between calls: each
  verb reads authority from the store inside the call (I4, I6). Each worker has its own store handle, clock and
  entropy stream; the record rows, the store clock, the blob store, the intake and the destination, with their
  fault controls, are shared across the family.

A worker's entropy stream is a function of the seed and the ordinal of its `worker()` call: the `n`-th call on
any value built from one `new` (the first worker is ordinal 0) seeds SplitMix64 with `seed + n * S` modulo
2^64, where `S` is SplitMix64's increment `g` times 2^32. The `j`-th state of stream `n` is then
`seed + g * (n * 2^32 + j)`; `g` is odd, so multiplying by it is a bijection modulo 2^64, and two streams never
share an output state while each takes at most 2^32 steps (2^31 draws) and the ordinal stays below 2^32, that
is while fewer than 2^32 calls of `worker()` have been made on the family, dropped workers counted. Both bounds
are checked, each with checked arithmetic on a count held beside the state it guards. A worker's stream counts
its draws beside its SplitMix64 state, and the draw past the 2^31-th panics with a message that names the bound,
since it would repeat the next worker's first draw. The family's shared ordinal counter refuses to pass
2^32 - 1, and the 2^32-th call of `worker()` panics with a message that names the bound, since ordinal 2^32
would reuse the family's seed. These are in-memory fixtures for tests and the simulation, and neither
`Entropy::next_u128` nor `worker()` has an error to return, so each bound stops the caller at the call that
passes it. SplitMix64's output is a bijection of its state, and a minted id keeps the low 80 bits of a draw,
the draw's second output whole among them, so two workers that mint in one millisecond mint different ids, for
certain. The wiring names the increment as `SPLIT_MIX_INCREMENT`, a copy of the one `InMemoryEntropy` adds, and a
unit test ties the two: a seed two increments ahead gives the second draw of the first seed. A second test pins
the seed formula with the stride written out, for seeds 7 and `u64::MAX`, a worker's worker among them. The
ordinals are counted on the shared family, so one seed and one order of `worker()` calls give every worker the
same stream of draws; the same ids also need the same clock reading at each mint and the same order of draws,
so a driver that replays ids makes its `worker()` calls from one thread in one order.
