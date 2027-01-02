# Results of the four Kani rows
Area: Formal evidence

Each result carries the label `exhaustive-within-bounds`: the prover checked every input inside the row's
bounds, under the row's assumptions, and says nothing outside them. None is a proof of the property in general.
Tools: Kani 0.68.0, CBMC 6.11.0, Kani toolchain `nightly-2026-08-21`, workspace Rust 1.100.1, on the aarch64
worker. Each run is the judge's bare command `cargo kani --harness <name>` at the workspace's root, which exited 0
and printed `VERIFICATION:- SUCCESSFUL`, `Complete - 1 successfully verified harnesses, 0 failures, 1 total.` and
the cover line, with no unwinding failure and no assertion of the harness file reported unreachable.

- **`i3-wait-settles-once`**, `kani_i3_wait_settles_once`: `7 of 7 cover properties satisfied`, 3.7 s of wall
  time. Bounds: two independent symbolic bytes mapped to all 4 × 4 pairs of wait states, self-pairs included;
  one call of `machines::wait`, no setup transitions, no loop or unwind override. Assumptions: no `kani::assume`
  call; the assertion assumes no caller or store behavior. Limits: all three kernel callers pass `Open`, either
  in a wait just built or after a test or filter of the stored wait, and write only on `Ok`, so no caller
  reaches a refused move from a settled state. Two settlers that read the same `Open` row rely on the version
  guard of the put, which the store's suite checks for an ignored wait version; the sealed first-settlement case
  is sequential, and no sealed case exercises that race. The 16-pair unit test already catches the changed
  edges.
- **`i2-operation-identity`** and **`i2-operation-state`**, one invocation of `kani_i2_operation_identity` under
  `#[kani::unwind(75)]`: `8 of 8 cover properties satisfied`, 34.1 s of wall time, 28.9 s of it verification.
  The identity part's label is `exhaustive-within-bounds` for the stream, not the digest.
  Bounds: two calls of `OperationId::encode` over all 128-bit ids, both `serves` tags, each of four text lengths
  0 to 4 and every byte, a stream of at most 74 bytes; and one call of `machines::operation` over all 3 × 5 pairs
  from `Unknown`, `Confirmed` and `Failed`. Assumptions: exactly two `kani::assume` calls, both on the text
  lengths, and neither restricts ids, tags, content, equality or edges; for the digest, `derive` hashes exactly `encode`'s stream and BLAKE3 gives different digests for the
  compared different inputs, a trusted premise and no result of the run. Limits of the identity part: texts
  above 4 bytes stay outside the check (the real bounds are 64 and 256 bytes); no hash call and no real attempt,
  worker or payload, and those last inputs do not enter the signatures; `digest_follows_the_recorded_encoding`
  pins version 1 at two inputs, one goal and one finding, with a 256-byte destination; no claim for longer texts
  or for the kernel's choice of arguments. Limits of the state part: the row starts at a stored source state and sees neither the
  delivery's classification nor the mark. No kernel verb calls `machines::operation` from `Unknown` to
  `Dispatched` or to `Failed`. A receipt or lookup can settle `Unknown` to `Confirmed` through `store_outcome`.
  The mark refuses `Unknown` in its own match; a send again from `Dispatched` after an empty lookup keeps the
  state and makes no machine call. The 25-pair unit test already catches the added resend edge, and a mark that
  sends from `Unknown` failed the sealed takeover case on 12 of 16 seeds tested. The shared invocation carries
  the identity part's encoding limits.
- **`i6-fencing`**, `kani_i6_fencing`: `6 of 6 cover properties satisfied`, 3.8 s of wall time. Bounds: every
  pair of 64-bit tokens, the stored token present or absent, and the presented token's successor as the stored
  token after one grant; one successor and one fence call per path, no loop or unwind override. Assumptions: no
  `kani::assume` call; `FencingToken::new` starts at 0 and accepts every `u64`. Limits: no transaction or commit
  is seen, and the earlier-token check is derived, composing the equality rule with the successor. That the
  store's commit check judges the fence against the stored token before any put rests on the port's suite;
  inside a kernel commit that puts or checks the task, the task's version expectation guards the write too.
  In the enrollment's fault study, dropping the fence of `register_wait` and `mark` alone failed no test; the sealed invariant 6 case caught a bad
  store comparison through a fence-only commit's error, not through an applied stale write. `bind` puts the
  initial token under an absent expectation and later kernel puts keep the token read or store its successor
  under the version read, while an unfenced store put can lower a token.

The run of `kani_i2_operation_identity` also lists nine unreachable checks, each inside the prover's library or
the standard library (pointer offsets, an alignment test, a formatting constructor, `abs_diff`), and three
unsupported-construct checks there (`same_allocation`, `Location::caller` and the non-unwinding panic path), each
with status `SUCCESS`; no check of the harness file is unreachable.

The three first green runs took 41.6 s of wall time in sum. That sum is an estimate of what one full run of the
three Kani lanes costs on this worker: it adds three single bare-command runs, each timed from its start to its
exit, and leaves out the runner's own build and probes, which land with a later ticket. At `04db96b`, the commit
that answers the pre-PR reviews, the three commands printed the same lines in 5.3 s, 34.2 s and 3.8 s, 43.3 s in
sum, and every mutant run below was repeated there with the same verdict.

Each owed mutant ran in a scratch copy of the tree under the row's bare command. Six ended with status 1,
`VERIFICATION:- FAILED` and the row's message among the failed checks: the settled wait that accepts a cancel and
the `Open` arm without `Cancelled` (invariant 3); the omitted field length and the finding's field that takes the
task's id (identity); `Unknown` that accepts `Dispatched` (operation state); `<=` in `passes`, with both
`i6: fence requires present equal token` and `i6: earlier token fails after one grant`. The seventh owed mutant,
`checked_sub(1)` in `successor`, no longer compiles: the task engine port's constant for the first grant
evaluates `FencingToken::INITIAL.successor()` at compile time and panics, and a mutant that breaks the build
counts for nothing. The sheet's two further mutants of the same clause, `Some(self.0.wrapping_add(1))` and the
unchanged grant `Some(self.0)`, each ended with status 1 and `i6: successor is the next value or none at
maximum`, so the clause's assertion turns red under a change that compiles. By the ruling of the campaign's
lead of 2026-12-11, the clause's owed red run is the sheet's next mutant of the same clause, `wrapping_add(1)`,
with `Some(self.0)` beside it, and the first mutant's build failure stands recorded with its cause; no contract
file changes.
