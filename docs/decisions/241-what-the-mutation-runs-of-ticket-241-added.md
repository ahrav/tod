# What the mutation runs of ticket 241 added
Area: Invariant tests

The mutation stage of this ticket ran cargo-mutants 27.1.0 with `.cargo/mutants.toml` over the lines of the
ticket's diff against `7ca134c7`, each mutant judged by the tests of its own package, and planted 25 defects by
hand, one build each. The run figures stand in the pull request's text. This entry records the two cases the
stage added, the one mutant that passed, and the forms the tool generated no mutant for.

**The two cases.** Both stand in `crates/tod-kernel/tests/acceptance_p5_model.rs`. Each answers a hand plant
that passed all 700 cases of `tod-kernel`.

- `a_provider_call_refuses_a_task_that_moved_under_its_quote`: a peer moves the task to another scope behind
  the last read of `request_position`. `provider_call` returns `Contended`, tries no commit and puts no blob,
  and neither scope's spend row takes a hold. The plant passed `None` as the placement to `reserve_placed`.
  Under it the call takes a hold in the other scope, puts the body and settles at nothing.
- `a_provider_answer_behind_a_failed_settle_is_charged_its_hold_which_stands`: the settle's read of the spend
  row fails once. The answer is stored and released, `charge` is the hold's amount, the hold stands and the
  call makes four commits. The plant settled a second time behind `Turn::close`. Under it a fifth commit
  settles the standing hold.

**The mutant that passed.** `|` read as `^` in `conformance_forward`, at `(u128::from(run) << 16) | draw`. The
low 16 bits of the shifted run are zero and each draw is below 65,536, so the two operators give one value for
every run. The configuration takes no entry for it, by "Report equivalent mutants in the raw count".

**The forms the hand plants cover.** On this ticket's lines the tool replaced function bodies and binary
operators. The hand plants cover the entries of `ENDS` in `request_position` and in the request commit, the
order of the reservation, the request commit, the send and the settle, the placement argument of
`reserve_placed`, and the settle on each path of `Turn::close`.
