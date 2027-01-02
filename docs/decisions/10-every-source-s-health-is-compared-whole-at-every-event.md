# Every source's health is compared whole at every event
Area: Invariant tests

This entry replaces the bullet "The failure's time" of "Other sources, the placed source and the failure's time".
Its checks stay: `nightly` and `weekly` fail strictly after the fixture source's good read, and the fixture source
reads `Unreadable` with its own failure's time while a sibling holds a newer good check. Its schedule changes: that
bullet put `nightly`'s empty good read at the store time of the fixture source's good read and both other sources'
failures at one millisecond. The shared check time let a kernel that copies the compartment's newest good check
into a failing cursor, or reports a sibling's check time, pass; and no `Stale` reading stood while a sibling held a
newer good check. The two health cases, `i5::quiet_vs_broken_intake` and `i5::unreadable_source_is_named`, now take
one rule in place of one more read at one time.

- **A model for each source.** `Sources` keeps a `Known` entry for each source of the case: the store time of
  its cursor's creation, of its last good check and of its last failure with the failure's kind, its staleness
  bound, its stored position and the store time of each of its pending events. `Sources::peer`,
  `Sources::intake` and `Sources::refused` change the entries of the source they address and of no other.
- **Every source read whole, at every event.** Every intake call, refused read and move of the store's clock in
  the two cases goes through `Sources::intake`, `Sources::refused` or `Sources::clock` (registration through
  `Sources::peer`), and each ends in `Sources::every_source_reads`. That helper reads the health of every source
  through the host's handle and a second worker's, and compares each answer whole, through `health_reads`, with
  the answer the source's own entries give: the state, the position, the check time, the failure's time and
  kind, the pending count and the oldest pending time. Both handles read one answer. A kernel that takes one of
  these from another source of the compartment fails at the first event where the two sources differ in it.
- **Every event at a store time of its own.** No two good checks or failures of different sources in one
  compartment share a millisecond, and `Sources` asserts it at each one. The unreadable case's step draw
  reserves five milliseconds before its first run: `nightly`'s good read one millisecond after the fixture
  source's last failure and one step before the fixture source's good read, then the failures of `nightly` and
  `weekly` and their good reads, one millisecond each.
- **The state the contract leaves open is never observed.** The specification's decision 8 says: "The reference
  kernel also counts a failed attempt as a sign of life, so a long outage reads `Unreadable`; that choice is
  package 8's to fix, and no sealed case observes it." This file's entry "The verbs' types are plain values in
  `tod_core::verbs`" records the same point. So no health reading is taken of a source that stands more than
  its bound past its last good check, or past its creation before any check, while it holds a stored failure;
  `Known::answer` asserts this before each reading, so a later change of the script cannot walk into that state
  unseen. `nightly` and `weekly` each make a good read after their failures, at a millisecond of its own and
  inside its bound, before the store's clock moves to the fixture source's bound.
- **`Stale` beside a newer sibling.** With `nightly` and `weekly` recovered, the fixture source reads `Stale`
  one millisecond past its own bound while `nightly` holds a newer good check and reads `Busy`, so a kernel that
  judges staleness from the compartment's newest check fails.
