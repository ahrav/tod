# The effect-row case, the two acceptance cases and their witnesses
Area: Simulation rig

`tests/tasks.rs` of `tod-sim` holds the graded cases of the `tasks` scenario under `mod sim`, `mod acceptance
{ mod p10 }` and `mod witness`, and shares code with the graded file of the `burst` scenario through the library
alone. Each case calls `report::run_case` with its own libtest path and the seed of `seed::read_seed`, and fails
by its own assertion with the text that `run_case` returns; no test uses `#[should_panic]`.

- `sim::i2::one_action_one_write_across_workers`: effect rows at two destinations, the pair of goal-serving
  tasks and one or two finding-serving tasks, the first of them the cancel set of one; receipts late and twice, a
  request repeated with new bytes, and episodes 1, 3 and 4 (decision 11 of the specification).
- `acceptance::p10::every_word_at_once_passes_the_whole_oracle` enables the five words whatever the cohort, over
  the effect rows with all four episodes, and passes with every state and step function, the end conditions and
  the `commit_step` rule evaluated. It asserts no word, since some seed's schedule reaches none of a word's
  faults.
- `acceptance::p10::each_edited_value_is_rejected_by_exactly_its_clause` holds one edit for each of fifteen
  functions: the eight predicate functions of the specification, `i2_a`, which the core added beside them, the
  four end conditions and the two call rules. The clean values come
  from a store that the reference kernel wrote; each edit goes through `engine::evaluate`, and the case asserts
  the failure id, that every violation line names that clause, and that the failure text holds the seed, the
  words and both replay commands.
- `witness::dev_seeds_reach_every_witness` calls `report::sweep` over this file's cases with the oracle seed 0
  and asserts that nothing is missing or unequal.

The file's `plan` module checks the plan's sizes over seeds 0 to 63 and replays, with the oracle on, seeds
that failed while this ticket was built. The five seeds of that failure, 31, 45, 10, 15 and 199, stand in
`sim/seeds.txt`, where the gate's seed run replays them. Each failed
with `end_work` or `end_operations` where the liveness phase ended with the store clock on a stored lease
expiry; the liveness phase now counts an instant equal to the store's time
(`28-the-two-phases-their-loop-and-the-four-constants-of-the-live.md`), and each passes.

The role side counts its witnesses at the outcome through the slot context: row 3's `row3.again` (a request
made again with new bytes, answered `Ok`, for a row that had an operation) and `row3.successor` (a request or
a step answered `Ok` for a row whose operation was created before the lease was granted and whose payload names
another worker); `step.named_stored` (a step answered `Ok` that names a continuation stored ahead of it); row 4's
`row4.record_receipt` and `row4.reconcile` (the closing verb answered `Confirmed` after the cancel);
`goal_pair`; and `fault.receipt_again`, a receipt recorded again after `Confirmed` and answered `Confirmed`,
which stands for the destination that answers twice or late. A receipt recorded late, after a cancel, is row 4's
`record_receipt` counter and has none of its own.
