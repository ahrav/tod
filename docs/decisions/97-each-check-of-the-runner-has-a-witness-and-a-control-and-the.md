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

A harness's attributes are the unbroken run of lines that start with `#[` directly above its `fn` line. The
test requires exactly one proof attribute in that run and only `#[kani::unwind(` lines beside it, reads the
unwind setting from the same run, and requires the harness's name to occur exactly once in
`crates/tod-core/src/proofs.rs`. The lane runs the bare `cargo kani --harness <name>`, which runs every
harness that matches the filter, and the reader fails a run of more than one harness (rule 8 of decision 10).
With the name once in the file, the filter matches one function of the file, and the run makes that function
a harness, so a pass verifies the enrolled function. Three in-memory controls keep the enrolled body and must
be refused: the attribute moved to a shadow appended to the file, a shadow that carries the attribute directly
above the enrolled function, and the attribute inside a block comment above it. The rule is a unit test over
`crates/tod-core/src/proofs.rs`. The runner makes no such check at run time, and the test reads no other file:
a proof function elsewhere in the crate whose name contains the harness's name stands outside it, and the
filter selects that function too.

The source test fixes the statement blocks of the three harnesses and does not exclude other code in the
file, such as a local macro named like an assertion or an alias of an assumption. A change of
`crates/tod-core/src/proofs.rs` is a file the formal stage selects, so the three harnesses run at such a head,
and a reader who built none of it reads the change before it lands. Counting covers does not compare their
conditions; changing a condition while keeping it satisfiable can preserve the count.
