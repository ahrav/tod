# Role decisions read only the state they use
Area: Simulation rig

This replaces the snapshot-based selection in `27-the-role-steps-share-one-set-of-rules-and-the-pump-is-the-fi.md`.
The pump, claim and finish steps use the same observer reads with either oracle setting. Building a full
snapshot for selection copies unrelated records, source histories and destination logs even when the oracle is off.

For each fixture source the pump reads the cursor, the push count and the acknowledged position as needed.
Claim and finish find the first row's event by delivery. Two matches disqualify that delivery, so the read
stops at two. The roles read the bound task and any required wait by key. They read the task's operations
once when selection reaches an effect row. An open row decides that work remains; the roles need no later row.
These reads select a candidate. The kernel still checks admission when it runs the verb.

For a unique `Unknown` operation, the role checks the writes at its named destination for its operation ID.
Only destinations visible to the world's snapshot count. A write with the same ID at another destination
leaves the row `Passed`. The destination port's `lookup` assumes that a held write agrees with the caller's
destination and panics on a mismatch. Reading the destination's write log lets the observer classify that
state by the same rule as the snapshot.
