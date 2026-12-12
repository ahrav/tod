# The harness file holds three harnesses around the rows' fixed blocks
Area: Formal evidence

All three harnesses stand in `crates/tod-core/src/proofs.rs`, declared by the two lines `#[cfg(kani)]` and
`mod proofs;` at the end of the core's root module, so the ordinary build never compiles the file and
`cfg(kani)` stands in source on that one declaration. The core's manifest holds the one lint entry
`unexpected_cfgs = { level = "warn", check-cfg = ['cfg(kani)'] }`, so clippy accepts the `cfg`. No `kani` crate
is declared and no production crate gains a dependency.

- `kani_i3_wait_settles_once` holds the block of row `i3-wait-settles-once` and its 7 covers. It calls
  `machines::wait` once with both states symbolic, so the rule holds for every pair of states, self-pairs
  included. A refused move returns no new state, so the rule extends to every sequence of calls in which each
  `Ok` result becomes the next call's source state and an `Err` leaves the source state unchanged; that step is
  an inference from the one-call check, which the run itself does not cover. Two settlers that read the same
  stored `Open` wait rely on the version guard of the wait's put, as the row's limits below state.
- `kani_i2_operation_identity`, under `#[kani::unwind(75)]`, holds the blocks of rows `i2-operation-identity` and
  `i2-operation-state`, 6 covers after the first and 2 after the second. The identity part compares two calls of
  `OperationId::encode` against the harness's own statement of one action and never calls the hash.
- `kani_i6_fencing` holds the block of row `i6-fencing` and its 6 covers: the successor of every 64-bit token,
  and `FencingToken::passes` on every pair of tokens, present or absent, and on the old token presented after one
  grant.

The wait and operation-state checks map a symbolic byte to a state themselves, and each harness states its own
predicates, so the prover adds no derive and no predicate to production code and the oracle stays apart from the
code. A harness calls pure functions of
the core and no port and no kernel verb. The file holds two `kani::assume` calls, both on the text lengths of the
identity part, no stub and no should-panic attribute. The proof attribute stands on its own line, and no other
function or module name holds one of the three harness names, since the prover's filter matches by substring.
