# What the mutation runs of ticket 337 added
Area: Invariant tests

The mutation stage of this ticket ran cargo-mutants 27.1.0 with `.cargo/mutants.toml` over the whole of each
production file that the ticket's diff touches, each mutant judged by the tests of its own package: `verbs.rs`
of `tod-core`; `leases/mod.rs`, `worker/mod.rs` and `lib.rs` of `tod-kernel`; and `engine.rs` of `tod-sim`. The
run figures stand in the pull request's text. This entry records what the runs added, the mutants this ticket
reads as equivalent, the survivors of the rig's file that this ticket leaves open, how a timeout counts, and
what the tool generates no mutant for.

**The cases the runs added.** None. The ticket leaves to this stage a case for each surviving mutant of
`claim`, of the seek and of the rest's function. No mutant that compiles in the four files of `tod-core` and
`tod-kernel` passed the cases of its package, and none on a line of the diff in any of the five files. The
stage owes no case, and the cases stay as the probe stage left them.

**Equivalent mutants.** The configuration takes no entry and no skip attribute for them, by "Report equivalent
mutants in the raw count". Both stand in `engine.rs` of `tod-sim`, on lines this ticket leaves as they were. In
`Run::fault_phase`, `(count << 32) | u64::from(slot.0)` with `|` read as `^` gives the same word for every
input: the left operand has its low 32 bits clear and a `SlotId` holds a `u16`, so the operands share no set
bit. In `Run::consumed`, `consumed > 0` read as `>=` gives the same answer at every call: the function's one
call stands behind `advance > 0`.

**The rig's survivors.** 26 further mutants of `engine.rs` passed the cases of `tod-sim`, each on a line this
ticket leaves as it was and none in `Run::instants`, the function the ticket changes. They stand in the ledger
of lost acknowledgements (`Acks::committed`), in the count that starts another liveness round
(`Run::probed_failures`), in the text of a liveness-bound failure (`Run::fail_at_bound`), in the tally of a
split read (`Run::consumed`) and in the witness tallies and marks of `before`, `after` and `end`. This ticket
adds no case for them and reads none of them as equivalent. The pull request's text names each. The lead, in
its answer to the request `337-rig-survivors`, took the 26 onto the rig's hardening cycle as its mutation rows:
each closes by a case on the input where the two forms differ, or by the argument that a call that did not
apply carries no put.

**Timeouts.** A mutant that only times out stands as a timeout, outside the missed count, as the lead ruled for
ticket 63, and the nextest profile stays as it was. Two stand in `lib.rs` of `tod-kernel`, at the loop end of
`visit_rows`, which "What the mutation runs of ticket 70 added" lists. Twenty stand in `engine.rs`, all on
lines this ticket leaves as they were. Four of the twenty are in `Run::instants`, on the line that picks an
`Open` wait's deadline to move onto, `!fault && deadline && at > now && reachable(..)`: each `&&` read as `||`,
and `>` read as `>=`, leaves cases of `engine::tests::progress` running to the run's time limit. Under each of
the twenty nextest names the cases that did not return, and under fourteen it names failed cases as well.

**What the tool generates no mutant for.** cargo-mutants 27.1.0 replaces a function's body, a binary or unary
operator, and a match arm or guard. On this ticket's lines it generates no mutant of the constants `REST_TERMS`,
`REST_BASE_RESTS`, `REST_CEILING_TERMS` and `SEEK_PAGES`, of a method call such as `saturating_sub`,
`saturating_add`, `checked_sub`, `min` or `is_none_or`, of the seek's arm `Err(KernelError::RestartBound)`, of
the seek's cursor assignment, or of the order of `claim`'s answers. `restart_alert` has one mutant, its body
read as a default value, which does not compile. The planted defects of the probe stage cover those forms, and
the pull request's text gives their recall.

The file `.cargo/mutants.toml` keeps the test tool alone, and no skip attribute is written.
