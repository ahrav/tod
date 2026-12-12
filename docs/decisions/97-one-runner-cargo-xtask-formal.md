# One runner, `cargo xtask formal`
Area: Formal evidence

`cargo xtask formal` runs the three Kani lanes of the lane table in `crates/xtask/src/lanes.rs`, in this order,
and `cargo xtask formal --row <ledger row id>` runs the one lane whose entry lists the id; the launcher
`verification/judges/formal.sh` calls the second form. A later lane is appended to the table.

| Lane | Harness | Ledger rows | Covers |
|---|---|---|---|
| `kani-i2` | `kani_i2_operation_identity` | `i2-operation-identity`, `i2-operation-state` | 8 |
| `kani-i3` | `kani_i3_wait_settles_once` | `i3-wait-settles-once` | 7 |
| `kani-i6` | `kani_i6_fencing` | `i6-fencing` | 6 |

Each entry's tool is `kani`, its label `exhaustive-within-bounds`, its pinned tools `kani` and then `cbmc`. The
harness, the cover count, the command and the probe belong to the entry's tool, so an entry of another tool
holds its own and a later ticket changes no line of these three. A lane's command is the judge's bare command
`cargo kani --harness <name>`, run at the workspace's root: two directories above the script crate's manifest
directory, fixed at build time, so a run started in a crate's directory reads the root's scoping table.
Cargo reuses one build of the script crate across checkouts that share a target directory: a measured run
from a second checkout `b` with the target directory of `a` ran `a`'s binary, whose build-time directory names
`a`. The runner therefore refuses, with `formal: built in "<dir>", run in "<dir>"` (both in Rust's debug
escape) on standard error and status 2 before it reads its command line or starts any probe, a run whose
`CARGO_MANIFEST_DIR`, which `cargo run` sets to the invoking checkout's script crate, differs from the
build's as text; a rebuild of the script crate in the second checkout cures that refusal. A shared target
directory also shares the prover's build of the core and its model files, which the refusal does not
cover: a checkout whose verdict is to be trusted runs with a target directory of its own, for the runner
and for the bare command alike. A run of the binary itself, without `cargo run`, sets no `CARGO_MANIFEST_DIR`
and judges the checkout that built it, as the build-time root says. The command runs with `PWD` set to the
root, because the worker's `cargo-kani` wrapper starts its container in `PWD`, without `CLICOLOR_FORCE`, so a
caller's forced colour cannot put escape bytes into the lines the reader compares, and without the variables that `cargo run` sets for the script crate's binary
(`CARGO`, `CARGO_MANIFEST_*`, `CARGO_PKG_*`, measured on this toolchain) and that the toolchain proxy sets for
the `cargo xtask` call (`RUSTUP_TOOLCHAIN*`, `RUST_RECURSION_COUNT`), so the root's own toolchain file chooses
the toolchain, as for the bare command in a shell. The rest of the caller's environment stays, among it
`CARGO_HOME` and a caller's `CARGO_TARGET_DIR`, as for the bare command. The library path that `cargo run` prepends stays in the child's environment; the pinned Kani runs its
own toolchain, and run 1 (the full run of issue 97's list of runs, whose result the ticket's pull request
records) shows each lane's verdict equal to its bare command's on the aarch64 worker.

**The line.** Each selected lane prints one line, `formal: <lane> <tool> <label> [<bounds>; <N> covers]
<versions>: ` and then `pass`, `FAIL <detail>` or `UNRUN <cause>`. The claim prefix is rendered from the table
and the pins, `<N>` from the pinned count, and `<versions>` names each pinned tool as `<name> <version>`, or
`<name> unpinned`. A pass prints these three lines, which every later ticket keeps byte-equal:

```
formal: kani-i2 kani exhaustive-within-bounds [identity, every id, both tags, texts of 0 to 4 bytes, unwind 75, 2 assumptions; state, all 15 pairs; 8 covers] kani 0.68.0 cbmc 6.11.0: pass
formal: kani-i3 kani exhaustive-within-bounds [all 16 pairs, no loop, no assumption; 7 covers] kani 0.68.0 cbmc 6.11.0: pass
formal: kani-i6 kani exhaustive-within-bounds [every pair of 64-bit tokens and row presence, no loop, no assumption; 6 covers] kani 0.68.0 cbmc 6.11.0: pass
```

Standard output holds these lines alone. For a `FAIL`, and for an `UNRUN` that ran the command, the command's
captured standard output and then its standard error follow the lane's line on standard error.

**The verdict.** The first rule that holds decides; a line is a whole line of standard output. Before the
command: (1) a manifest breaks the scoping table's text rule, `UNRUN kani table: <path> line <n>`, or
`UNRUN kani table: <path> unreadable`, which is also the cause where the manifest is no regular file or a
link stands on its path below the root (the root canonicalized and joined with the path differs from the
joined path canonicalized), so on a checkout that no one writes during the run the text that rule 1 reads is the text that the prover reads. The root manifest holds the header `[workspace.metadata.kani.flags]`,
and a line of it that holds `kani` is that header, followed by `package = ["tod-core"]` and then by blank
lines alone up to a table header (a line whose first character other than a space or a tab is `[`) or the
file's end, since TOML keeps a key behind a blank line in the same table; a root manifest without the header
gives the line after its last; in the core's manifest such a line is the key `unexpected_cfgs` (spaces or
tabs around it) of the table `[lints.rust]`; a line of either manifest that holds a backslash
breaks the rule, since an escape in a quoted key (`\u`, `\U` or TOML 1.1's `\x`) spells `kani` without the
text, and so does a line that holds `"""` or `'''`, since a multi-line string can hold a header's text; (2) a pinned tool has no pin line, or its pin's version holds a byte 0, which reads as no pin,
`UNRUN no pin for <tool>`, with the tool `<tool> unpinned` on the line; (3) the
probe started and ended with status 0 and its standard output holds a byte 0, `UNRUN probe's standard output
holds a NUL byte`, or is no valid UTF-8, `UNRUN probe's standard output not UTF-8`, or the probe cannot start, ends nonzero or prints no version line of the tool,
`UNRUN <tool> absent`; (4) the version
line's version field, the first word behind the line's start and an optional `version `, is not the
pinned version, `UNRUN <tool> <the line>, pinned <version>`. After it, the run's
standard output and then its standard error are decoded strictly, and a stream that holds a byte 0 gives
`UNRUN command's <stream> holds a NUL byte`, and one that is no valid UTF-8 `UNRUN command's <stream> not
UTF-8`, where `<stream>` is `standard output` or `standard error`, with the run replayed; else a pure function of the pinned count, the exit status and the two streams: (5) a line that starts `CBMC appears to
have run out of memory`, `UNRUN` and that line up to its first full stop; (6) the command did not start, there
is not exactly one summary line `Complete - V successfully verified harnesses, F failures, T total.` with V, F
and T in decimal with no sign and no leading zero, V + F is
not T, the exit status is 0 with F above 0 or nonzero (a signal included) with F at 0, F is 0 with no line
`VERIFICATION:- SUCCESSFUL`, or F is above 0 with no line `Failed Checks: `, `UNRUN no complete run, exit <n>`,
where `<n>` is `none` for a command that did not start or that a signal ended; (7) F above 0, `FAIL` and the
text behind `Failed Checks: ` of each such line, joined by `; `; (8) T other than 1, `FAIL <T> harnesses matched`;
(9) the cover lines are not the one line ` ** N of N cover properties satisfied` of the pinned count,
`FAIL covers <K of M>, pinned <N>` from the first cover line, or `FAIL no cover line, pinned <N>`; (10) a check
block holds `- Status: UNREACHABLE` with a `- Location:` line that names a function of the harness file
(` in function proofs::`), `FAIL unreachable assertion <the block's description>`; (11) a line of either stream
starts `**** WARNING: Use --unwinding-assertions`, `FAIL unwinding checks off`; (12) else `pass`. A verdict of
rules 7 to 12 stands only where the run's own standard output passes rules 3 and 4 as the probe's does, since
the pinned Kani prints the probe's two version lines at the start of every run; else that rule's `UNRUN`
decides, and the run is replayed. The `UNRUN` of rules 5 and 6 keeps its cause.

The reader's lines were read on the aarch64 worker with the pinned tools: the success line, the summary line,
the cover line and the `Failed Checks: "<message>"` line of the red run (the mutant run of row
`i3-wait-settles-once` through the launcher, recorded in the ticket's pull request) stand in the forms above. The pinned
Kani prints a check's description with its literal's quotes doubled, `- Description: ""<message>""`, so a
rule 10 detail holds the message inside two pairs of quotes, and the stored case of rule 10 holds that form.
Three clauses are stricter than the ticket's table, each toward `UNRUN`, by the decision panel's ruling
`ask:c9-runner-stricter-rules` of 2026-12-12 (two seats of three; the campaign's lead ruled on the third): the
blank-line clause of rule 1; the backslash clause of rule 1, which the panel widened from `\u` and `\U` after a
seat measured that `[workspace.metadata."k\x61ni".flags]` holds neither, and that `cargo metadata` and the
TOML parser the pinned Kani locks both read keys under it into the prover's table; and the clause of rule 6
for a failure with no failed check listed, which the pinned Kani prints where the solver ended without a
result (`CBMC failed with status <n>`). The review of the pull request added five more, each toward `UNRUN`
and each with the lead's request `97-review-stricter-rules`: rule 1 requires the scoping table and grants
the core's exception to the key `unexpected_cfgs` of `[lints.rust]` alone; rule 4 counts `-` and `+` beside
the pin, so `0.68.0-rc.1`, `0.68.0-dirty` and `6.11.0+local` are off their pins, and round 2 of the review
narrowed it to the version field, so `CBMC 6.12.0 (expected 6.11.0)` is off its pin too (request
`97-review-round-2`), and round 2 added the refusal of a multi-line string delimiter in rule 1; rule 6 reads the summary's
counts only in their canonical decimal form; and the refusal of a binary another checkout built. Rule 1 reads
a table header after leading spaces or tabs as a table header in both manifests, as TOML does, so an indented
header ends the core's `[lints.rust]` too (the second round of the panel's ruling
`ask:c9-runner-stricter-rules`, which held the five clauses with every seat). Two more come from round 1's
C10 and C42, each toward `UNRUN` alone and with the decision panel as the fourth round of the same ruling:
rule 1 reads a manifest only as a regular file with no link on its path below the root, since a link that
resolves by the reading process's directory (`/proc/self/cwd/<file>`) showed the runner, started in a crate's
directory, a clean file while the prover, started at the root, read another; and rules 3 and 4 read the
lane's own run beside the probe, so a run whose version lines name other tools than the probe's gives no
`pass` or `FAIL`. Two more come from round 2's C14 and C27, each toward `UNRUN` alone and with the decision
panel as a further round of the same ruling: the runner decodes the probe's standard output and both streams
of the run strictly, since a lossy decode turned a byte that is no valid UTF-8 inside a marker the reader looks
for, such as the prefix of the unwinding warning, into other text, and the run passed with the marker unread;
and a probe's or a run's stream that holds a byte 0 reads `UNRUN`, and a pin whose version holds one reads as
no pin, since the reader copies a failed check's detail and the runner copies each pin into the lane's line,
and the launcher's shell drops a NUL byte from the line it captures; the runner prints no NUL on a lane's
line, so the launcher's capture changes nothing the runner wrote. A row id that no lane lists is printed in Rust's
debug escape (control characters as `\n`, `\r` or `\u{..}`, and `"`, `\` and `'` with a backslash), so the
refusal stays one line.

Rules 9 and 10 read check blocks line by line, so a check message that spans lines could end a block early.
Every assertion and cover message of the harness file stands on one line, and a unit test of the crate reads
the harness file and fails a string that spans lines or holds a `\n` escape; messages of the code the
harnesses call stand outside that test.

A `FAIL` says that the run completed and its result differs from a pass. It decides the row's property only
where it is rule 7's and its detail holds the row's assertion message, from the `Failed Checks:` line, as
the red run's does; `FAIL unreachable assertion` leaves the property undecided even where its description
holds that message; another detail, such as an
unwinding assertion, another cover count or two matched harnesses, leaves the property undecided.

**Status.** 1 where a lane is `FAIL`; else 2 where a lane is `UNRUN` or the command line is refused; else 0.
`--row <id>` ends with its lane's status. An id that no lane lists prints `formal: no lane judges the row <id>`
on standard error and ends with status 2 before any probe; any other form (`--record`, an unknown word, `--row`
with no id, no `formal`) prints `usage: cargo xtask formal [--row <ledger row id>]` and ends with status 2.
PR1b's records ticket admits `--record` and adds each lane's file set with the digest record.

**No time limit.** The runner sets none: a hung tool holds its caller, and a caller that ends a lane signals
its process group. **One run at a target directory at a time.** Two runs that resolve to one target
directory share the prover's build and model files under it: two calls of the launcher for the two `i2` rows
at one root, or two checkouts under one `CARGO_TARGET_DIR` or `build.target-dir`, and a bare `cargo kani` in
either. A caller starts one run at a target directory at a time, and keeps the prover's outputs of one
checkout apart from another's; the runner takes no lock.
**A still checkout.** Rule 1 reads the two manifests once for each lane, before the probe; cargo and the
prover open them, the harness file and the core's sources by path afterwards, and the runner neither locks
them nor reads them again. A caller keeps the checkout unwritten while a lane runs; a change between rule 1
and the prover's read is outside what a lane's line says, and the records ticket of this increment adds each
lane's file set with the digest record. The results keep the labels, bounds, assumptions and limits of "Results of the four Kani
rows": every lane's pass is `exhaustive-within-bounds` within its row's bounds and under its row's assumptions,
and none is a proof of the property in general.
