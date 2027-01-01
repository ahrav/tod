# The SQLite record store's fence calls the proved comparison
Area: SQLite record store

This entry adds to `95-two-factorings-expose-the-rules-of-invariants-2-and-6-to-the.md`, which made the fence
comparison the function `FencingToken::passes` and gave it one record store as its caller, the in-memory one.

Both record stores now judge a commit's fence by `passes`: the in-memory store in `judge` of
`crates/tod-core/src/ports/record_store.rs`, and the SQLite store in `judge` of
`crates/tod-store-sqlite/src/store.rs`, which compared the two tokens with `==` before. The reason: the harness
`kani_i6_fencing` states invariant 6 about `passes`, and a deployed service commits through the SQLite store.
The behavior is the same, since `==` on two tokens and `passes` both compare their `u64` values.

The proof covers the comparison alone. The SQLite store's read of the task's row, the decode in `checked` and
the transaction around them rest on tests. A fence on an absent task answers `Fenced` in an arm of its own,
ahead of the call, and a row that `checked` refuses is damage at the guard.

`Kernel::fenced` of `crates/tod-kernel/src/leases/mod.rs` also compares the stored token with the lease's, ahead
of the commit, and that line stays. Its comparison decides which error a run reads; the commit's fence decides
whether a write lands.
