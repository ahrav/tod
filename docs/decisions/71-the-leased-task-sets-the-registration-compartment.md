# The leased task sets the registration compartment
Area: Simulation rig

This replaces the registration rule in `63-wait-oracles-match-the-compartment.md`.
Registration takes the expected compartment from the task named by the lease in
the snapshot before the call. It matches the pending event against that compartment
and checks the committed wait against the same compartment and task. Where that
snapshot holds no row of the lease's task, it matches a pending event of any
compartment and checks the committed wait against the task alone. Taking the
expected compartment from the committed wait would let a misplaced wait hide a
matching event and escape the check. The final-snapshot rules are unchanged.
