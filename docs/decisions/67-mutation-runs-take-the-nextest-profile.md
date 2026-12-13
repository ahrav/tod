# Mutation runs take the nextest profile
Area: Invariant tests

`.cargo/mutants.toml` sets `test_tool = "nextest"`, so a `cargo mutants` run tests each mutant's package under
the profile of `.config/nextest.toml`, as `cargo nextest run --workspace` does. Under `cargo test` the unmutated
tree fails in `tod-core`, where the first integrity binary is red by design, and a run whose baseline fails
tests no mutant and reports none missed. The file's `exclude_re` holds one pattern for each class of mutant
that yields the same value as the code, with the reason beside it. Its first entry is `|` replaced by `^` in the
intake spool's `connect`, which joins open flags of one bit each. A mutant that a test can tell from the code
gets a test and no entry.
