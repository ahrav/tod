# What the mutation runs of ticket 528 added
Area: Invariant tests

The mutation stage of this ticket ran cargo-mutants 27.1.0 with `.cargo/mutants.toml`, one mutant at a time, over
the lines of the ticket's diff against `f5f8abcf` in its nine production files, each mutant judged by the tests of
its own package. Of 32 mutants, 21 are caught, none is missed, none times out and 11 do not compile, before and after
the cases this stage added. The run figures stand in the pull request's text. This entry records those cases, the two
planted builds read as equal to the code, and what the tool generates no mutant for.

**The cases the stage added.** Both stand in the module `dead_holds_plants` of
`crates/tod-kernel/tests/acceptance_p5_takeover.rs`, over one run that leaves two dead holds. Each fails under one
planted build that passed every case of `tod-kernel` before it.

- `a_pass_s_second_settle_is_refused_where_the_lease_moved_behind_its_first`: a peer claims the task between the two
  settles of the successor's pass. The store refuses the second settle as `Fenced`, the first hold is settled and the
  second stands. The planted build gives the lease's fence to every settle of a pass but the second. Row H5 moves the
  lease ahead of a pass's one settle.
- `a_pass_ends_at_a_settle_whose_reply_was_lost_with_the_next_hold_standing`: the store applies the first settle and
  answers `Unavailable`. The pass ends there, the second hold stands, and the next start settles it. The planted build
  takes a failed commit of a settle as no settle and goes on to the next hold. Row H6 refuses the last hold's commit,
  and the case of the failed reads fails a read.

The module stands outside every judged prefix.
`528-a-run-s-start-clears-the-holds-that-dead-runs-left.md` gives the ruling and the command that runs its cases at a seed.

**Two planted builds read as equal.** Each passes every case of `tod-kernel`, and the configuration takes no entry
and no skip attribute for it, by "Report equivalent mutants in the raw count".

- The three end labels read in another order in `dead_charge`. `Turn::settle` is the one writer of an `output`,
  `fault` or `late-output` entry at a run's position, and each of its writes commits with the ids of the two other
  labels checked absent. A position that the kernel wrote holds at most one end entry, so the order of the reads
  changes no charge.
- No test for a hold of the run that starts. `Worker::prepare` is the one caller of `clear_dead_holds` and mints the
  run's id in the same call, ahead of the run's submit. A hold names a run only behind a `provider_call` of that
  run, so the pass meets no hold of the run that starts.

**A third planted build fails one case of the ticket's probe.** It takes the hold's age by a wrapping subtraction. It
passes every case that stood at the stage's end, `e31d74de`, and fails
`dead_holds::a_hold_reserved_ahead_of_the_store_s_clock_has_no_age` alone. The record store's port states that, once a
commit applies, every later `now` on any handle returns at least every reading the committing handle took before it, and
the port's second suite fails a store whose clock reads behind a commit. `reserved_at` is such a reading, so the
subtraction never passes below 0 over a store that keeps the port's rule. The case reaches its state by writing the
spend row past the kernel, with `reserved_at` ahead of the store's clock.

The case stays, since it pins the kernel's safe side on money: a hold whose reservation reads ahead of the store's clock
has no age and stands, where the wrapping build clears it in the same pass. The rule that excludes the state is the
store's, and the kernel does not enforce it. The ticket that brings two hired workers shows whether the rule holds
across two handles on two hosts, and rules whether the case leaves.

**What the tool generates no mutant for.** cargo-mutants 27.1.0 replaces a function's body, a binary or unary
operator, a guard of a match arm, an arm of a match that holds a wildcard and a field of a struct expression. On
this ticket's lines it generates no mutant of the order of two statements, of the `if let` that adds the fence in
`settle_applied`, of `min` in `dead_charge`, of the error that `Worker::prepare` drops, of the pair that
`provider_turn` links, of the fill of `level_1::spend` or of the constant `PER_WAKE`. Of the 11 that do not compile,
2 are arms of the compile-time table of levels, which is their refusal, and 9 are bodies read as a default value.
The stage planted 23 builds by hand for those forms, each alone. Seventeen fail a case that stood before the
stage, one is refused by the compile-time table, two fail the stage's two cases, one fails the probe's case alone and
two are the equal builds. The pull request's text names each with its case.

The file `.cargo/mutants.toml` keeps the test tool alone, and no skip attribute is written.
