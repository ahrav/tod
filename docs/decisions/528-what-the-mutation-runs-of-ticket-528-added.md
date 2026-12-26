# What the mutation runs of ticket 528 added
Area: Invariant tests

The recovery tests distinguish a refused settlement from an applied settlement whose reply is lost. Both end the
pass. The tests check the spend row after the interruption and after the next worker starts.

**The cases the stage added.** Two stand in the module `dead_holds_plants` of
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

A third case and a fourth stand in the module `dead_holds` of the same file:

- `a_returning_call_settles_its_own_hold_where_a_second_hold_shares_its_id`: a row written past the kernel holds a
  second hold under the id of a returning call's own hold, behind it. One leg writes it ahead of the settlement's read
  and one between that read and its commit. `settle_applied` settles the hold of `Settlement::Reserved`, and the second
  hold stays reserved. The planted build refuses a `Settlement::Reserved` hold whose id a second hold shares, as
  `settle_applied` refuses a `Settlement::Dead` hold.
- `a_pass_behind_a_later_claim_reads_no_spend_row`: a peer claims the task behind the commit of the starting run's
  checkpoint entry. `clear_dead_holds` calls `running` first, `running` refuses the lease, and the pass reads no spend
  row. The planted build fetches the task with no lease check and reads the spend row twice.

Both modules stand outside every judged prefix.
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

**Reservation time ahead of store time.** `dead_holds::a_hold_reserved_ahead_of_the_store_s_clock_has_no_age`
distinguishes saturating subtraction from wrapping subtraction. The record store's port states that, once a
commit applies, every later `now` on any handle returns at least every reading the committing handle took before it, and
the port's second suite fails a store whose clock reads behind a commit. `reserved_at` is such a reading, so the
subtraction never passes below 0 over a store that keeps the port's rule. The case reaches its state by writing the
spend row past the kernel, with `reserved_at` ahead of the store's clock.

The case stays, since it pins the kernel's safe side on money: a hold whose reservation reads ahead of the store's clock
has no age and stands, where the wrapping build clears it in the same pass. The rule that excludes the state is the
store's, and the kernel does not enforce it. The ticket that brings two hired workers shows whether the rule holds
across two handles on two hosts, and rules whether the case leaves.

The file `.cargo/mutants.toml` keeps the test tool alone, and no skip attribute is written.
