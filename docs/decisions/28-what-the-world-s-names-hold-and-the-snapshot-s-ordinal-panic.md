# What the world's names hold and the snapshot's ordinal panic
Area: Simulation rig

This sharpens the snapshot's entry of `27-the-world-holds-one-family-of-adapters-the-fixture-and-the-s.md`, from
the fifth round of pull request 115's review; the rule stays.

- **What `Names` holds.** Beside the sources that the record scan's cursors name, the world's names hold the
  fixture's sources and destinations and each source or destination of a slot's call. The world's `Watch` adds a
  call's name once the adapter returned, ahead of the engine's `after`, so the snapshot that the engine takes
  inside its `after` for that call reads it; a call that the rig fails or crashes ahead of its adapter adds no
  name.
- **What each clause reads there.** I1.b reads a source's acknowledgement (the intake's `acked`), I2.i a
  destination's held writes, and I2.m and the step rule `i6_c` a destination's sends.
- **The ordinal panic.** Where a cursor's position or the intake's `acked` does not fit in `usize`, the snapshot
  panics with "the push ordinal N of source S does not fit in usize", naming the source and the ordinal, in
  place of the earlier text "a push ordinal fits in usize".
