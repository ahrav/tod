# Each check of the runner has a witness and a control, and the tests hold each lane to its harness
Area: Formal evidence

Each verdict rule needs a case that reaches it and a control that distinguishes it from an incorrect verdict.
For a row's assertion, the witness is a run of its harness that reaches the required covers. The negative
control is the ledger's change to the core: the launcher must report `FAIL` with the row's assertion message.
A tool failure can also end with a nonzero status, so the status alone cannot serve as the control.

The lane table names each row's harness and cover count. A count alone cannot detect a weakened assertion or
an extra assumption that leaves every cover reachable. The crate's tests therefore compare the named harness
in `crates/tod-core/src/proofs.rs` with its lane and ledger rows. They check its cover count, unwind setting
and number of assumptions, and require each row's assertion message and fixed statement block to occur once
in that function. The launcher test checks that each row selects the same lane as the table.

These checks bind the lane to the recorded statement within its bounds and assumptions. Counting covers does
not compare their conditions; changing a condition while keeping it satisfiable can preserve the count.
