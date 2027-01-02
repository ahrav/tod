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
in that function's text. The launcher test checks that each row selects the same lane as the table.

A harness's attribute run is the unbroken run of lines that start with `#[` above its `fn` line. One empty
line between the run and the `fn` line is passed over, and two end the run. The body ends at the first
newline-terminated line that is exactly `}` at least two lines below the `fn` line (the text `\n}\n`).
The test reads `crates/tod-core/src/proofs.rs` as text and compiles nothing. It holds
that the attribute run of each enrolled function is exactly one proof attribute and lines that start with
`#[kani::unwind(`, reads the unwind setting from the first line of the run that is exactly
`#[kani::unwind(<n>)]`, and holds that the harness's name stands exactly once in the file. A row's message is
a text match: the message in quotes followed by a line end stands once in the body. Three in-memory controls
keep the enrolled body and must be refused: the attribute moved to a shadow appended to the file, a shadow
that carries the attribute directly above the enrolled function, and the attribute inside a block comment
above it.

The check is textual. Where a writer edits the harness file on purpose, a green run of the test is no
evidence that an assertion compiled, and a run total of one harness is no check of which function ran. The
layouts known to pass the test are these:

- an assertion block inside a block comment in a live harness body: the harness runs with its covers, and the
  lane passes with the assertion absent;
- a proof line commented out, by a block comment that closes at the end of an unwind line, with a proof
  function under another name nested in the enrolled body, which is then the bare command's one match;
- a local macro named like an assertion, whose expansion can be empty;
- a macro around the enrolled item that drops its proof line, beside a nested proof whose attribute is
  spelled with spaces;
- a fixed block behind a false condition or a disabled configuration, and the whole enrolled item inside a
  block comment or behind a disabled configuration such as `#[cfg(any())]` above a blank or comment line over
  the run;
- a macro of the crate root above the proofs module, which can change what the fixed blocks assert; the crate
  root, `crates/tod-core/src/lib.rs`, is on no subject list;
- a proof function in another file of the crate whose qualified path holds a harness's name, since the test
  reads no other file.

The test also admits an alias of an assumption and an unwind line with text after its `)]`, which the read
of the setting passes over. Counting covers does not compare their conditions; changing a condition while
keeping it satisfiable can preserve the count.

The lane's bare `cargo kani --harness <name>` runs every harness whose qualified path holds the filter as a
substring. The rule is the pinned Kani 0.68.0's matcher, `find_proof_harnesses` of its `kani_metadata`
crate; the command's help text says only that `--exact` limits the filter to the fully qualified name. Where a
layout hides the enrolled function from the compiler, the bare command matches no harness where no other
proof function's qualified path holds the name. The nested proof is the case where one does, and the run then
verifies that proof alone. A run that matches no harness prints no summary and ends with status 1, and the
reader's rule 6 of decision 10 gives it `UNRUN no complete run, exit 1`. Rule 8 decides a complete run whose
total is not one: `FAIL <T> harnesses matched`. The source test is a unit test over
`crates/tod-core/src/proofs.rs`, and the runner makes no such check at run time.

Three things hold the harness file. Every change of `crates/tod-core/src/proofs.rs` is selected for the formal
stage, so the three harnesses run at such a head. The change lands only behind a read of it by a reader who
built none of it. The evidence that an assertion is live is the row's mutant run failing with the row's own
message, as `docs/decisions/95-results-of-the-four-kani-rows.md` records for the four rows; a green run shows
that the harness's covers are reached.

Later formal work can bind the harness file whole by a digest beside the lane table, so that a changed byte
of the file fails the crate's tests until the digest, the three lanes and the rows' mutant runs are brought up
to date together. That approach is left to that work.
