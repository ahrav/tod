# No JSON or YAML reader enters the script crate
Area: Formal evidence

The runner reads no ledger and parses no YAML. Each lane's ledger rows and its pinned cover count stand in the
lane table of `crates/xtask/src/lanes.rs`, and the pins come from a line scan of the project file, which "The
runner reads its pins from the project file and probes each lane's tools" states. A unit test of the crate finds each lane's rows in `verification/ledger.json` by a text
search and holds the lane's count equal to the row's `witness.expect` (`8 of 8`, `7 of 7` and `6 of 6 cover
properties satisfied`), and each Kani row in exactly one lane; the four harness rows of the ledger, found by their `kind`, are the
lane table's rows in both directions, and each row's text up to the next row holds one witness, so the table is the enforced copy of the
ledger's counts. A row that no lane lists, the three model rows and `model-code-link` at this head, is refused
with `formal: no lane judges the row <id>` and status 2, and no tool starts. The crate keeps no dependency.
