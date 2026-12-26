# What the mutation runs of ticket 547 added
Area: Invariant tests

The mutation stage of this ticket ran cargo-mutants 27.1.0 with `.cargo/mutants.toml` at `dd870af1`, each mutant
judged by the tests of `tod-kernel`, and planted 23 wrong builds by hand, one build each, judged by the 754 cases of
that package. The red cases of each plant stand in the pull request's text. This entry records the scope, the tool's
counts and the two cases that the plants added.

**The scope and the tool's counts.** The scope is the ticket's 43 changed production lines in `gate/mod.rs`,
`leases/mod.rs`, `tools/mod.rs` and `model/provider.rs`, and beside them `Kernel::attempt_with_conflict` with
`Kernel::attempt` of `lib.rs`, which hold the loop of the kernel's eight plans.

| Lines | Mutants | Caught | Missed | Timed out | Unviable | Missed over viable |
|---|---|---|---|---|---|---|
| the 43 changed lines | 7 | 3 | 0 | 0 | 4 | 0 of 3 |
| `Kernel::attempt_with_conflict` and `Kernel::attempt` | 5 | 3 | 0 | 0 | 2 | 0 of 3 |

**The two plants that no case failed.** Of the 23 plants, 21 turned a case red at `dd870af1`. The other two stand in
`worker/mod.rs`, outside the changed lines. In each, a seeking pass goes on behind a claim that answered `Paused` at
its last conflict, and still ends at a claim that answered `Paused` at a plan's own read of the store's row. Each
changes a count, so each has a case.

- *The page walk goes on to the next listed task.* At a page of one task the pass leaves a cursor behind that page, and
  the pass behind the resume claims the second task listed. At a page of two the pass makes a tenth get of the store's
  row. `acceptance::claim_bound::a_seeking_pass_ends_at_a_claim_that_a_pause_refuses_at_its_last_conflict` in
  `crates/tod-kernel/tests/acceptance_claim_bound.rs` turns it red. It requires nine gets, and the first task listed
  for the pass behind the resume.
- *The kept walk goes on behind the kept task.* The pass makes one more get of the store's row and one read of the
  claimable page. `acceptance::p5::a_kept_walk_ends_at_a_claim_that_a_pause_refuses_at_its_last_conflict` in
  `crates/tod-kernel/tests/acceptance_p5_loop.rs` turns it red. A run of the worker parks a task, its wait completes,
  and a pause commits ahead of the eighth commit of the task's claim, with a second task claimable. The case requires
  `Idle`, nine gets of the store's row and no read of the page.

**No plant equals the code.** With these two cases, each of the 23 plants turns at least one case red.

This entry ends no sentence of a landed file.
