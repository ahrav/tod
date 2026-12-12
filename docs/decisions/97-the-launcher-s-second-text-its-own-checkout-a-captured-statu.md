# The launcher's second text: its own checkout, a captured status and the lane's line
Area: Formal evidence

This entry replaces, for `verification/judges/formal.sh` alone, the text that "The launcher refuses a bad call
and keeps its own checkout" records; every other line of that entry stands. The delta round of the review panel
on the first ticket's launcher found three defects that only a running runner reaches. C2: its `cd` resolved
`..` logically, so a call through a directory link from a second checkout started the runner in that checkout.
C3: under `sh -e` or `SHELLOPTS=errexit` a nonzero status of cargo ended the launcher before its `case`, so a
status such as 101 passed through. C1: a status 1 of cargo or of the toolchain proxy, with no line of the
runner, read as a failed row. A local review asked that the launcher refuse a row id that begins with a dash
as an input rule, as the plan's entry has it; the earlier launcher passed such an id to the runner, which
read it as a row id behind `--row` and refused it as a row no lane judges, with status 2.

By the decision panel's ruling `ask:c9-launcher-bytes` of 2026-12-12 (its fifth round, two seats of three),
which the campaign's lead carried, the launcher takes a text of 19 lines. It refuses a row id that begins with
a dash; it names the lane of each row the runner judges (`kani-i2` for both i2 rows, `kani-i3`, `kani-i6`, and
`model` for the three model rows, which no lane judges at this head); it enters its own checkout with `cd -P`;
it captures the runner's status inside the command substitution and keeps trailing line ends, so errexit
reaches the final `case`; and it prints the runner's line back, ending at 2 where the print fails. It answers 0
only for status 0 with exactly one line `formal: <the row's lane> ... [...] ...: pass`, 1 only for status 1
with exactly one such line whose verdict is `FAIL` or starts `FAIL `, and 2 for every other end: another lane's
line, two lines, a blank line behind the line, an empty lane name, a status the line does not bear out, or a
line standard output does not take. Its sha256 moves from
`2c96fca8b2275a90478fd1276d18193c2b391a2184b153c856787522bb4b4547` to
`e874092850697f5815b95a86517cdd3d2ae0ad8754f23899f6feee7ff8f7c095`.

The retained test `crates/xtask/tests/launcher.rs` runs a copy of the launcher under `sh` with a stand-in for
`cargo` on `PATH`, in two checkouts where the second's `verification` is a directory link into the first. It
holds: a call through the link, absolute or relative with a logical `PWD`, starts the runner in the launcher's
own checkout with the arguments `xtask formal --row <id>`; the runner's statuses 0 with the pass line, 1 with
the FAIL line, 1 with no line, 2, 101, 127 and 143 give 0, 1, 2, 2, 2, 2, 2 under `sh` and under `sh -e`; a pass
line at status 1, a FAIL line at status 0 and no line at status 0 give 2; `--help`, `-x`, an empty id, no id and
two words give 2 without starting the runner; standard output on a full device under `sh -e` gives 2; another
lane's FAIL line gives 2 and the shared `kani-i2` line serves both i2 rows; a line that ends `: FAIL check: pass`
gives 2 at status 0 and 1 at status 1; a pass line followed by a blank line gives 2; and `model-code-link` with
the line `formal:  x [y] z: pass` gives 2 with the runner started. The same test fails on the earlier text.

Six limits stand. A link to the launcher file itself, with real directories around it, judges the checkout
that holds the link, since `dirname` reads the link's path; a link to a directory above it resolves, as the
retained test holds. Two runs that share a target directory share the prover's files, so a caller starts one
row's launcher at a time for a target directory, as the runner's decision file says. The judge's host runs the launcher in a checkout whose own alias names the runner, with no
foreign `cargo-xtask` ahead of it on `PATH` (C4). A caller that ends a lane signals the process group, since
the launcher runs the runner as a child (C5). A caller keeps the launcher's standard output open until it ends,
since under `sh -e` a closed pipe ends the shell by the signal. The print's failure is seen where the shell's
`printf` reports a write error: bash does, and a seat measured ksh93's builtin answering 0 on a full device. The
dissenting seat's line, `env printf` in place of `printf`, is listed for the file's next change. The published
companion issue keeps the earlier text, and no other contract file changes.
