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
