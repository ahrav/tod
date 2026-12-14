# The source test's two text checks, and the runner's limits restored
Area: Formal evidence

This entry replaces the paragraphs on the source test of
`97-each-check-of-the-runner-has-a-witness-and-a-control-and-the.md` (from "The lane table names each row's
harness" to "Counting covers does not compare their conditions"), corrects four of its later sentences, and
restores the limits that the rewrite of ticket 97's entries into `97-one-runner-cargo-xtask-formal.md`,
`97-each-check-of-the-runner-has-a-witness-and-a-control-and-the.md` and
`97-verify-tool-versions-in-both-the-probe-and-the-run.md` dropped (C4 of pull request 112's round of
12 December, 19:50). Every other sentence of those files stands. The reason: the review rounds of pull request
112 found the source test's description wider or narrower than its code in places, and the follow-ups came to
ticket 98, which builds on the runner.

**Two text checks.** The crate's tests read `crates/tod-core/src/proofs.rs` as text and compile nothing, in two
checks that stand apart. The first, the helper `enrolled_harness`, finds one harness: its attribute run is the
consecutive lines right above the header line `fn <name>() {` that start with `#[`, one empty line between the
run and the header passed over and two ending it, so any attribute above a blank or comment line over the run
is unread. The body is a textual slice: it ends at the first literal line feed, closing brace, line feed after
the header line, or at once where the header line is followed directly by a line that is a closing brace (an
empty body). The helper requires one header, exactly one proof attribute in the run with only lines that start
`#[kani::unwind(` beside it, and the name once in the file. A configuration on a run line of its own is
refused; one behind the unwind prefix on the same line is accepted, since that line starts with the prefix.
The second, the source oracle, holds the helper's result to the lane and to its ledger rows, each row's text
bounded to the row from its id line to the next row's start: the cover count; the unwind setting, which the
read takes as the raw text between the prefix `#[kani::unwind(` and a final `)]` of the first run line that
starts with that prefix; the number of assumptions; each row's mutant message, as a text match of the quoted
message followed by a line feed, once in the body; and each row's fixed statement block once, line by line
with the lines trimmed. One test-only reader gives each ledger row's text and requires one `kind` line a row.

**Controls.** A ledger whose identity row lacks its statement and its mutant fails the oracle on that row, where
a reader of the ledger's tail would have read the state row's text. The helper refuses, each by its own line:
the proof attribute moved to a shadow at the file's end or directly above another function, inside a block
comment, twice in the run, and a forbidden attribute (`#[should_panic]`) or a configuration (`#[cfg(any())]`)
on a run line of its own; two headers; a body with no closing brace; and the name a second time elsewhere in
the file.

**What the two checks leave open.** Hiding the proof line is refused; hiding the whole item (inside a block
comment, or behind a disabled configuration above a blank or comment line over the run) is accepted, and so is
a proof in another file of the crate in every hiding layout, since the checks read no other file. Other code of
the harness file stays open as well: a local macro named like an assertion, whose expansion can be empty; an
alias of an assumption; a macro around the enrolled item; and a macro of the crate root above the proofs
module, which can change what the fixed blocks assert, since the crate root `crates/tod-core/src/lib.rs` is on
no subject list. The prover's filter matches every harness whose qualified path holds the name as a
substring. Rule 8 of decision 10 decides, behind rule 7, a complete run with no failure whose total is not one:
`FAIL <T> harnesses matched`. A green lane run shows that the covers of the one harness the filter matched are
reached; which function that is rests on the read of the harness file by a reader who built none of it, and on
each row's mutant run failing with the row's own message. Binding the harness file whole, by a digest beside the
lane table, stays with the formal work behind package 18 of the build plan.

**Limits restored.** Every assertion and cover message of the harness file stands on one line, and a unit test
refuses a literal that spells a line break (`\n`, `\r`, `\x0a`, `\x0d`, `\u{a}` and its padded forms) or a raw
string, beside unpaired quotes on a line, since the reader matches a failed check's message on one line. A
check that is unreachable in called code, outside a function of the harness file, passes rule 10 by its rule.
The runner reads each tool's version line from the run's own standard output as well as from the probe's,
because the pinned Kani printed the probe's two version lines at the start of every run on the worker's setup;
on a native install of Kani that was never measured, so a run whose standard output holds no version line of a
tool reads `UNRUN <tool> absent from the command's standard output`, a cause that names the stream, where the
probe's own line stays `UNRUN <tool> absent`. A pin line that the probe's tool lacks reads `UNRUN no pin for
<tool>` inside the comparison as well as at rule 2. The checkout rule of the launcher's second text, that the
runner judges the checkout that built it, stands in `97-run-the-prover-in-the-checkout-that-built-the-runner.md`.

**The pin file's read.** `verification/project.yaml` is read through the guard of the manifests' read: a
readable UTF-8 regular file reached by a symlink-free path below the canonical root. A pin file behind a link
gives no pin, and so `UNRUN no pin for <tool>` on each lane.
