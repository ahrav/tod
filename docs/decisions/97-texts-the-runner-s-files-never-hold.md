# Texts the runner's files never hold
Area: Formal evidence

No file under `crates/xtask/` or `verification/` holds a line with the prover's proof attribute, in code, a
comment, a string or a stored case: `reach.py` reads every Rust file that matches the `holds` pattern of the
entry `Kani harness` in `verification/artifact-maps.json` as a harness, and a harness outside the subject list
makes it refuse the tree. No `.rs` file of the script crate holds the text of the prover's `cfg`, which
acceptance criterion A1 of the enrollment specification (issue 75) keeps on the core's one `mod` line: the tests of the scoping table's text rule read the two real manifests
through `include_str!`, so the core's lint entry is spelled in its manifest alone. So the stored case of a run
that did not complete is a build error with no summary line, never the prover's line about a missing harness,
which holds the attribute's text.
