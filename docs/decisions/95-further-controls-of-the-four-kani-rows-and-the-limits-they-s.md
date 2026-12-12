# Further controls of the four Kani rows, and the limits they show
Area: Formal evidence

A second pass over the four rows at the commit `cd12540` asked of each assertion whether it reaches the inputs
its row names and whether it turns red when its line of the core is wrong. No statement, bound, cover or pin
changed, and no contract file. Tools as above, on the aarch64 worker; each figure is one run, and the three bare
commands ran twice on the unchanged tree first with the same lines (31.4 s and 31.6 s for
`kani_i2_operation_identity`, 1.2 s to 1.4 s for the other two).

- **Reach.** A scratch copy of the harness file with further covers behind the pinned ones had every one
  satisfied: all 16 pairs of wait states; all 15 pairs of the operation's row; for the identity part, equal keys
  of two goal calls and of two finding calls, the shortest stream of 66 bytes, streams of 74 bytes under equal
  and under different keys, and two calls that differ in the scope alone, the tag alone, the subject alone, the
  kind's bytes or length alone, the destination's bytes or length alone, and in one bit of the time part and of
  the draw part of an id; for the fence, equal tokens at 0 and at `u64::MAX`, the first and the last grant, and
  two tokens that differ in one high bit. `#[kani::unwind(74)]` fails the unwinding assertion and a 73-byte
  buffer fails a bounds check, so the run writes and compares a stream of 74 bytes.
- **Controls.** All fifteen mutants of the four sheets ran, the eight further ones included: fourteen end with
  status 1, `VERIFICATION:- FAILED` and their clause's message, and `checked_sub(1)` still fails the build, as
  above. 55 more changes of one or two lines, in `machines::wait`, in the result both machines share, in the arms
  of `machines::operation` for the three source states its row names, in `OperationId::encode` and the id bytes
  it reads, and in
  `FencingToken::passes`, `successor`, `new` and `get` each turn red the clause that speaks about the changed
  line. Each of the eight assertions fails under 4 to 23 of the 69 changes. Three of them pass every test of the
  workspace: a text at the bound that loses its last byte, a successor that skips one value among 2^64, and a
  finding that takes the task's id for one task in 256.
- **What the harnesses pass by their statements.** Eight changes of the encoding's layout keep it injective
  within the bound and pass the identity part: the version byte dropped or changed, the byte order of a length
  and of an id, the order of the two texts, a tag's value, a one-byte length and a length taken modulo 8. The
  tests refuse each, seven of them through `digest_follows_the_recorded_encoding` alone. Three changes of the
  `Intended` and `Dispatched` arms of `machines::operation` and one of `machines::task` pass, since no row names
  them; the unit tests of the machines refuse them. Five changes of how `derive` calls `encode` (no hashing,
  swapped texts, a fixed `serves`) pass the identity part, which never calls `derive`, and fail the unit tests.
  Four changes of how the store's commit check calls `passes` fail the store's suite; no harness calls the
  store. So the prover checks the functions themselves for every input in the bounds, and tests at chosen inputs
  check their two callers.
- **The identity row's bound, shown by a change that nothing refuses.** With the length prefix dropped for texts
  of 8 to 15 bytes, the kinds `abcdefgh` and `abcdefghi` with the destinations `ijklmnopq` and `jklmnopq` share
  one stream and one operation id, and both the bare command and all 313 tests pass. Two more changes of the
  same line pass both (a length of 8 written as 0, a length of 5 written as 4); their collisions need an empty
  destination or a control byte in a kind, values the types refuse. A scratch copy of the harness with texts of
  up to 8 bytes passes on the unchanged tree in 36.3 s of verification and turns all three red; up to 16 bytes
  it takes 64.3 s and up to 32 bytes 155.0 s. The row keeps its bound of 4, a frozen bound: a wider bound and a
  test over longer texts are asked of the campaign's lead for the next freeze. Until then the claim for texts
  above 4 bytes is the sheet's: none.
