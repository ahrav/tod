# The kernel's model is one Quint file
Area: Formal evidence

`quint/tod_kernel.qnt` models the kernel's verbs on one task, one wait and one operation across two workers, a
kill and a takeover (decision 6 of the first formal enrollment's specification, issue 75). `module tod_kernel`
holds the fixed lines of the ledger rows `model-i2`, `model-i3` and `model-i6`, the written definitions and the
witness predicates; `module main` holds `import tod_kernel.*` and the directed runs alone. One file gives the
exhaustive check under TLC and, unchanged, traces that name the action and the picks of every step, which the
model-to-code link of a later ticket reads; Quint's type checker and test runner judge the file before the
checker starts. The fallback, weighed and set aside: a TLA+ module under the same TLC with an action variable
kept by hand, which loses the type checker and the named picks.

The model's header cites three core files by path from the repository's root (`crates/tod-core/src/machines.rs`,
`crates/tod-core/src/records/operation.rs` and `crates/tod-core/src/records/values.rs`) and names everything
else in words, since the selection program reads each tracked path in an artifact's text as a file the artifact
names. The statements were written by the enrollment panel of the specification; the model around them was
written by this ticket's implementer, who wrote no statement.
