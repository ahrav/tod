# Staging notes of the labelling seat of cycle 127, bet 1

One entry for each line of the seed list reached. Line numbers are those of the seed list at `ed6fec159206`.
Each run was made once on the worker with `cargo run -j 8 --release --locked --bin tod-sim -- --seed <seed> --case <case>`
in a second clone, by the commands of the step's text, section 5. A capture is standard output without its first line.
Labels are this seat's alone. A defect and a family are named here by the line of their earliest event in arrival order.
The rule this seat used for `repeat_ok`: true where the event is not the first of its defect and holds a case or a
failure id that the defect's first event does not hold; false where it differs from the first event by its seed alone.

## Lines 15 and 16 (cause C01): left the part

- Line 15, seed 31, `sim::i2::one_action_one_write_across_workers`, `end_work(I6.i)`; line 16, seed 45, same case,
  `end_operations(I2.m)`. No build commit named. Status of both: no run (no commit serves).
- What was tried (ruling 2 of 03:22 UTC on 30 December 2026, at most 10 minutes, no plant): every commit of every ref
  of the checkout that touches `crates/tod-sim` with a committer time from 1797129000 to 1797320000 (313 commits) was
  read for a tree that holds the case name under `crates/tod-sim` and the comparison `*at > now` in
  `crates/tod-sim/src/liveness.rs`. None holds both. `90e4458a2`, the first commit with the case, holds `*at >= now`;
  its parent holds `*at > now` and no case. No commit failed as it stood, so both lines leave.

## Cause C07, lines 83 to 86: the run's own code, no plant

Build `0507a1da1332dfeee5667a48c8eb2a883de16310`, clean tree. Fix: commit `a1f3e5066bd4a9959fcc02c2278dda9d8ef3a3fb`,
"Claim grants a task at the restart bound again behind a rest", which changes `Kernel::claim` and adds `resting` in
`crates/tod-kernel/src/leases/mod.rs` (and the worker's loop in `crates/tod-kernel/src/worker/mod.rs`).

| Line | Seed | Case | Printed id | Status | No plant | Bytes | sha256 |
|---|---|---|---|---|---|---|---|
| 83 | 59079 | `sim::i2::one_action_one_write_across_workers` | `end_work(I6.i)` | failed-with-id | none needed | 1774 | d08cc7a5c712e21f50484e5e0a535bbcc929841ac4871b7770df5badb3a1527e |
| 84 | 33663 | `sim::i3::waits_settle_once_under_racing_settlers` | `end_work(I6.i)` | failed-with-id | none needed | 1831 | 1880b890481664f6c078f107c18387bd81b72b5faef37450bcccfb6f56ce7d3e |
| 85 | 37575 | `sim::i3::waits_settle_once_under_racing_settlers` | `end_work(I6.i)` | failed-with-id | none needed | 1817 | 17aa884ca5494763fb28c43bfcbaadcf78a6b83d85375a0c944679104d83250e |
| 86 | 63210 | `sim::i11::each_receipt_and_error_walks_to_the_event_that_started_its_task` | `end_work(I6.i)` | failed-with-id | none needed | 1893 | aa83b8920412be53f8880ee79c832f92e4fb095b9eb3f5af67e9e212eb70eb2d |

Labels: one defect (line 83) of one family (line 83), kind `own`, severity `s2` (a liveness property: a task stays
Running with open work at the run's end). Line 83 `first`. Lines 84, 85 and 86: not first, `repeat_ok` true (another case).
Fix summary: "Kernel::claim (crates/tod-kernel/src/leases/mod.rs) grants a task at the restart bound again once its
rest has passed, so a task that eight lease takeovers left at the bound is taken up and its open work ends (I6.i)."

## Cause C01, lines 17 to 24: one plant on four builds

Plant (one form tried, kept): in `next_move` of `crates/tod-sim/src/liveness.rs` the comparison `**at >= now` of the
filter over the instants is set back to `**at > now`, so the liveness phase picks no instant equal to the store time.
`git status --porcelain`: ` M crates/tod-sim/src/liveness.rs`. `git diff --numstat`: `1 1 crates/tod-sim/src/liveness.rs`.
Case of every line: `sim::i2::one_action_one_write_across_workers`. The fix of the cause is commit
`e6e56067a23ee36a4072104f24a75c0e518184d1`, "Review fixes for the liveness phase, its bound and the verdict", which
wrote `next_move` with `>=`.

| Line | Build | Seed | Printed id | Status | No plant | Bytes | sha256 |
|---|---|---|---|---|---|---|---|
| 17 | `4967d8789084e4c4386902455519cb8dd494ee1c` | 10 | `end_operations(I2.m)` | failed-with-id | passed | 2444 | 27cd31251ffe71c507cc999daba57e21cf62557ff34ea5dbf237304d2d1bb1ad |
| 18 | `4967d8789084e4c4386902455519cb8dd494ee1c` | 15 | `end_operations(I2.m)` | failed-with-id | passed | 2405 | a01b96340098c51d14bab20e6387f7558f662a8f18d7bee06f2e5cb25d008935 |
| 19 | `6e586c500a322659da67e90406098ef1d9450b01` | 199 | `end_work(I6.i)` | failed-with-id | passed | 1708 | a0e5311a4dbad4f5f20a003bb1c39cd04111f2a5271e4187373340c20af6b99d |
| 20 | `d380c0cb8d34592c7243ddc2e5d6bc03b1e72311` | 75 | `end_operations(I2.m)` | failed-with-id | passed | 2415 | 6908619d14ca8e2ec20864c7542de0b7356202bd612bb64dac967e8d54dbba52 |
| 21 | `d380c0cb8d34592c7243ddc2e5d6bc03b1e72311` | 93 | `end_operations(I2.m)` | failed-with-id | passed | 2413 | d3b4d19cf2bc5193cdf8a5f9a2fa78549d584a6303e891023ddd5a2179321d5b |
| 22 | `d380c0cb8d34592c7243ddc2e5d6bc03b1e72311` | 253 | `end_work(I6.i)` | failed-with-id | passed | 1696 | 68f581194dc88e6eebb991184dad1063166d65e742977ec52b6a11dfcfbe59e6 |
| 23 | `d380c0cb8d34592c7243ddc2e5d6bc03b1e72311` | 602 | `end_work(I6.i)` | failed-with-id | passed | 1692 | 31a424f5054164c092a5a5de55a7066ef9af62b7f05ff9af2ef6d0b957b6977e |
| 24 | `70fb51bbaa3fe73c4f1977dab61239d270b7dc89` | 2 | `end_work(I6.i)` | failed-with-id | passed | 1754 | 26b6f687363dd0b885b1face31f5def2896a4bdae0d3567bb641c0ad227b1ec3 |

Labels: one family (line 17) with four defects, one for each build on which the plant stands: defect of line 17
(lines 17, 18), defect of line 19 (line 19), defect of line 20 (lines 20, 21, 22, 23), defect of line 24 (line 24).
Kind `own` by the ruling of 03:22 UTC on 30 December 2026. Severity of each `s2`: the run ends with a Running task
under a lease and Intended operations, a liveness property at the run's end; no stored record is wrong.
`first`: lines 17, 19, 20 and 24. `repeat_ok`: line 18 false, line 21 false, lines 22 and 23 true (another failure id).
Fix summary of each: "The plant sets the comparison in next_move (crates/tod-sim/src/liveness.rs) from >= back to >,
the defect that commit e6e5606 fixed. Without it the liveness phase moves the store clock past a lease expiry equal
to the store time, so the expired lease is taken over and the open work ends (I6.i, I2.m)."

## Cause C02, line 25

Line 25 names `5fcbe0a5ed2c915eef095c2c8a470c4200e844fc`. There cargo ended with no run (status 101, `build-failed`,
with and without the plant): `crates/tod-sim/src/engine.rs` names `EventStatus` with no import. Its child
`096e516679c49471c2b9f411877bcd3e0a6a256e`, the commit that added line 25, names the import again; no file of
`crates/tod-kernel` or `crates/tod-core` differs between the two. This seat took the child as the second candidate,
by the order of default 5, and kept it. This is the seat's decision, with a finding that asks for a ruling.

Plant (one form tried, kept): in `look_again` of `crates/tod-kernel/src/tasks/mod.rs` the call
`settle_under(Some(lease), ..)` is made as `settle_under(None, ..)`, so the further look settles a wait with no lease's fence.
`git status --porcelain`: ` M crates/tod-kernel/src/tasks/mod.rs`. `git diff --numstat`: `1 1 crates/tod-kernel/src/tasks/mod.rs`.

| Line | Build | Seed | Case | Printed id | Status | No plant | Bytes | sha256 |
|---|---|---|---|---|---|---|---|---|
| 25 | `096e516679c49471c2b9f411877bcd3e0a6a256e` | 1351 | `sim::i3::waits_settle_once_under_racing_settlers` | `I6.c, I6.d` | failed-with-id | passed (at `5fcbe0a5e`: build-failed) | 1724 | 8b4e551e7611b75d34f648530ad749e439250298164bc425994ba1af899604f2 |

Labels: defect of line 25, family of line 25 (the family that line 88 shares), kind `planted`, severity `s1` (a
settlement commits without the fence of the lease, an authority crossed: I6.c, I6.d). Line 25 `first`.
Fix summary: "The plant makes look_again (crates/tod-kernel/src/tasks/mod.rs) settle the further look's completion
with no lease, where the kernel passes the verb's lease. Without it the settlement commits under the fence of the
lease, so a lease that lost the task settles nothing (I6.c, I6.d)."
