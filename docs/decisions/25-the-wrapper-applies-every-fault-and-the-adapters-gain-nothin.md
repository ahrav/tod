# The wrapper applies every fault, and the adapters gain nothing
Area: Simulation rig

The in-memory adapters gain no control, and no existing control changes meaning. A failed source read is the
wrapper's own grant; the rig never arms `fail_next_reads`. A commit that the store refused under an
apply-and-fail grant returns its true result, and the fault counts as one that changed nothing. A late or
repeated answer of the destination is a role action, `record_receipt` after a cancel or a takeover, or a second
time.
