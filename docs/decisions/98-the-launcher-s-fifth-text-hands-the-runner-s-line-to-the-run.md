# The launcher's fifth text hands the runner's line to the runner's own form check
Area: Formal evidence

This entry replaces the form check of "The launcher's fourth text: a label that holds a non-space character and
no bracket" (`97-the-launcher-s-fourth-text-a-label-that-holds-a-non-space-ch.md`) for
`verification/judges/formal.sh`; every other line of that entry and of the launcher's earlier entries stands. The
fourth text read the runner's line through shell patterns, and three rounds of the review panel on pull request
112 each found a line the runner cannot print that it accepted; its entry left that class to the launcher's next
text, which checks each field against the lane table's own texts, in the ticket that adds the model's lane. The
lead's answer to request `98-launcher-next-text` (choice (a)) gives the course: the form check moves into the
runner, and the launcher keeps its status comparison. The new bytes go to the decision panel under the key of
the earlier rounds on the launcher's bytes before the pull request that holds them leaves draft.

**The form check.** `cargo xtask formal --line <lane>` reads its standard input whole and ends with status 0,
printing the verdict word `pass`, `FAIL` or `UNRUN` on standard output, only where the input is valid UTF-8 and
exactly one line with its line feed: the lane's claim prefix as the runner renders it from the lane table and
the pins, followed by `pass`, `FAIL`, `FAIL <detail>` or `UNRUN <cause>` with a non-empty cause, and no control
character in the verdict's text. Any other input, and a lane that the table does not hold, ends with one line on
standard error and status 2. The usage line is now `usage: cargo xtask formal [--row <ledger row id> |
--record | --line <lane>]`. The check compares bytes, so the caller's locale has no part in it.

**The fifth text.** The first thirteen lines stand as the fourth text holds them. Line 14, the print of the
captured line, now runs as `env printf`, the item that the second text's entry listed for the file's next change,
so the print's failure is that of a program that reports a write error. The last six lines of the fourth text give
way to three:

```sh
[ -n "$lane" ] && [ -n "$line" ] || exit 2
word=$(printf '%s\n' "$line" | cargo xtask formal --line "$lane") || exit 2
case "$status $word" in '0 pass') exit 0 ;; '1 FAIL') exit 1 ;; *) exit 2 ;; esac
```

The text holds 17 lines, inside the bound `sh_max_lines` of `languages.toml`, and stays POSIX sh. Its sha256 moves
from `d0e6814f65f0f6ea2c901cfb18338ecae17cb9eb3beaf6893f67e600f36c5c4e` to the value the pull request states.
A row the launcher names no lane for, and an empty line, end with status 2 before the check; a line of several
lines reaches the check whole and is refused there. The status comparison stands: `0 pass` answers 0, `1 FAIL`
answers 1, and every other pair 2.

**What it closes.** Each line below answered 0 or 1 on the fourth text, beside the status shown, and answers 2
on the fifth, under `sh` and `sh -e`: another label (`formal: kani-i3 other [all 16 pairs] kani 0.68.0: pass`,
0); another bounds text (`[x]`, 0); another pin's version (`kani 0.69.0`, 0); a `] ` inside the bounds that cuts
a FAIL detail (`formal: kani-i3 a [b: FAIL x] y: FAIL z`, 1); a stray `]` behind the bounds, a `[` inside them,
a doubled `]` and empty bounds (0 each); a control byte (0x01, a carriage return, a vertical tab, a form feed) in
the versions field (0 each); a label outside ASCII (0); and a control byte inside a FAIL detail (1). The retained
test `crates/xtask/tests/launcher.rs` holds each, and every case it held on the fourth text passes on the fifth
with the runner's own lines for each lane; its stand-in for `cargo` hands a `--line` call to the built runner, so
the test reads the runner's own check.

**What it leaves.** The check holds the line to the form the runner prints; it does not hold the line to what
the lane's tool did, which the runner's reader decides. A caller that keeps standard output open until the
launcher ends, and a shell other than bash and dash, stay as the earlier entries state them.
