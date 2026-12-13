# The launcher's third text: a versions field that holds a non-space character
Area: Formal evidence

This entry corrects "The launcher's second text: its own checkout, a captured status and the lane's line"
(`97-the-launcher-s-second-text-its-own-checkout-a-captured-statu.md`) for `verification/judges/formal.sh`
alone; every other line of that entry stands. That entry says the launcher answers 0 only for one line
`formal: <the row's lane> ... [...] ...: pass`, and 1 only for one such line whose verdict is `FAIL` or starts
`FAIL `. The second text's form check read the field between `] ` and `: ` with a pattern whose `: ` could be a
later one than the separator the verdict is read from, so a colon and a space inside a failure's detail stood in
for the separator, and a single space stood in for the field. The review panel's round
`20261213-044028-ahrav_tod_112` confirmed it as C4 at high: the line `formal: kani-i3 kani [y] : FAIL "i3:
settled wait refuses every move"` at status 1 answered 1, and `formal: kani-i3 kani [y]  : pass` at status 0
answered 0. The decision panel's seats named one change, which the campaign's lead took.

The launcher's third text adds one check and changes nothing else of its behavior. Ahead of reading the verdict
it takes the text between the first `] ` of the runner's line and the first `: ` behind it, the field that holds
the tools' versions, and ends with status 2 unless that text holds a character outside the class `[:space:]`:

```sh
case ${verdict%%': '*} in *[![:space:]]*) ;; *) exit 2 ;; esac
```

The line stands behind `verdict=${line#*'] '}`, so the field and the verdict are cut at the same separator. The
text has 20 lines, the bound `sh_max_lines` of `languages.toml`, and stays POSIX sh. Its sha256 moves from
`e874092850697f5815b95a86517cdd3d2ae0ad8754f23899f6feee7ff8f7c095` to
`35a2355bbff648a9fbce55784979a37a68e5e7a1f081f76a99f28ceedbe166df`.

The retained test `crates/xtask/tests/launcher.rs` holds the change under `sh` and under `sh -e`: the runner's
own pass line and its FAIL line with the detail `"i3: settled wait refuses every move"`, each with the versions
field empty and each with it a single space, give 2 at the statuses 0 and 1 with the runner's line on standard
output. On the second text three of the four answered 0 or 1; the empty field with the pass line answered 2
there as well, since no later `: ` stands behind `: pass`. Every case of the file that passed on the second text
passes unchanged on the third. The check holds that the field is present; the runner's probe and its rules 3
and 4 judge the versions it names. The published companion issue keeps the earlier text, and no other contract
file changes.
