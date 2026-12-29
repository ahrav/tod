# Four repairs of test code
Area: Invariant tests

Ticket 663 repairs test code, and no line that a program of the workspace calls changes. Each part below holds one
repair with its rule and its reason.

**A double of `tod-model-cli` that implements a port stands outside `src`.** A double is a type of a test that
implements a port to plant a fault. `tod-model-cli` is the adapter of the model access port. A reader that takes each
`impl <Port> for` below a crate's `src` as an adapter's claim also took the crate for an adapter of `Clock`, since three
doubles implemented `Clock` there. It then asked for the cases `conformance::clock::`, which the crate rightly lacks.

- `Probe` stands whole in `crates/tod-model-cli/tests/support/budget_doubles.rs`, which `src/budget.rs` loads as
  `doubles` by a `#[path]` at its top level.
- The blocks `impl Clock for Stepped` and `impl Clock for Appending` stand in
  `crates/tod-model-cli/tests/support/attempts_doubles.rs`, which `src/attempts/tests.rs` loads the same way. The two
  types and their other blocks stay in `src/attempts/tests.rs`, and the child module reads their private fields.
- Cargo makes no target of a directory below `tests/` that holds no `main.rs`, so both files compile only as modules of
  the library's own tests.

This command, run from the workspace's root, prints nothing while the rule holds for `Clock`:

    grep -rPzo 'impl\s+(?:[\w:]+::)?Clock\s+for' crates/tod-model-cli/src

The one port of the core that `src` implements is `ModelAccess`, by `ModelCli` in `src/lib.rs`. A new double of a port
in this crate goes to `tests/support/` in the same way.
