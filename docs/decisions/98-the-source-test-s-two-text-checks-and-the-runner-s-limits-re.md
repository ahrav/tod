# The source test's two text checks, and the runner's limits restored
Area: Formal evidence

This entry replaces the paragraphs on the source test of
`97-each-check-of-the-runner-has-a-witness-and-a-control-and-the.md`, from "The lane table names each row's
harness" to its sentence on counting covers, and three later sentences of that file: the matcher paragraph's
"The nested proof is the case where one does", rule 8's sentence, and "a green run shows that the harness's
covers are reached". It also amends the first missing-line sentence of
`97-verify-tool-versions-in-both-the-probe-and-the-run.md` for a run's own output, and restores the limits that
the rewrite of ticket 97's entries into `97-one-runner-cargo-xtask-formal.md`,
`97-each-check-of-the-runner-has-a-witness-and-a-control-and-the.md` and
`97-verify-tool-versions-in-both-the-probe-and-the-run.md` dropped (C4 of pull request 112's round of 12 December,
19:50). Every other sentence of those files stands. The reason: the review rounds of pull request 112 found the
source test's description wider or narrower than its code in places, and the follow-ups came to ticket 98,
which builds on the runner.

**Two text checks.** The crate's tests read `crates/tod-core/src/proofs.rs` as text and compile nothing, in two
checks that stand apart. The first, the helper `enrolled_harness`, finds one harness: its attribute run is the
consecutive lines that start with `#[` above the header line `fn <name>() {`; the scan skips one blank line
between the run and the header and stops at a second blank line or at a comment line, so an attribute above
either stands outside the run. The body is a textual slice: it ends at the first literal line feed, closing
brace, line feed after the header line, or at once where the header line is followed directly by a line that is
a closing brace (an empty body). The helper requires one header, exactly one proof attribute in the run, at most
one run line that is exactly `#[kani::unwind(<n>)]` for digits `n`, and the name once in the file; it refuses
any other run line whole, a configuration, a comment's end or any text behind an unwind attribute on its line
among them. The second, the source oracle, holds the helper's result to the lane and to its ledger rows, each
row's text bounded to the row from its id line to the next row's start, and each field read inside its own
object of the row (`mutant.expect`, `statement.text`), with an object or member that stands twice refused: the
cover count; the unwind setting, the digits of the run's unwind line, or no loop where the run holds none; the
number of assumptions; each row's mutant message, as the quoted message, once in the body; and each row's fixed
statement block once, line by line with the lines trimmed, where an empty block is refused. One test-only reader
gives each ledger row's text and requires one `kind` line a row and no id twice.

**Controls.** Each check of the oracle refuses its own change of the `kani-i2` harness: a cover removed, a
third assumption, the unwind setting 76 in place of 75, the state row's message twice on its line, the same
message in a one-line assertion, and a line of the identity row's fixed block changed. A ledger whose identity
row holds its statement, or its statement and its mutant, under another key fails the oracle on that row, where
a reader of the ledger's tail would have read the state row's text; so does a row whose `expect` or `text`
member moved to a later sibling object, two mutant or two statement objects, and an empty statement text. The
helper refuses, each by its own line: the proof attribute moved to a shadow at the file's end or directly above
another function, inside a block comment, twice in the run, and a forbidden attribute (`#[should_panic]`) or a
configuration (`#[cfg(any())]`) on a run line of its own; an unwind line followed by a configuration, a
comment's end or a line comment, an unwind attribute with no digits or with other text, and two unwind lines;
the proof attribute above two blank lines or a comment line; two headers; a body with no closing brace; and the
name a second time elsewhere in the file.

**What the two checks leave open.** These layouts pass both text checks; at run time a layout that hides the
enrolled function from the compiler leaves the prover's filter no harness, which rule 6 reads as an incomplete
run, unless another compiled proof's qualified path holds the name:

- an assertion block inside a block comment in a live harness body, and a fixed block behind a false condition
  or a disabled configuration: the harness runs with its covers, and the lane passes with the assertion absent;
- the whole enrolled item inside a block comment, or behind a disabled configuration above a blank or comment
  line over the run;
- a proof function in another file of the crate whose qualified path holds the name, in every hiding layout,
  since the checks read no other file: the run then verifies that proof alone, and the lane can pass;
- a local macro named like an assertion, whose expansion can be empty, an alias of an assumption, a macro
  around the enrolled item, and a message built by `concat!` or taken from a constant, which the message count
  does not see;
- a macro of the crate root above the proofs module, which can change what the fixed blocks assert, since the
  crate root `crates/tod-core/src/lib.rs` is on no subject list;
- a cover whose condition is changed and stays satisfiable: counting covers does not compare their conditions.

The prover's filter matches every harness whose qualified path holds the name as a substring; where a layout
hides the enrolled function from the compiler, the bare command matches no harness unless another proof
function's qualified path holds the name, and the run then verifies that proof alone. Rule 6 reads a run that
holds no complete summary as incomplete, the case where the filter matches no harness; rule 8 of decision 10
decides, behind rule 7, a complete run with no failure whose total is not one:
`FAIL <T> harnesses matched`. A green lane run shows that the covers of the one harness the filter matched are
reached; which function that is rests on the read of the harness file by a reader who built none of it, and on
each row's mutant run failing with the row's own message. The digest record already binds the harness file's
bytes (`98-the-digest-record-holds-each-lane-s-claim-prefix-and-the-has.md`): a changed byte stales each Kani
lane's entry with status 1. What stays with the formal work behind package 18 of the build plan is the binding of
those bytes to the rows' mutant runs, so that the record cannot be taken again on a changed harness file without
them.

**Limits restored.** Every assertion and cover message of the harness file stands on one line with no control
character, and a unit test scans the file's string literals for it. The file holds no backslash, character
literal, block comment or raw string, so the scan refuses whole each escape that can spell a line break or a
control character (`\n`, `\r`, `\t`, `\0`, and any `\x` or `\u{` escape) and the raw-string opener `r#`;
outside a string and a line comment it refuses a `'` and a `/*`, whose text it does not read; inside a string
it refuses a line feed, an escaped line feed, any other control character, and a string still open at the end.
The reader matches a failed check's message on one line, and the launcher answers 2 for a control character in
a FAIL detail. The scan reads the harness file's source alone: a message that a macro builds or that the code
the harnesses call prints stands outside it. A check that is unreachable in called code, outside a function of the harness file, passes rule 10 by its
rule. The runner reads each tool's version line from the run's own standard output as well as from the probe's,
because the pinned Kani printed the probe's two version lines at the start of every run on the worker's setup;
on a native install of Kani that was never measured, and the run's own version lines were never read against a
second installation, so that clause rests on the stand-in. A run whose standard output holds no version line of
a tool reads `UNRUN <tool> absent from the command's standard output`, a cause that names the stream, where the
probe's own missing line stays `UNRUN <tool> absent`. A pin that a tool lacks inside the comparison reads
`UNRUN no pin for <tool>`, a guard with no effect at run time, since rule 2 decides first on every lane. The
checkout rule of the launcher's second text, that the runner judges the checkout that built it, stands in
`97-run-the-prover-in-the-checkout-that-built-the-runner.md`.

**The pin file's read.** This paragraph adds to the pin-file sentences of
`97-the-runner-reads-its-pins-from-the-project-file-and-probes-e.md`, and replaces the clause of
`98-the-digest-record-holds-each-lane-s-claim-prefix-and-the-has.md` that reads the project file "through the same
reader as the lanes' files": `--record`'s second rendering takes its pins through the same `formal::project`. `verification/project.yaml` is read
through `formal::plain`, the guard of the manifests' read: a readable UTF-8 regular file reached by a
symlink-free path below the canonical root, the path given relative, of plain components alone. A pin file
behind a link, a directory in its place, or one under a linked directory gives no pin, and so
`UNRUN no pin for <tool>` on each lane. Every mode, `--line` among them, reads the pin file through one call,
`formal::project`, in `main`; the guard's test calls that function on a temporary tree for each case, and that
`main` calls it for every mode rests on the code, since the build-time root admits no second root.
