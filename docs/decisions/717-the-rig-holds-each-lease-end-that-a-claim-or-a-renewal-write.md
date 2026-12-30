# The rig holds each lease end that a claim or a renewal writes to one term from the start mark
Area: Simulation rig

A claim and a renewal each read the record store's clock inside their call and store that reading plus one term as the end
of the lease. The rig held a grant's end to a floor from the task's earlier row alone, by `grant.short` of
`691-the-rule-on-rests-reads-the-term-of-a-lease-from-the-two-sna.md`. A task's first grant has no earlier end, and a grant
to the same holder was held to the earlier end alone. A renewal's end met a floor by `renewal.late` alone, in a pass that
owed one. An outside search changed one line of the kernel at a time. Issue #717 places it on `f6ced90d992c` with the rule
of that file over it; the commit alone holds neither that rule nor seed 451 of `sim/seeds.txt`. The table below repeats its
kernels at `4e863733b`, which holds both. A kernel whose first grant is half a term short passed every line, and so did one
whose first grant is 1 ms short. A lease that is too short lets a second worker take a task from one that still works.

One clause, `lease.floor`, now holds each end that a claim or a renewal writes to the store's time at the start mark plus
one term, within the limits below. No line of the kernel, of a port or of an adapter changes, and no listed case, stored
form, digest or count of port calls moves.

**The words.** A *term* is 30,000 ms, the rig's own literal `REST_LEASE_MS`. The *start mark* is the point at which the
engine opens a slot's verb or a hired worker's pass. The *earlier* and the *later* snapshot are the ones ahead of a change
and behind it.

**The clause.** `slot::lease_floor` reads each task of the later snapshot that has a row in the earlier one. A task that
stands `Running` with an expiry in the later snapshot is read where its `fencing_token` is higher than in the earlier one,
or where its expiry differs from an expiry that the earlier one holds. It fails, at the task's key, where that expiry is
below the store's time at the start mark plus one term. No expiry reaches a sum past the largest time, so a row under such
a floor fails. The one condition covers a first grant, a grant to any holder, a grant at the restart bound and a renewal,
and the clause tells none of them apart.

**Which commits it reads.** It reads each applied commit of a `Claim` verb, and each applied commit that a slot makes
between its pass marks outside a verb's mark, where `Rules.pass` is set. A hired worker claims and renews there. A step and
a wake inside a pass carry the token and the expiry on, and a cancel leaves the task `Cancelled`, so the clause leaves each
of them alone.

**Why the store's time at the start mark.** `Kernel::claim` and `Kernel::renew` read the clock inside each attempt of
their call, behind its begin, and the store's clock never steps back, which the record store's port suite holds. So each
reading stands at the mark's time or behind it. The other times at hand give no sound floor:

- The time of a snapshot. By the fault plan's clock moves the later snapshot stands up to 43 terms past the reading, and the
  earlier one up to 41 terms past it, both by the outside search.
- The slot's own clock. The fault plan skews it.

**Where it stands.** `lease_floor` stands beside `rests` in `slot.rs`. In `engine.rs` a verb's `Flight` keeps the store's
time at its start mark in the field `at`, by one read of `World::store_time`, which is no port call. `CurrentPass` keeps in
its own field `at` the time that `at_start` read already. `Rules.opened` hands that time to `Run::judge`. `CurrentPass.least`
stays as it is: its sum saturates, and this clause must fail there. The failure text of a rule that `discharge` judges prints
the pass whole, so it now shows that field too.

`Run::judge` joins the clause behind `rests` and ahead of `pass_fence` and `finished`. So a change that fails `rest.early`,
`rest.count`, `grant.short` or `lease.long` keeps that name. A change that fails `lease.floor` and a clause of `pass_fence`
is named `lease.floor`, and the other stands in the same failure's detail. A run keeps its first failure alone, so a line of
a wrong kernel that failed under another name takes the name `lease.floor` where an earlier change now fails that clause.

The clause counts no premise, so `premises=` of each line of the unchanged kernel keeps its text. A passing line therefore
does not show whether the clause read a written end; the wrong kernels and the cases below show it.

**The wrong kernels.** Each is one changed line of `Kernel::claim` or `Kernel::renew`, planted in a scratch copy of
`4e863733b`, and run with the clause and without it over the 109 seeds of `sim/seeds.txt`, 1,635 lines, and over the 15
listed cases at the seeds 0 to 9,215, 138,240 lines. A cell counts the lines that fail, without the clause and then with
it. Each figure was read again here and equals the outside search's.

| The kernel | Seed file | Listed |
|---|---|---|
| a first grant half a term short | 0; 1,267 | 0; 107,001 |
| a first grant 1 ms short | 0; 1,262 | 0; 106,714 |
| a grant to the same holder half a term short | 265; 516 | 23,309; 44,583 |
| every grant half a term short | 812; 1,302 | 69,504; 109,947 |
| a renewal half a term short | 82; 104 | 6,886; 8,270 |

With the clause, each failing line of the first two kernels is named `lease.floor`. Over the seed file `grant.short` still
names 218 lines of the third kernel and 14 of the fourth, and `renewal.late` 5 of the fifth.

`sim/seeds.txt` keeps its lines, since it fails each of these kernels as it stands.

**The control.** The unchanged kernel passes the seed file and the listed cases whole, and each line of both is the base's
in every byte. No landed case of `tod-sim` changes. These forged puts of landed cases stand at the floor with nothing to
spare:

- `Expiry` of `a_pass_s_commit_is_judged_against_the_lease_its_pass_runs_under`, `Hire` of
  `a_held_lease_ends_with_its_token_or_its_worker_and_a_lost_claim_takes_its_place`, and `SecondGuard` of
  `the_pass_rule_meets_the_kernel_s_read_a_renewal_outside_a_grant_and_a_second_guard`, all in `engine/tests/passes.rs`.
- `KeepsHolder`, `SameToken` and `Lapsed` of `nested`, and the put of `kept_first_holder`, in `engine/tests/witness_table.rs`.
- The put of `taken_over` in `engine/tests/defining_commit.rs`.

**The cases.** `lease_floor_fails_each_written_end_ahead_of_one_term_from_the_start_mark` in `slot.rs` reads the function:
each kind of grant and a renewal at the floor and 1 ms below it, a renewal that ends sooner than the lease it renews, a grant
that leaves the expiry as it stood, the five changes that the clause leaves alone, and a floor at the largest time and past
it. `lease_floor_judges_each_task_behind_one_that_it_leaves_alone` holds two short ends behind a task with no earlier row.
`a_written_lease_under_one_term_from_its_start_mark_fails_the_run` in `engine/tests/passes.rs` reads the engine's half at
seed 5, where the slot's clock stands 45,000 ms behind the store's. The store's clock moves between the claim, the start
mark and the put. A claim's grant, a grant in a pass that starts under no lease and a renewal in a pass each pass at the
floor and fail 1 ms below it. The same short grant passes inside a `CancelTask` verb, and behind the end of a pass. A
claim's grant that also ends ahead of the earlier expiry is named `grant.short`, and a short renewal with no guard is named
`lease.floor` with `fence.owed` in its detail.

**The sentences that this entry changes.** All six stand in
`691-the-rule-on-rests-reads-the-term-of-a-lease-from-the-two-sna.md`, which keeps its bytes. The first stands there under
"The sentences that this entry changes", the five others under "Limits".

Old:

> A claim that keeps the token is read by `lease.long` alone.

New: `lease.long` reads such a claim, and `lease.floor` reads it where it moves an expiry that the earlier row holds.

Old:

> - A task's first grant has no earlier expiry, so the upper side alone reads it.

New: a task's first grant has no earlier expiry, so `grant.short` passes over it. `lease.floor` reads it on the lower side
and `lease.long` on the upper one.

Old:

> - Neither clause reads a renewal that is too short, since a renewal keeps the token. `renewal.late` of
>   `481-what-a-worker-owes-between-the-two-marks-of-a-pass-is-judged.md` judges one inside a worker's pass.

New: `grant.short` and `lease.long` read no renewal that is too short. Inside a worker's pass `lease.floor` reads each
renewal that moves the expiry, and `renewal.late` judges one that was due.

Old:

> - A claim under the bound that takes another worker's live lease and leaves the old holder in the row is held to the floor of
>   the same holder. An expiry from the earlier one up to one term behind the later snapshot's time passes both sides.

New: `grant.short` still holds such a claim to the floor of the same holder, and `lease.floor` holds it to one term from the
start mark. An expiry at or past both floors, up to one term behind the later snapshot's time, passes.

Old:

> - From ten grants on, the kernel's rest is longer than the ten terms of the floor. A grant there that keeps its whole rest
>   clears the floor with any expiry at or past its reading, so `grant.short` fails no short term of it. At eight and nine
>   grants the rest is ten terms, and `grant.short` fails a short term whose end stands ahead of the floor.

New: `grant.short` reads such grants as before. `lease.floor` reads them too, at every count of grants, and fails a short
term whose end is below one term from the start mark.

Old:

> - A short term whose end still clears the floor passes: by the outside search about 22,488 of 110,592 forced lines under half
>   a term.

New: such a term passes `grant.short`. Inside a `Claim` verb or a pass it passes `lease.floor` where it is short by no more
than the store's clock moved between the start mark and the kernel's reading, or where a renewal leaves the expiry as it
stood.

**Limits.**

- A lease that is short by no more than the store's clock moved between the start mark and the reading passes. By the
  outside search the reading stands at the mark's time on 91 of 100 grants and on 83 of 100 renewals, and each of the 994
  listed lines on which a renewal half a term short passes is such a line.
- A commit that a slot makes outside a verb's mark and outside a pass is not read.
- A commit through the host's own ports is judged by no rule when it lands, and only tests commit there during a run. The
  clause compares the run's last judged snapshot with the later one, so the next applied commit of a `Claim` verb or of a
  pass reads such a row against its own start mark, unless another judged change stands between the two. That mark can stand
  behind the row's own reading of the clock, and then a whole term fails.
- An expiry set under an unchanged token on a row that held none is not read. The kernel writes none: a claim raises the
  token, and `renew` refuses a row that holds no whole lease with `NotLeased`.
- A renewal that leaves the expiry as it stood is not told as one. `renewal.late` judges one that was due.
- A lease that is too long is `lease.long`'s to read.
