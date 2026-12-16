# The launcher's fifth text hands the runner's line to the runner's own form check
Area: Formal evidence

This entry replaces the form check of "The launcher's fourth text: a label that holds a non-space character and
no bracket" (`97-the-launcher-s-fourth-text-a-label-that-holds-a-non-space-ch.md`) for
`verification/judges/formal.sh`, and changes three sentences of earlier entries, each named below; every other
line of those entries and of the launcher's earlier entries stands. The fourth text read the runner's line
through shell patterns, and three rounds of the review panel on pull request 112 each found a line the runner
cannot print that it accepted; its entry left that class to the launcher's next text, which checks each field
against the lane table's own texts, in the ticket that adds the model's lane. The lead's answer to request
`98-launcher-next-text` (choice (a)) gives the course: the form check moves into the runner, and the launcher
keeps its status comparison. The decision panel's ruling on the fifth text (`ask:c9-launcher-bytes-8`, 14
December: pass, hold, hold) named one change, which the two holding seats share and the lead took: the launcher
hands the form check the runner's standard output as the runner wrote it. The text below is the fifth text with
that change, the landed text.

**The form check.** `cargo xtask formal --line <lane>` reads its standard input, at most 1 MiB (1,048,576 bytes,
eight times the longest line the launcher can hand it), and ends with status 0,
printing the verdict word `pass`, `FAIL` or `UNRUN` on standard output, only where the input is valid UTF-8 and
exactly one line with its line feed, with no control character in the line: the lane's claim prefix as the
runner renders it from the lane table and the pins, followed by `pass`, `FAIL`, `FAIL <detail>` or
`UNRUN <cause>` with a non-empty cause. `pass` and `FAIL` count only where each of the lane's tools has a pin,
since rule 2 gives a prefix that names a tool unpinned `UNRUN` first. A bare `FAIL`, which the runner never
renders (its FAIL line holds the space behind the word), is taken at status 1 as the fourth text took it, so a
retained case keeps its answer. Any other input, and a lane that the table does not hold, ends with one line on
standard error and status 2: for an input, the line names the first rule it breaks in a fixed text that echoes
none of its bytes (not UTF-8, no final line feed, a control character or a second line, another claim prefix,
another verdict, pass or FAIL behind an unpinned tool, an input over the limit, a failed read). A failed write
of the word ends 2 with a line of its own, `formal: the verdict word of the lane <lane> not written`. The check's status 0 says that the line is
in form, whatever its verdict, and nothing on whether the lane passed. The check compares bytes, so the
caller's locale has no part in it. The command line's selector parses `--line` beside `--row` and `--record`,
behind the checkout's refusal; the check reads the pin file through the one call that every mode uses, and
returns before any scratch directory, probe, lane or record. The form rule so stands in `formal::line_form` and
`formal::prefix` with the lane table's texts, outside the launcher's bytes: a change of them is a change of the
formal runner, which `reach.py` selects for the formal stage, and the retained launcher test holds each case
below.

**Earlier sentences this changes.** `--line <lane>` is a command form that the runner accepts for the launcher,
beside `--row` and `--record`. The usage line of
`98-the-digest-record-holds-each-lane-s-claim-prefix-and-the-has.md` lists the public lane commands alone and
stays `usage: cargo xtask formal [--row <ledger row id> | --record]`, as
`98-the-usage-line-lists-the-public-lane-commands.md` states; at the commit that brought the fifth text the line
named `--line <lane>` as a third form, which that sibling entry took out. The status rule of the digest record's
entry holds for the lane runs, and `--line` keeps the rule above. The launcher of
`97-one-runner-cargo-xtask-formal.md` calls the runner twice for a row it
names a lane for: `--row <row id>`, then `--line <lane>`. The pin-value rule of
`97-read-verdicts-only-from-complete-text-results.md` becomes: a pin entry whose version holds a control
character, a NUL among them, supplies no pin, so the versions field of a lane's line holds no control character
from the pin file (the digest record's entry narrows it to printable ASCII with no quote and no backslash), and
a tool name that two entries hold supplies no pin, whatever their versions. The host sentences of
`98-the-model-s-lane-runs-decision-7-s-check-in-a-scratch-direct.md` (an `UNRUN` line and status 2 where no lane
failed) and of `97-the-runner-reads-its-pins-from-the-project-file-and-probes-e.md` (`UNRUN kani absent` on
each lane and status 2) hold for a `--row` run; a full or `--record` run gives 1 first where a lane fails, a
record line reads stale or a file changed during the run.

**The text.** The landed text keeps the fourth text's first twelve lines. Line 13 keeps the runner's captured
output whole as `raw`, with the capture's sentinel removed and nothing else, and strips one final line feed from
a copy for the print and the empty-line test. Line 14 prints that copy once with its line feed through
`env printf`, the item that the second text's entry listed for the file's next change, so the print's failure is
that of a program that reports a write error. The last six lines of the fourth text give way to three:

```sh
[ -n "$lane" ] && [ -n "$line" ] || exit 2
word=$(printf '%s' "$raw" | cargo xtask formal --line "$lane") || exit 2
case "$status $word" in '0 pass') exit 0 ;; '1 FAIL') exit 1 ;; *) exit 2 ;; esac
```

No byte is added to or taken from the shell's capture of the runner's standard output between the first call
and the second; the capture itself drops a byte 0, as "What it leaves" states. The text
holds 17 lines, inside the bound `sh_max_lines` of `languages.toml`, and stays POSIX sh. Its sha256 moves from
`d0e6814f65f0f6ea2c901cfb18338ecae17cb9eb3beaf6893f67e600f36c5c4e`, the fourth text, to
`b1569620d85345b66bd6086836a8671ebdacb182db864ca8c875f3771aaeee88`, the landed text. The fifth text as first
put to the panel, `8290a847b2d410abb2b987deeda855b781e54c672059d201e0cac5e2291ac5aa`, differs from the landed
text in lines 13 and 16 alone. A row the launcher names no lane for, and an empty line, end with status 2
before the check; a line of several lines, and a line the runner ended with no line feed, reach the check as
the runner wrote them and are refused there. The status comparison stands: `0 pass` answers 0, `1 FAIL` answers
1, every other pair 2, and a check that ends nonzero answers 2 whatever it printed. The check is a second
`cargo run` for each row that printed a line, so the launcher can wait on the build directory's lock a second
time; its time was not measured.

**What it closes.** Each line below answered 0 or 1 on the fourth text, beside the status shown, and answers 2
on the landed text, under `sh` and `sh -e`: another label (`formal: kani-i3 other [all 16 pairs] kani 0.68.0:
pass`, 0), and the strength label alone changed in the runner's own pass line (0); another bounds text (`[x]`,
0); another pin's version (`kani 0.69.0`, 0); a `] ` inside the bounds that cuts a FAIL detail
(`formal: kani-i3 a [b: FAIL x] y: FAIL z`, 1); a stray `]` behind the bounds, a `[` inside them, a doubled `]`
and empty bounds (0 each); a control byte (0x01, a carriage return, a vertical tab, a form feed) in the versions
field (0 each); a label outside ASCII (0); and a control byte inside a FAIL detail (1). The ruling's change
closes one more: the runner's pass line with no final line feed at status 0, and its FAIL line with none at
status 1, answered 0 and 1 on the fifth text as first put to the panel and answer 2 on the landed text.

**The retained test.** `crates/xtask/tests/launcher.rs` held 11 tests at the fifth text as first put to the
panel and held 14 at the commit that brought the landed text: the case the ruling owes, a line the runner
ended with no line feed,
which is red on the first text and green on the landed one; a form check that ends nonzero, which shows the
guard behind the check's call; and a failing `printf` ahead on `PATH`, which shows that the print is the program
and not the shell's builtin. Every case it held on the fourth text passes, under `sh` and `sh -e` where it ran
so before, with the runner's own lines for each lane. Its stand-in for `cargo` records the check's call apart
and hands it, behind `xtask`, to the built runner unchanged, so the test reads the runner's own check. The tests
ran under this host's `sh`, which is bash; `dash` and `busybox` as `sh` are not measured on this text.

**What it leaves.** The check holds the line to the form the runner prints; it does not hold the line to what
the lane's tool did, which the runner's reader decides. The runner prints no control character in a FAIL
detail: a failed check whose text holds one (a tab, a carriage return, an escape or U+0085) gives the runner's
`FAIL "..."` line with that character escaped, as
`98-the-runner-prints-a-fail-detail-with-its-control-characters.md` states, and the launcher answers 1 at
status 1. A FAIL line with a raw control character in its detail, which another program printed, answers 2, no
verdict, where the fourth text answered 1, and that answer stands. The source
test of the harness file refuses such a character, raw or escaped, in the file's string literals; a message of
called code or of the tool itself stands outside that test. `env printf` takes the line as one argument, so on
this host's Linux kernel a line of 131,072 bytes or more answers 2 with nothing on standard output. The shell's
capture drops a byte 0 from the runner's output on the fourth text and on this one, so a pass line with a byte 0
inside reaches the check without it and answers 0; the runner itself reads a byte 0 in a tool's stream as
`UNRUN`, and a version that holds one supplies no pin, so the runner's own line holds none. A caller that keeps
standard output open until the launcher ends stays as the second text's entry states it.
