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

A harness's attribute run is the unbroken run of lines that start with `#[` directly above its `fn` line.
The test reads `crates/tod-core/src/proofs.rs` as text and compiles nothing. It holds that the attribute run
of each enrolled function is exactly one proof attribute and lines that start with `#[kani::unwind(`, reads
the unwind setting from the same run, and holds that the harness's name stands exactly once in the file.
Three in-memory controls keep the enrolled body and must be refused: the attribute moved to a shadow appended
to the file, a shadow that carries the attribute directly above the enrolled function, and the attribute
inside a block comment above it. The check is textual, so it accepts layouts in which the compiler sees no
harness: the whole enrolled item inside a block comment, the item behind a disabled configuration such as
`#[cfg(any())]` above a blank or comment line over the run, and a block comment that opens above the proof
line and closes at the end of an unwind line, so that the proof line is commented out. It also accepts a
further proof function, under another name, nested in the enrolled body. In each layout of the first kind the
bare `cargo kani --harness <name>` matches no harness, and the runner's reader gives no pass to such a run
(rule 8 of decision 10: exactly one harness verified and none failed). The lane's bare command runs every
harness whose qualified path holds the filter as a substring, and the reader fails a run of more than one
harness by the same rule. The rule is a unit test over `crates/tod-core/src/proofs.rs`. The runner makes no
such check at run time, and the test reads no other file: a proof function elsewhere in the crate whose
qualified path holds the harness's name stands outside it, and the filter selects that function too.

The source test fixes the statement blocks of the three harnesses and does not exclude other code in the
file, such as a local macro named like an assertion or an alias of an assumption. A macro of the crate root
above the proofs module can also change what the fixed blocks assert, and the crate root,
`crates/tod-core/src/lib.rs`, is on no subject list. A change of `crates/tod-core/src/proofs.rs` is a file the
formal stage selects, so the three harnesses run at such a head, and a reader who built none of it reads the
change before it lands. Counting covers does not compare their
conditions; changing a condition while keeping it satisfiable can preserve the count.
