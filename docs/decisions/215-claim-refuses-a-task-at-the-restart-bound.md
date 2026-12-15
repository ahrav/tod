# Claim refuses a task at the restart bound
Area: Kernel verbs

A task takes at most `RESTART_BOUND`, 8, grants with no committed step between them. `Task.grants_since_step` is
the count: a new task holds 0, a granted claim stores the count it read plus one, a committed step of any end
stores 0, and every other put of a task row (a renewal, an effect request, a read mark, a registration, a
settlement, a cancel) carries the count it read. The claim that would be the ninth answers
`KernelError::RestartBound`: `claim` refuses a task whose count stands at or above the bound, behind the
`LeaseHeld` check and ahead of the token's `OutOfRange` check.

**Why the count is its own field.** The fencing token rises on every grant of a task's life, a wake after a park
and the takeover of an expired lease alike, so a task that parks and wakes more than eight times would pass any
bound read from its token. The count rises on a grant and falls to 0 on a committed step, so it counts the grants
since the task last made progress, and the token is no input to the bound. Case 9 runs 24 cycles of claim, parking
step and timeout settlement with every claim granted, the token at 24.

**The figure 8.** The bound stands above the greatest run of grants without a committed step in the workspace's
tests. That run was 5 in the workspace's tests and 2 in the sealed files when it was measured at commit `74ab22e`,
an ancestor of this ticket's base, with the bound lifted and a counting hook. On this ticket's base the workspace's
cases pass with the bound at 8, and the runs were not counted again. The figure is the core's constant
`tod_core::verbs::RESTART_BOUND`, and no stored byte holds it, so a later change of the figure moves no stored form.

**One stand, one note.** A stand at the bound is one task at one fencing token whose count is at or above the
bound. The first claim of a stand that answers `RestartBound` writes one note of the restart alert
(`215-the-restart-alert-names-the-task-at-the-bound.md`), as the budget alert is written: the kind's text into the
task's compartment of the blob store first, then the note, expected absent, in one commit with checks of the
store's row and of the task's version and no put of the task. A step that commits inside that call changes the task's version, so the
note's commit fails with `Conflict` on the task's key, the next attempt reads the count the step set and grants,
and no note stands. A later refusal of the same stand finds the note at its id and commits nothing. A later stand
of the same task, at a higher token behind a step and eight more grants, takes another note.

**Where the note cannot be written.** A failed blob put or note lookup answers `Unavailable`, an id past the id
range `OutOfRange`, and a note's commit that conflicts on every attempt `Contended`; each grants nothing, and the
task row is unchanged. The limit that follows: on #82's worker, a task at the bound at the head of the claimable
index holds a seeking worker while the blob store fails, since the seek ends its pass on `Unavailable`.

**Which ends spend a grant.** Every grant counts whether its holder died or ended its run with no committed step:
a worker's run that ends `NotStarted`, `Deadline`, `PeerGone` or `TurnCap` with no step behind its claim leaves
the count raised, so eight grants that end so with no step between them, as a runner that stays unavailable
through eight claims makes them, bring the task to the bound and to an operator's cancel.

**What becomes of a task at the bound.** A refusal writes no task row, so the task stays in the claimable index
until an operator's cancel or a committed step under the last grant's token. A seeking worker reads behind a page
of such tasks: the seek moves past each refused claim and keeps its cursor behind a full page, so k full pages cost
k idle passes ahead of each grant, since a grant drops the seek's cursor. Case 14 holds it for a page of 64, with
no change of the worker's seek. A way back to claimable other than a cancel or a step is no ticket's yet.

**`status` lists such a task.** `Kernel::status` walks the claimable index behind the sources' alerts and lists, in
the index's order, each task whose count is at or above the bound and whose claimable time is at or before the
read's clock, as a standing alert of the kind `restarts`, and writes no note: `recorded` says whether a refused
claim wrote the stand's note. The walk reads every due task, so `status` gains a read that grows with the backlog.
A task at the bound under a live last lease is listed once that lease expires. Beside the sentence of
`71-status-records-what-began-before-it-prints-what-holds.md` that "a second run in one episode prints the same
alert as recorded and leaves one note": that holds of the alerts that `raise_alerts` records. A restart alert
prints `recorded=no` on every run of `tod status` until a claim of its stand is refused, since `claim` alone writes
its note.

**What no case of the fourteen holds.** The alert's code, text and id frame stand in the core's unit case alone;
the limit under a failing blob store stands in this entry; so does the figure 8 beside its measurement; and the
kernel's Quint model, `quint/tod_kernel.qnt`, states no pause and no count, so no model check speaks to either
rule.
