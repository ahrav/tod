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
directory, fixed at build time, so a run started in a crate's directory reads the root's scoping table. The
command runs with `PWD` set to the root and without the variables that `cargo run` sets for the script crate's
binary (`CARGO`, `CARGO_MANIFEST_*`, `CARGO_PKG_*`, `CARGO_CRATE_NAME`, `CARGO_BIN_NAME`,
`CARGO_PRIMARY_PACKAGE`) and that the toolchain proxy sets for the `cargo xtask` call (`RUSTUP_TOOLCHAIN*`,
`RUST_RECURSION_COUNT`), so the root's own toolchain file chooses the toolchain, as for the bare command in a
shell. The library path that `cargo run` prepends stays in the child's environment; the pinned Kani runs its
own toolchain, and run 1 shows each lane's verdict equal to its bare command's on the aarch64 worker.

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
`UNRUN kani table: <path> unreadable`. In the root manifest a line that holds `kani` is the header
`[workspace.metadata.kani.flags]`, followed by `package = ["tod-core"]` and then by blank lines alone up to a
table header or the file's end, since TOML keeps a key behind a blank line in the same table; in the core's
manifest such a line starts with the key `unexpected_cfgs`; a line of either manifest that holds a backslash
breaks the rule, since an escape in a quoted key (`\u`, `\U` or TOML 1.1's `\x`) spells `kani` without the
text; (2) a pinned tool has no pin line, `UNRUN no pin for <tool>`; (3) the
probe cannot start, ends nonzero or prints no version line of the tool, `UNRUN <tool> absent`; (4) the version
line holds no whole token of the pinned version, `UNRUN <tool> <the line>, pinned <version>`. After it, a pure
function of the pinned count, the exit status and the two streams: (5) a line that starts `CBMC appears to
have run out of memory`, `UNRUN` and that line up to its first full stop; (6) the command did not start, there
is not exactly one summary line `Complete - V successfully verified harnesses, F failures, T total.`, V + F is
not T, the exit status is 0 with F above 0 or nonzero (a signal included) with F at 0, F is 0 with no line
`VERIFICATION:- SUCCESSFUL`, or F is above 0 with no line `Failed Checks: `, `UNRUN no complete run, exit <n>`,
where `<n>` is `none` for a command that did not start or that a signal ended; (7) F above 0, `FAIL` and the
text behind `Failed Checks: ` of each such line, joined by `; `; (8) T other than 1, `FAIL <T> harnesses matched`;
(9) the cover lines are not the one line ` ** N of N cover properties satisfied` of the pinned count,
`FAIL covers <K of M>, pinned <N>` from the first cover line, or `FAIL no cover line, pinned <N>`; (10) a check
block holds `- Status: UNREACHABLE` with a `- Location:` line that names a function of the harness file
(` in function proofs::`), `FAIL unreachable assertion <the block's description>`; (11) a line of either stream
starts `**** WARNING: Use --unwinding-assertions`, `FAIL unwinding checks off`; (12) else `pass`.

The reader's lines were read on the aarch64 worker with the pinned tools: the success line, the summary line,
the cover line and the `Failed Checks: "<message>"` line of the red run stand in the forms above. The pinned
Kani prints a check's description with its literal's quotes doubled, `- Description: ""<message>""`, so a
rule 10 detail holds the message inside two pairs of quotes, and the stored case of rule 10 holds that form.
Three clauses are stricter than the ticket's table, each toward `UNRUN`, by the decision panel's ruling
`ask:c9-runner-stricter-rules` of 2026-12-12 (two seats of three; the campaign's lead ruled on the third): the
blank-line clause of rule 1; the backslash clause of rule 1, which the panel widened from `\u` and `\U` after a
seat measured that `[workspace.metadata."k\x61ni".flags]` holds neither, and that `cargo metadata` and the
TOML parser the pinned Kani locks both read keys under it into the prover's table; and the clause of rule 6
for a failure with no failed check listed, which the pinned Kani prints where the solver ended without a
result (`CBMC failed with status <n>`).

A `FAIL` says that the run completed and its result differs from a pass. It decides the row's property only
where its detail holds the row's assertion message, as the red run's does; another detail, such as an
unwinding assertion, another cover count or two matched harnesses, leaves the property undecided.

**Status.** 1 where a lane is `FAIL`; else 2 where a lane is `UNRUN` or the command line is refused; else 0.
`--row <id>` ends with its lane's status. An id that no lane lists prints `formal: no lane judges the row <id>`
on standard error and ends with status 2 before any probe; any other form (`--record`, an unknown word, `--row`
with no id, no `formal`) prints `usage: cargo xtask formal [--row <ledger row id>]` and ends with status 2.
PR1b's records ticket admits `--record` and adds each lane's file set with the digest record.

**No time limit.** The runner sets none: a hung tool holds its caller, and a caller that ends a lane signals
its process group. The results keep the labels, bounds, assumptions and limits of "Results of the four Kani
rows": every lane's pass is `exhaustive-within-bounds` within its row's bounds and under its row's assumptions,
and none is a proof of the property in general.
