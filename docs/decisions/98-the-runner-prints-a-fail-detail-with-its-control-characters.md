# The runner prints a FAIL detail with its control characters escaped
Area: Formal evidence

This entry narrows one sentence of rule 7 of "One runner, `cargo xtask formal`"
(`97-one-runner-cargo-xtask-formal.md`); every other line of that entry stands. Rule 7 reads: F above 0, `FAIL`
and the text behind `Failed Checks: ` of each such line, joined by `; `. The runner prints that text with each
control character escaped. The reader's rules keep their bytes: the detail is the text behind each
`Failed Checks: ` line, joined as before, and `Verdict::text` of `crates/xtask/src/formal.rs` applies the escape
where it renders the line.

**The escaped form.** A control character is a character of Unicode's category Cc: U+0000 to U+001F, U+007F and
U+0080 to U+009F, 65 characters, the set that the form check `--line` refuses in a line. Each prints as Rust's
debug form of the character (`char::escape_debug`): a tab as `\t`, a carriage return as `\r`, a line feed as
`\n`, U+0000 as `\0`, and each other one as `\u{`, its code point in lower-case hexadecimal with no leading
zero, and `}`, so ESC prints as `\u{1b}` and U+0085 as `\u{85}`. Every other character keeps its bytes. A
backslash of the detail prints as one backslash, as it stands, and so do a quote and a character outside ASCII,
so a detail with no control character prints the bytes it printed before. The printed form is one-way: `\t` in a
FAIL line stands for a tab of the tool's text or for a backslash and a `t` of it. The captured run, which
follows the lane's line on standard error, holds the tool's bytes as the tool wrote them and tells the two
apart.

`Verdict::text` renders every FAIL detail, so the escape also covers the counts of a cover line under rule 9
and a check's description under rule 10, each a text of the tool. Rules 8 and 11 and the model's lane print
fixed texts and digits. A `pass` line and an `UNRUN` line keep their bytes. An `UNRUN` cause that holds a
control character gives a line the form check refuses, and the launcher answers 2 for it, the answer an `UNRUN`
line has at status 2.

**The reason.** The decision panel ruled on finding C1 of the first review round on pull request 202 (run
`20261214-230104`; pass, hold, hold; the lead's answer to request `98-review-202-declines`), and both holding
seats named this one change. The launcher's landed text hands the runner's line to the form check, which
refuses a control character anywhere in the line. A control character in a failed check's text, such as a tab
in Kani's own `Failed Checks` detail from called code, lies outside the scan of the harness file's literals.
The runner printed it raw, the form check refused the runner's own FAIL line, and the launcher answered 2, no
verdict, where the run had failed and the answer 1 was owed. With the escape, every FAIL line the runner prints
is a line the form check reads as `FAIL`: the runner prints `FAIL` only behind a pin for each of the lane's
tools, by rule 2, and the line holds one line feed, at its end.

**What speaks for leaving the runner as it was.** The passing seat read two facts. No file under
`crates/tod-core/src` holds a raw control byte other than the line feed today: at this entry's commit the 51
files there hold no byte 0x00 to 0x1F other than 0x0A, no 0x7F and no encoded U+0080 to U+009F. And no run has
met a FAIL line with a control character. An escape in a string literal of called code, and the tool's own
texts, stand outside that read of the bytes.

**The launcher.** `verification/judges/formal.sh` keeps its bytes, sha256
`b1569620d85345b66bd6086836a8671ebdacb182db864ca8c875f3771aaeee88`, and the form check keeps its rule. A FAIL
line with a raw control character, which another program printed, answers 2 at status 1, as
`98-the-launcher-s-fifth-text-hands-the-runner-s-line-to-the-run.md` lists under "What it closes"; the retained
case `FAIL x\u{1}y` holds it. The source test of the harness file keeps its scan of the file's string literals:
each message of the harness file stands on one line with no control character, so a rule 7 detail of a harness
message prints as the message's own bytes;
`98-the-source-test-s-two-text-checks-and-the-runner-s-limits-re.md` states the same under "Limits restored",
corrected in place with this entry.

**The cases.** Each was red on the runner before the change and is green behind it. In the runner's unit
tests, a FAIL detail with a tab, a carriage return, ESC or U+0085 renders to a line that `line_form` reads as
`FAIL`, for each lane; one test holds the exact escaped text of nine control characters, renders one detail of
every Unicode scalar value to a line in form, and holds that the detail of every character other than the 65
control characters prints its own bytes, as do four fixed details, one of them with backslashes, quotes and
characters outside ASCII. In `crates/xtask/tests/launcher.rs`, which held 15 tests with this one at this
entry's commit, the built
runner reads a stand-in Kani run at exit status 1 whose `Failed Checks: ` text holds a tab: under `sh` and
`sh -e` the launcher answers 1, standard output holds the line with `\t` once, and standard error holds the run
with the raw tab.

**What the cases leave.** The Kani run of the launcher's case is a stand-in's text; no run of the pinned Kani
that prints a control character in a failed check's text was made. The cases ran under this host's `sh`, which
is bash, on aarch64; `dash` and `busybox` as `sh` are not measured.
