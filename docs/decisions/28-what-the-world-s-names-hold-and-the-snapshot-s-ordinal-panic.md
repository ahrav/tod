# What the world's names hold and the snapshot's ordinal panic
Area: Simulation rig

This sharpens the snapshot's entry of `27-the-world-holds-one-family-of-adapters-the-fixture-and-the-s.md`, from
the fifth round of pull request 115's review; the rule stays.

- **What `Names` holds.** Beside the sources that the record scan's cursors name, the world's names hold the
  fixture's sources and destinations, the source of each slot's intake `read` or `ack`, and the destination of
  each slot's `deliver` or `lookup`. The world's `Watch` adds a call's name once the adapter returned, whatever
  it answered, ahead of the engine's `after`, so every snapshot taken from then on reads it, a snapshot taken
  inside that `after` included. The engine takes a snapshot inside `after` only for a change with the oracle on;
  a read or a lookup alone takes none. A dropped request or a lost answer that reached the adapter adds its
  destination. A call that the rig fails or crashes ahead of its adapter adds no name, and a record store call,
  such as a read of a cursor's key, adds none. A stored cursor brings its source into the snapshot with no
  intake call.
- **Some clauses that read there.** The list names some readers and is partial. I1.b reads a source's
  acknowledgement (the intake's `acked`). I2.i reads a destination's held writes. I2.m reads an `Unknown`
  operation's held write at its destination and, where none is held, the operation's send there. The step rule
  `i6_c` reads, in the earlier snapshot and at the operation's own destination, the send of the operation's id,
  and the held write of the operation: for a `Confirmed` answer its receipt is the stored one, for a `Failed`
  answer no write is held, and an `Unknown` answer takes either. These are requirements on the destination's
  evidence; the rule reads other parts of the two snapshots beside them.
- **The ordinal panic.** Where a cursor's position or the intake's `acked` does not fit in `usize`, the snapshot
  panics with "the push ordinal N of source S does not fit in usize", naming the source and the ordinal, in
  place of the earlier text "a push ordinal fits in usize".
