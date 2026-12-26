# What the mutation runs of ticket 528 added
Area: Invariant tests

The mutation stage of this ticket ran cargo-mutants 27.1.0 with `.cargo/mutants.toml`, one mutant at a time, over
the lines of the ticket's diff against `f5f8abcf` in its nine production files, each mutant judged by the tests of
its own package. Of 32 mutants, 21 are caught, none is missed, none times out and 11 do not compile, before and after
the case this stage added. The run figures stand in the pull request's text. This entry records that case, the three
planted builds read as equal to the code, and what the tool generates no mutant for.

**The case the stage added.** `a_pass_s_second_settle_is_refused_where_the_lease_moved_behind_its_first` stands in
the module `dead_holds` of `crates/tod-kernel/tests/acceptance_p5_takeover.rs`. One run leaves two dead holds, and a
peer claims the task between the two settles of the successor's pass. The store refuses the second settle as
`Fenced`, the first hold is settled and the second stands. The planted build gives the lease's fence to every settle
of a pass but the second, and it passed every case of `tod-kernel` before this one: row H5 moves the lease ahead of a
pass's one settle.

**Three planted builds read as equal.** Each passes every case of `tod-kernel`, and the configuration takes no entry
and no skip attribute for it, by "Report equivalent mutants in the raw count".

- The three end labels read in another order in `dead_charge`. `Turn::settle` is the one writer of an `output`,
  `fault` or `late-output` entry at a run's position, and each of its writes commits with the ids of the two other
  labels checked absent. A position that the kernel wrote holds at most one end entry, so the order of the reads
  changes no charge.
- No test for a hold of the run that starts. `Worker::prepare` is the one caller of `clear_dead_holds` and mints the
  run's id in the same call, ahead of the run's submit. A hold names a run only behind a `provider_call` of that
  run, so the pass meets no hold of the run that starts.
- The hold's age taken by a wrapping subtraction. The record store's port states that, once a commit applies, every
  later `now` on any handle returns at least every reading the committing handle took before it, and the port's
  second suite fails a store whose clock reads behind a commit. `reserved_at` is such a reading, so the subtraction
  never passes below 0 over a store that keeps the port's rule.

**What the tool generates no mutant for.** cargo-mutants 27.1.0 replaces a function's body, a binary or unary
operator, a guard of a match arm, an arm of a match that holds a wildcard and a field of a struct expression. On
this ticket's lines it generates no mutant of the order of two statements, of the `if let` that adds the fence in
`settle_applied`, of `min` in `dead_charge`, of the error that `Worker::prepare` drops, of the pair that
`provider_turn` links, of the fill of `level_1::spend` or of the constant `PER_WAKE`. Of the 11 that do not compile,
2 are arms of the compile-time table of levels, which is their refusal, and 9 are bodies read as a default value.
The stage planted 22 builds by hand for those forms, each alone. Seventeen fail a case that stood before the
stage, one is refused by the compile-time table, one fails the case above, and three are the equal builds. The pull
request's text names each with its case.

The file `.cargo/mutants.toml` keeps the test tool alone, and no skip attribute is written.
