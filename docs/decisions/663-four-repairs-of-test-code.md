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

**Each writer of `each_end_of_an_operator_child_reads_as_its_status_or_its_fault` has a pipe that no earlier child has
open.** The case of `crates/tod-reference-reader/tests/reads.rs` plays six rows and one later answer through the pipe
`pipes/operator`. In the fifth row the output passes `OPERATOR_BOUND`, so the reader takes the bound and one byte and
kills the shell that it started. The shell's `cat` is a child of the shell, which the reader does not reap. It can live
on for a moment with the pipe open and take bytes of the sixth row's writer. The sixth row then reads fewer bytes than
its writer sent, and its verdict `Fault::Long` is lost.

The case unlinks the name `pipes/operator` and makes a new pipe there ahead of each writer. An earlier `cat` keeps the
pipe that it opened, and the name gives the new one. The stand-in's text, `OPERATOR_BOUND` and every expected value stay
as they were.
