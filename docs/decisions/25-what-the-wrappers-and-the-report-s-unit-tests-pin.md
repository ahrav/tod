# What the wrappers' and the report's unit tests pin
Area: Simulation rig

A probe planted small defects in the wrappers, the report and the draw, one at a time, and the unit tests were
strengthened until they saw each defect that lies inside this unit's claims. Five readings came out of it:

- The unit tests arm `kill_after` and `fail_next_reads` on the in-memory adapters as tripwires: an armed kill
  shows that a commit reaches the store once, and an armed read failure shows that a source read stopped at the
  wrapper. The rig's own code calls neither.
- The same checks apply to failed and passing reports of the requested case and seed. Only oracle-off runs at
  seeds 0 to 63 earn witness credit. At the selected comparison seed, even outside that range, the sweep compares
  both modes' digests and witness counters and checks the oracle-on premises.
- `slot_ports` takes no worker of the adapters' family and draws nothing from its entropy, so building a slot's
  ports shifts no later worker's stream.
- `seed::below` panics at a bound of 0: a decision with no candidate is a defect of the rig.
- The tests judge that a wrapper returns an adapter's error where the in-memory adapter can produce one: a
  source read, a `deliver` and a commit. The in-memory store reads, blob calls, `ack` and `lookup` return no
  error, so no test shows a wrapper forwarding one from them.
