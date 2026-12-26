# The word peer stands behind the feature runner-child in one file
Area: Sessions

`tod peer` speaks the child-process runner's wire to its host. That wire is
`tod_runner_child::wire::{request_frame, read_reply}`, and one source file of `tod` names it:
`crates/tod/src/peer/host.rs` (KTD21 of #509). Under the feature `runner-child` the file builds the host side from two
streams and runs the loop on the process's standard streams. In a build without the feature its twin answers the word
with `tod peer: this build holds no child-process runner` and the failed status. The feature stays outside the default
features. The loop, the document's check, the launch and the parse of the word compile in every build and name no item
of `host.rs`.

**The landed sentences this decision narrows.** Both stand in
`220-load-concurrent-is-the-binary-s-first-command-that-steps-a-w.md`, which keeps its bytes.

- "No command of the binary calls `descriptors::child_runner` or builds a `ChildRunner`, which holds #72's rule S12 for
  the binary's commands (R11 of issue #209); the source names the runner in `src/descriptors.rs` alone." Narrowed: the
  source names the runner in `src/descriptors.rs` and in `src/peer/host.rs`.
- "The case `no_command_names_an_item_of_the_child_process_runner` of `crates/tod/tests/serve.rs` is a literal source
  check over the whole text of every source file of `tod`, those on the path of `load` among them: no file but
  `src/descriptors.rs` holds the strings `tod_runner_child`, `ChildRunner`, `child_runner`, `runner-child` or
  `runner_child`, and no file but `src/lib.rs` holds `descriptors::` or `mod descriptors`." Narrowed: no file but those
  two holds one of the five strings. The case compares the whole list, so a third file turns it red.

**What stays true.** No default build holds the runner: no default feature and no required feature of the binary reaches
`runner-child`, and the cases of `crates/tod/tests/features.rs` hold it unchanged. No command of any build calls
`descriptors::child_runner` or builds a `ChildRunner`: `tod peer` is a runner's child and starts none.

**Who judges the test variable for the link.** The real hosting, `LinkProcess`, hands the link the variable at `1` with
no read of its own, so the link admits every session that it starts. The caller that builds a `LinkProcess` owes the
read. `main` is that caller in the binary, and builds one only where `in_test` holds.

**The cases stand in the target `start`.** It stays the one test target whose required features reach the runner. Its
table gains the binary's four features, since its cases run the built binary. The gate's command keeps its words, and
the guide's sentence on it changes. The gate's two nextest commands for the package `tod` build that binary with two
feature sets at one path, so they run one after the other in one target directory, never at one time. Beside a run of
the other command, a case of `start` can meet the build with no runner, and the case of `tests/session.rs` that reads
the fixed line of a build with no runner can meet the build that holds one.

- Old: "`cargo nextest run -p tod --features runner-child --test start`, the case of the child-process runner's
  descriptor check, whose feature no default build of `tod` holds"
- New: "`cargo nextest run -p tod --features runner-child --test start`, the cases behind the feature `runner-child`,
  which no default build of `tod` holds: the child-process runner's descriptor check, the loop of `tod peer` and the
  wired cases of a session"

**What was weighed.** The feature back among the default features would end the decision that took it out (#220). A
second gated test target would need a second command of the gate. The wire module in a place that both crates share was
not taken: the test files of the runner crate use the module, and a second home would turn false the sentence "A frame
of `tod-runner-child`'s `wire` is five header bytes and a body." of
`83-the-child-process-runner-s-frame-its-faults-and-its-strict-d.md`. A second source file that calls the wire
outside the runner crate, beside `peer/host.rs`, brings that course back.
