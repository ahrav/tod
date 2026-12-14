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
consecutive lines above the header line `fn <name>() {` that start with `#[`, one blank line between the run and
the header passed over and two ending it, so an attribute above two blank lines or a comment line over the run
is unread. The body is a textual slice: it ends at the first literal line feed, closing brace, line feed after
the header line, or at once where the header line is followed directly by a line that is a closing brace (an
empty body). The helper requires one header, exactly one proof attribute in the run with only lines that start
`#[kani::unwind(` beside it, and the name once in the file. A configuration on a run line of its own is
refused; one behind the unwind prefix on the same line is accepted, since that line starts with the prefix.
The second, the source oracle, holds the helper's result to the lane and to its ledger rows, each row's text
bounded to the row from its id line to the next row's start: the cover count; the unwind setting, which the
read takes as the raw text between the prefix `#[kani::unwind(` and a final `)]` of the first run line that
starts with that prefix and ends with `)]`, so an unwind line with text after its `)]` is passed over; the
number of assumptions; each row's mutant message, as a text match of the quoted message followed by a line
feed, once in the body; and each row's fixed statement block once, line by line with the lines trimmed. One
test-only reader gives each ledger row's text and requires one `kind` line a row.

**Controls.** Each check of the oracle refuses its own change of the `kani-i2` harness: a cover removed, a
third assumption, the state row's message twice, and a line of the identity row's fixed block changed. A
ledger whose identity row lacks its statement, or its statement and its mutant, fails the oracle on that row,
where a reader of the ledger's tail would have read the state row's text. The helper refuses, each by its own
line: the proof attribute moved to a shadow at the file's end or directly above another function, inside a
block comment that closes on a line of its own, twice in the run, and a forbidden attribute (`#[should_panic]`)
or a configuration (`#[cfg(any())]`) on a run line of its own; the proof attribute above two blank lines or a
comment line; two headers; a body with no closing brace; and the name a second time elsewhere in the file.

**What the two checks leave open.** These layouts pass both checks, and a lane passes on them:

- a block comment that closes at the end of an unwind line, which keeps the commented proof line in the run,
  beside a proof function under another name nested in the enrolled body, which is then the bare command's one
  match; on a lane with no loop, an unwind line that does not end in `)]` reads as no loop;
- an assertion block inside a block comment in a live harness body, and a fixed block behind a false condition
  or a disabled configuration: the harness runs with its covers, and the lane passes with the assertion absent;
- the whole enrolled item inside a block comment, or behind a disabled configuration above a blank or comment
  line over the run, or behind one that follows the unwind prefix on an unwind line with text after its `)]`;
- a proof function in another file of the crate, in every hiding layout, since the checks read no other file;
- a local macro named like an assertion, whose expansion can be empty, an alias of an assumption, and a macro
  around the enrolled item;
- a macro of the crate root above the proofs module, which can change what the fixed blocks assert, since the
  crate root `crates/tod-core/src/lib.rs` is on no subject list;
- a cover whose condition is changed and stays satisfiable: counting covers does not compare their conditions.

The prover's filter matches every harness whose qualified path holds the name as a substring; where a layout
hides the enrolled function from the compiler, the bare command matches no harness unless another proof
function's qualified path holds the name, as the nested proof's does, and the run then verifies that proof
alone. Rule 8 of decision 10 decides, behind rule 7, a complete run with no failure whose total is not one:
`FAIL <T> harnesses matched`. A green lane run shows that the covers of the one harness the filter matched are
reached; which function that is rests on the read of the harness file by a reader who built none of it, and on
each row's mutant run failing with the row's own message. The digest record already binds the harness file's
bytes (`98-the-digest-record-holds-each-lane-s-claim-prefix-and-the-has.md`): a changed byte stales each Kani
lane's entry with status 1. What stays with the formal work behind package 18 of the build plan is the binding of
those bytes to the rows' mutant runs, so that the record cannot be taken again on a changed harness file without
them.

**Limits restored.** Every assertion and cover message of the harness file stands on one line, and a unit test
refuses each escape that can spell a line break in a literal (`\n`, `\r`, and any `\x` or `\u{` escape, which
the harness file holds none of) and a raw string `r#"`, beside unpaired quotes on a line, since the reader
matches a failed check's message on one line; the messages of the code the harnesses call stand outside that
test. A check that is unreachable in called code, outside a function of the harness file, passes rule 10 by its
rule. The runner reads each tool's version line from the run's own standard output as well as from the probe's,
because the pinned Kani printed the probe's two version lines at the start of every run on the worker's setup;
on a native install of Kani that was never measured, and the run's own version lines were never read against a
second installation, so that clause rests on the stand-in. A run whose standard output holds no version line of
a tool reads `UNRUN <tool> absent from the command's standard output`, a cause that names the stream, where the
probe's own missing line stays `UNRUN <tool> absent`. A pin that a tool lacks inside the comparison reads
`UNRUN no pin for <tool>`, a guard with no effect at run time, since rule 2 decides first on every lane. The
checkout rule of the launcher's second text, that the runner judges the checkout that built it, stands in
`97-run-the-prover-in-the-checkout-that-built-the-runner.md`.

**The pin file's read.** `verification/project.yaml` is read through the guard of the manifests' read: a
readable UTF-8 regular file reached by a symlink-free path below the canonical root. A pin file behind a link,
or under a linked directory, gives no pin, and so `UNRUN no pin for <tool>` on each lane; the guard's own test
holds those cases, and that the runner reads the pin file through it rests on the code's one call.
