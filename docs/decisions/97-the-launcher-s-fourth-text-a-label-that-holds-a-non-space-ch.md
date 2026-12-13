# The launcher's fourth text: a label that holds a non-space character and no bracket
Area: Formal evidence

This entry corrects "The launcher's third text: a versions field that holds a non-space character"
(`97-the-launcher-s-third-text-a-versions-field-that-holds-a-non.md`) for `verification/judges/formal.sh`
alone; every other line of that entry stands. The third text read the label, the text between the lane's
prefix and the first ` [`, through the glob `?*` alone, and read the versions field behind the first `] ` of the
whole line. The review panel's round `20261213-055825-ahrav_tod_112` confirmed it as C2 at high: at status 0
the line `formal: kani-i3    [b] kani 0.68: pass` (a blank label) answered 0, and so did
`formal: kani-i3 x] [b]  : pass` (a `]` ahead of the bracket that opens the bounds, so that the field was read
as `[b] `). The decision panel ruled the course for a check that had failed three rounds: one more text with
the cure of C2, and after it a form gap on a line the runner cannot print adds no step. The campaign's lead
carried the ruling in the answer to request `97-delta-7-findings`, and the fourth text's bytes go to the panel
in request `97-launcher-fourth-text`.

The fourth text takes the label from the line and ends with status 2 unless it holds a character outside the
class `[:space:]` and no `]`:

```sh
label=${line#"formal: $lane "}; label=${label%%' ['*}; verdict=${line#*'] '}
case $label in *']'*) exit 2 ;; *[![:space:]]*) ;; *) exit 2 ;; esac
```

The two lines replace `verdict=${line#*'] '}`, and `status=0` joins the line that captures the runner's
output, so the text keeps 20 lines, the bound `sh_max_lines` of `languages.toml`, and stays POSIX sh. Every other
line of the third text stands. Its sha256 moves from
`35a2355bbff648a9fbce55784979a37a68e5e7a1f081f76a99f28ceedbe166df` to
`d0e6814f65f0f6ea2c901cfb18338ecae17cb9eb3beaf6893f67e600f36c5c4e`.

The form check holds, for a row the launcher names:

- standard output holds one line, with no line end inside it and no blank line behind it;
- the line starts `formal: <the row's lane> `;
- the label, the text between that prefix and the first ` [`, holds a character outside `[:space:]` and no `]`;
- a `] ` stands behind that ` [`, and a `: ` behind the `] `; since the label holds no `]`, the first `] ` of the
  line is the first behind the label's ` [`;
- the versions field, the text between that first `] ` and the first `: ` behind it, holds a character outside
  `[:space:]`;
- the verdict, the text behind that `: `, is `pass` at status 0, which answers 0, or `FAIL` or starts `FAIL `
  at status 1, which answers 1; every other verdict and status answers 2.

The form check leaves open the lines below. The runner prints none of them, a seat of the decision panel
measured each on a draft of this cure, and each answers 0 at status 0 on the fourth text under `sh` and
`sh -e`:

- a label of one punctuation or control byte, such as `.` or the byte 0x01;
- bounds that are empty (`[]`), blank (`[ ]`, a tab) or nested (`[a [b] c]`, whose field is read as `c] kani`);
- a `]` or a `[` in the versions field, or a space at its start;
- a colon in the label or in the bounds, such as `a: b`;
- a blank character outside ASCII: the shell reads `[:space:]` by the caller's locale, so a label or a field of
  U+3000 alone answers 2 under `C.UTF-8` and 0 under `C`, and U+00A0 counts as content under both (the round's
  C6).

The cure of that class is the launcher's next text, which checks each field against the lane table's own texts
or a closed set, in the ticket that adds the model lanes. The second entry's item for the file's next change,
`env printf` in place of `printf`, is carried to that same next text: this text changes the form check alone,
and the limit on the print's failure stands as the second entry states it.

The retained test `crates/xtask/tests/launcher.rs` holds the change under `sh` and under `sh -e`, each case with
the runner's line on standard output and status 2: the two lines of C2 and a label of one tab, each with `pass`
at status 0 and with `FAIL x` at status 1; and the runner's own pass line at status 0 and its FAIL line at
status 1, each with the label three spaces, one tab, or `x]`, the last with the versions field kept and with it
a single space. On the third text each of these cases answered 0 or 1. The versions-field cases hold an empty
field, one space, two spaces, a tab, and a space, a tab and a space. Every case of the file that passed on the
third text passes unchanged on the fourth. The published companion issue keeps the earlier text, and no other
contract file changes.
