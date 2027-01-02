# What the mutation runs of ticket 215 added
Area: Invariant tests

The mutation stage of this ticket ran cargo-mutants with `.cargo/mutants.toml` over the whole of each production
file that the ticket's diff touches, each mutant judged by the tests of its own package: `leases/mod.rs`,
`operator/status.rs`, `tasks/mod.rs`, `lib.rs`, `worker/relay.rs` and `gate/mod.rs` of `tod-kernel`;
`records/alert.rs`, `records/day_one.rs` and `verbs.rs` of `tod-core`; `roles/mod.rs` of `tod-sim`; and
`operator.rs` and `render.rs` of `tod`. The fix of the seek's cursor brought `worker/mod.rs` of `tod-kernel` into
the diff behind that stage: step `215-seek-cursor` ran the same tool at `265843fb` over the fix's lines and over
the whole of that file, with no mutant missed. The run figures stand in the pull request's text. This entry records
the readings the runs added, the mutants this ticket reads as equivalent, how a timeout counts, and what the tool
generates no mutant for.

**The readings the runs added.** `Kernel::store_scope_row` read as `Ok(None)` passed every case of `tod-kernel`.
The package `tod` calls the function from `pause` and `resume`, and a run that judges a mutant by its own
package's tests met no case of the kernel that calls it. The function's doc names `claim` among the verbs that
read the store's row by one loader, so the readings stand beside the claim's cases in
`crates/tod-kernel/tests/acceptance_claim_bound.rs`:

- Case 2, `a_granted_claim_reads_the_stores_row_once_and_checks_it`, reads `store_scope_row` ahead of each claim:
  `None` where no row stands at the store's id, and behind a pause and a resume the row with the store version
  that the claim's commit then checks.
- Case 5, `claim_propagates_a_failed_or_misshapen_store_row`, reads `Unavailable` from `store_scope_row` for a
  failed read and for each row with a publish grant that `claim` refuses, and reads a row of the store's own
  shape back with its version.

Each of the two cases fails under the mutant.

**The behaviors that the ticket left to this stage.** The ticket names four behaviors whose case is owed where a
surviving mutant names one: the listing's end by a step, `NotLeased` against the bound, a settlement or a cancel
and the count, and a store's row that changed and holds no pause; and two more, the place of several restart
alerts and a second stand of one task. No mutant that compiles on a line of those behaviors passed the cases. The
readings that cases 8, 10, 11 and 13 hold for them stay as the earlier stages wrote them, and the sentence on a
changed row with no pause stays in `215-claim-refuses-under-the-store-s-pause.md`, as the ticket decides.

**Equivalent mutant.** The configuration takes no entry and no skip attribute for it, by "Report equivalent
mutants in the raw count". In `cancel` of `crates/tod/src/operator.rs`, a line this ticket leaves as it was, the
guard `id == task` of the arm `KernelError::NotFound(Key::Task(id))` read as `true` gives the same lines over a
store that keeps the port's contract. `cancel_task` fetches the task at the given id first, and every later
fetch is of a task that a read of `IndexEntry::ChildOf` listed. A transaction holds checks, fences and puts and
no removal, so a listed row reads back, and `NotFound` with a task's key names the given id alone.

**Timeouts.** A mutant that only times out stands as a timeout, outside the missed count, as the lead ruled for
ticket 63, and the nextest profile stays as it was. Two stand on lines this ticket adds: in `restart_alerts` of
`operator/status.rs`, `page.len() < PageLimit::MAX.get()` read as `==` or as `>`. Under either, a page shorter
than its limit does not end the walk and each further read returns an empty page, so `status` does not return,
and each case that calls it over a store with no cap on its page reads runs to the run's time limit. Case 13's
store that bends the walk's pages caps the reads, and its readings stand behind the first `status` of the case,
which hangs. Six stand on lines this ticket leaves as they were. Five are among those of ticket 63's entry, as
"What the mutation runs of ticket 70 added" lists them: the loop ends of `visit_rows` in `lib.rs` and of
`completion_of` in `tasks/mod.rs`. The sixth is `||` read as `&&` at the end of the walk in `scope_chain` of
`gate/mod.rs`: `paused_chain_binds_no_new_task` and `status_reads_by_the_stores_clock` fail under it, and
`denial_names_the_rule_and_what_is_allowed` walks a parent cycle to the run's time limit.

**What the tool generates no mutant for.** cargo-mutants 27.1.0 replaces a function's body, a binary or unary
operator, and a match arm or guard. On this ticket's lines it generates no mutant of the constant
`RESTART_BOUND`, of the step's assignment `task.grants_since_step = 0`, of the checks that a commit of `claim`
carries, or of the order of `claim`'s answers. The planted defects of the probe stage cover those forms, and the
pull request's text gives their recall.

The file `.cargo/mutants.toml` keeps the test tool alone, and no skip attribute is written.
