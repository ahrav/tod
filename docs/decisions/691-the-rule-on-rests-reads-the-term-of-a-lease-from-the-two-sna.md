# The rule on rests reads the term of a lease from the two snapshots of a commit
Area: Simulation rig

A claim and a renewal each write the time at which a lease ends: the store's clock plus one term. The rig judged three
things of it: when a renewal comes, that a due one reaches a whole term (`renewal.late`), and when a task at its restart
bound is granted again. It judged no term of a grant and no renewal that is too long. An outside search changed one line
of the kernel at a time. A kernel whose grant lasts no term, half a term or two terms passed every line of the rig, and so
did one whose renewal lasts two terms. A short lease lets a second worker take a task from one that still works, and a
long one keeps a dead worker's task from every other.

`slot::rests` now reads the term from the two snapshots of a change, by one lower and one upper side. No line of the
kernel, of a port or of an adapter changes, and no listed case, stored form, digest or count of calls moves.

**The words.** A *term* is 30,000 ms, the rig's own literal `REST_LEASE_MS`. The *rest* is ten terms, `REST_LEASES` of
them, owed by a task at `REST_BOUND` grants. The *earlier* row is the task's row in the snapshot ahead of the change, and
the *later* one its row in the snapshot behind it.

**The lower side, `grant.short`.** It reads a task that stands `Running` with an expiry in the later snapshot under a
higher `fencing_token` than in the earlier one, where the earlier row holds an expiry. The new expiry is at least a floor,
which `slot::short` builds from the earlier row:

| The earlier row | The floor of the new expiry | The reason |
|---|---|---|
| stood at `REST_BOUND` grants or more, under any holder | the earlier expiry, the rest, one term and 1 ms | such a task is granted behind the rest alone |
| had another holder, under the bound | the earlier expiry, one term and 1 ms | a lease of another holder is taken behind its end alone |
| had the same holder, under the bound | the earlier expiry | a holder may claim its own live lease again |

The clause fails at the task's key. A floor past the largest time is reached by no expiry, so such a grant fails, as the
grant inside a rest that ends past that time does. The clause is not read at a task where `rest.early` failed, so one
grant is named by one of the two.

**The upper side, `lease.long`.** Every task that stands `Running` with an expiry in the later snapshot holds one that is
at most one term behind that snapshot's time, whether this change wrote it or not. So a renewal is read as well as a
grant, and so is a row that enters with no earlier one. The clause rests on a store's clock that never steps back: the
record store's port suite fails a store whose clock does, and the in-memory store keeps the greater of its clock and a
set time.

**The order.** A failure names the first violation of the rule. The two landed clauses stand first, `rest.early` and then
`rest.count`, and the two of this entry behind them, so a change that a landed clause fails keeps its name. Neither new
clause counts a premise: the count under `rests` stays the count of grants at the bound, and `premises=` of each line
keeps its text. `Run::judge` joins the rule as before, for every judged change with an earlier snapshot, with the oracle
on alone.

**What the rule takes no stand on.** It reads no count of a claim's clock readings and no place of one. Three kernels
that read the clock twice, or ahead of their fetch of the row, grant right terms and pass both sides. That a granted claim
reads it once, behind that fetch, is a stated cost of the kernel, held by the kernel's own cases and by the rig's constant
`CLAIM_CALLS`: `215-claim-refuses-under-the-store-s-pause.md`, "What a claim costs".

**The wrong kernels.** Each is one changed line of `Kernel::claim` or `Kernel::renew`, planted in a scratch copy of
`ed6fec159` that holds the rule, and run over the 108 seeds that `sim/seeds.txt` held there and over the 15 listed cases
at the seeds 0 to 9,215. Each cell counts the lines that fail, and every one of them fails by the clause of the last
column. The figures of the outside search stand beside them: the seed file of 1,425 lines and the listed lines at
`3bc34ded7718`, and the seed file with the 13 seeds of issue 664 at `80e7f538100e`. The default branch gained those seeds
behind the search's first reading.

| The kernel | Seed file, of 1,620 | The search, of 1,620 | The search, of 1,425 | Listed, of 138,240 | The search, listed | Clause |
|---|---|---|---|---|---|---|
| a grant of half a term | 804 | 804 | 731 | 69,504 | 69,504 | `grant.short` |
| a grant with no term | 673 | 673 | 603 | 57,616 | 57,616 | `grant.short` |
| a grant of two terms | 1,296 | 1,296 | 1,140 | 110,566 | 110,566 | `lease.long` |
| a renewal of two terms | 111 | 111 | 107 | 9,249 | 9,249 | `lease.long` |

Two more were planted for the sentences below and run over the seed file alone. A claim that takes another worker's live
lease fails 918 lines, and one that takes it at the exact instant of its expiry fails 219, each by `grant.short`.

**The seed.** `sim/seeds.txt` gains seed 451, by the lead's ruling. It reads a kernel that ends a lease past one term at a
grant of a task that stood at more than ten grants, and the seed file read none of that class before. On the unchanged
kernel the grants at the bound and above it are of tasks that stood at 8, 9 and 10 grants in the 108 seeds, and 451 holds
one of a task at 11, in `sim::i6::a_worker_runs_a_task_at_the_restart_bound_behind_its_rest`. A kernel whose grant runs two
terms above ten grants, one changed line in a scratch copy, passes each of the 1,620 lines and fails that case at 451 by
`lease.long`.

**The control.** The unchanged kernel passes every line of both, and the 15 lines of seed 451. Each of the 1,620 lines of
the seed run, each of those 15 and each of the 138,240 listed lines is equal to the base's in every byte. By the
outside search, no line of the unchanged kernel moved on 786,432 forced lines, and no line of three right kernels with
another count or place of the clock reading failed.

**The unit cases.** Two stand beside those of `rests` in `slot.rs`.
`rests_fails_a_grant_whose_lease_ends_ahead_of_its_floor` reads each floor of the table at its millisecond and 1 ms less, a
short grant inside the rest, a floor at the largest time and past it, and the changes that the clause leaves alone.
`rests_fails_each_running_row_whose_lease_ends_past_one_term_from_the_later_time` reads a grant, a renewal, a row that no
change touched and a new row, each at one term and 1 ms past it, and the rows that are not judged. One of the two is red
under each of these, planted alone: the 1 ms left out of either floor that has it, the rest left out, another holder's floor
given to the same holder, the same holder's floor left out, `grant.short` read beside a failed `rest.early`, `lease.long` on
rows of a higher token alone, and `lease.long` read against the earlier snapshot's time.

**The landed cases that change.** Six, and no assertion of any changes. Ahead of these edits they were the only red cases of
the package `tod-sim` under the rule: the first by `grant.short`, the five others by `lease.long`.

| The case | Old | New |
|---|---|---|
| the row of a passed expiry in `a_forged_commit_earns_nothing_and_the_kernel_s_own_commit_counts_once`, `engine/tests/witness_table.rs` | the put grants the task with an expiry 1 ms ahead of the store's time | the same put, behind a clock moved to one term and 2 ms past the earlier expiry, so the new expiry stands at the floor; with either setting of the oracle the kernel's own commit still counts once |
| `a_pass_s_commit_is_judged_against_the_lease_its_pass_runs_under`, `engine/tests/passes.rs` | a put moves the held expiry 1 ms on, at the time of the claim | the clock moves 1 ms ahead of that put |
| `a_held_lease_ends_with_its_token_or_its_worker_and_a_lost_claim_takes_its_place`, the same file | the same | the same |
| `the_pass_rule_meets_the_kernel_s_read_a_renewal_outside_a_grant_and_a_second_guard`, the same file | the same | the same |
| `a_stored_expiry_out_of_a_slot_clock_s_reach_arms_no_episode_2`, `engine/tests/work.rs` | the edited scenario, which stores an expiry of 2^50 ms, runs with the oracle on | it runs with the oracle off |
| `a_stored_expiry_out_of_a_slot_clock_s_reach_arms_no_episode_2_at_a_searched_seed`, the same file | the same | the same |

Two fixtures, the last two, run with the oracle off: they need their far expiry, and no form of `lease.long` passes over
one. With the oracle off no rule judges the edited run, so `passed(&edited)` says nothing of it under the rules of the
rig; a bound, a panic, `not-live` or an unclassified error still fails it. The landed rules passed both edited runs ahead
of this entry. The scenario as the kernel leaves it still runs with the oracle on in both cases.

**The sentences that this entry changes.** Each file named here keeps its bytes. In
`164-the-probe-s-checks-of-the-wait-cases-and-the-limits-of-their.md`, under "What the wait cases leave unjudged":

> A claim granted over another worker's live lease, a claim that keeps the fencing token, and a wait stored with
> a deadline other than the requested one: the oracle takes the lease and the stored deadline as the kernel wrote
> them (issue 17, Verification Strategy). Under the kept token episode 2 ends with no commit answered `Fenced`,
> so the sweep fails on the three witnesses of row 13.

The oracle no longer takes the end of a lease as the kernel wrote it. A claim over another worker's live lease that runs one
term from its reading ends ahead of the floor, so `grant.short` fails it. A claim that keeps the token is read by
`lease.long` alone. The stored deadline is still taken as written, and the last sentence stands. In
`24-the-oracle-stays-neutral-where-the-contract-is-open.md`:

> No rule reads what the first `dispatch` that meets an unknown outcome returns, the order of `dispatch`'s
> refusals, or the result of a claim by the current holder or at the exact instant of expiry.

and in `465-a-settlement-wakes-its-wait-s-task-a-finish-stands-on-a-stat.md`, under "The order of `dispatch`'s answers":

> The sentence's other clauses stand: the watch ends at the slot's `Deliver` or `Lookup` call, so the
> first `dispatch` that meets an unknown outcome stays unjudged, and no rule reads a claim's result.

What a claim answers stays unread. The expiry that it stores is read now. A claim by the current holder is held to the
earlier expiry. A grant to another holder at the exact instant of the expiry ends one term behind it, 1 ms ahead of the
floor, and fails `grant.short`. In `500-a-worker-meets-a-task-at-the-restart-bound-and-no-grant-fall.md`, under "The count
clause":

> `rests` holds a second clause, `rest.count`: a grant raises its task's count by one.

> Three changes are not judged: a cancel, which raises the token and leaves the task `Cancelled`; a
> renewal, which leaves the token; and a raised token on a row with no expiry.

The rule holds four clauses. The three changes stay unjudged by `rest.count`, and `lease.long` reads the end that a renewal
writes. Under "The clause":

> `rests` walks the earlier tasks once and reads each later row once. It joins the failures of `rest.count` last, so an
> early grant names the failure ahead of a miscounted one also where the miscounted task has the lower key.

It now walks the later tasks once more for `lease.long`, and it joins the failures of the two new clauses behind those of
`rest.count`. An early grant still names the failure first. Under "Limits":

> The clause runs with the oracle on alone and reads the store's time at the commit: a wrong grant whose commit lands
> behind a clock move past the rest's end passes it.

It still passes `rest.early`. Where its lease runs one term from the kernel's reading inside the rest, `grant.short` fails it.

**Limits.**

- A task's first grant has no earlier expiry, so the upper side alone reads it.
- `lease.long` fails at the first judged change that shows the row, which is not always the commit that wrote it.
- Neither clause reads a renewal that is too short, since a renewal keeps the token. `renewal.late` of
  `481-what-a-worker-owes-between-the-two-marks-of-a-pass-is-judged.md` judges one inside a worker's pass.
- A grant that a slot read in the last 2 ms of a rest and that landed behind it passes both sides. Measured outside this
  lane, it was read on 129 of 675,840 lines with more than one hired worker, under a kernel that writes two terms at the
  bound.
- A short term whose end still clears the floor passes: by the outside search about 22,488 of 110,592 forced lines under half
  a term.
- The upper side was read over the in-memory store alone.

**Doc comments.** The worker's comment check refused three wordings of a doc for `slot::short`, so it stands without one.
The table of the lower side states what it would have said: the three floors and the reason of each.
