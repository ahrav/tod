# A worker's clock and its entropy are counters the test drives
Area: Ports

`Clock` (`crates/tod-core/src/ports/clock.rs`) has `now() -> Timestamp` and `Entropy`
(`crates/tod-core/src/ports/entropy.rs`) has `next_u128() -> u128`; together they give a minted id its time
prefix and its draw. `InMemoryClock::new(start)` holds one reading that changes only by `advance(millis)`, which
saturates at the largest timestamp, and by `set(at)`, which moves the reading only forward: a value earlier than
the current reading changes nothing. The suite's rule that two readings do not go back binds the in-memory clock
too, so a test that wants a worker's clock behind the store's sets the store's clock forward instead.

`InMemoryEntropy::new(seed)` is SplitMix64 written in the core: about ten lines, with published outputs to pin
it, and a stream fixed by its 64-bit seed, so a seed replays every id a run mints. A draw is two outputs, the
first as the high 64 bits. It serves tests and the simulation and is not a cryptographic generator. The entropy
suite, `conformance(entropy, same_seed)`, by the lead's ruling of 2026-12-09 on decision 5, takes the adapter
under test and, as an option, a second adapter built from the same seed. "One seed gives one sequence" is a rule
of a seeded adapter: with the second adapter the suite asserts that both give one sequence of 64 draws, and with
`None` it leaves that rule out, so an adapter that draws from the operating system runs the same suite. The rule
that 64 draws of one stream are pairwise distinct holds for every adapter. The core's case passes the second
adapter for seeds 0, 1, 63 and `u64::MAX` and runs each once with `None`; it also pins the published outputs
for seed 0, shows two seeds giving two sequences, and shows seeds that differ only in bit 32, 48 or 63 giving
different sequences.
