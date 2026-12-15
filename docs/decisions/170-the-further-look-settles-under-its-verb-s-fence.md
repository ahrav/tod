# The further look settles under its verb's fence
Area: Tasks, ledger and gate

Decision 12 of the specification of the kernel's preconditions of the first deployment (#156), with its rule
R23: the further look of `commit_step` and of `register_wait` writes nothing once the verb's lease is lost. The
further look is the one more read for a completion that a call makes for a wait its own commit stored `Open`,
once that commit answered `Ok`.
The simulation rig found, at one seed of its wait cases, a look that settled its wait in a commit with no
fence, so a stale verb's settlement applied behind another worker's claim.

This entry corrects one bullet of `58-the-staged-finish-a-completion-beside-its-settled-wait-and-a.md`, the one
that begins "A `register_wait` or a step whose own commit stored a wait `Open` reads that id's pending events
once more". Its words "as `settle_wait` does" now read "as `settle_wait` does, under the verb's fence", and its
words "`register_wait` then returns `Completed`, or the state `settle_wait` reports" now read "`register_wait`
then returns `Completed`, or the state `settle_wait` reports, or `Open` where the fence refuses the look's
commit, whatever the wait's stored state is by then". It corrects in the same way the last bullet of decision 7
of the tasks, ledger and gate specification (#52), whose words are "a `register_wait`, or a step, whose own
commit created a wait `Open` reads that id's pending completions once more, to the end, and where the matching
helper returns one it settles the wait in a second commit, as `settle_wait` does" and "`register_wait` then
returns `Completed`, or the stored state where the second commit does not apply".

**The rule, for the look alone.** The look settles through one private plan, `settle_under`, that takes an
optional lease. `look_again` passes the verb's lease, and `settle_wait` passes none. Where a lease is given,
each transaction of the plan starts with that lease's fence: the commit that settles the wait, and the commit of
the event alone beside a wait another writer settled. `settle_wait` as a host verb keeps its signature, commits
with no fence and keeps every answer. The look passes the wait its verb's own commit stored for the lease's
task, and every kernel writer keeps a wait's task, so the fence judges the token of the task whose rows the
settlement writes; a debug build asserts that match at each load of the wait. A writer that is no kernel verb
stands outside this rule. A lost lease does not stop two other commits, each by its own published
decision: `dispatch`'s outcome commit and a receipt, which are facts of the destination and carry no fence
(`11-the-reference-kernel-s-verb-bodies.md`, `61-the-publisher-s-rules-one-write-across-holders-unknown-as-a.md`).

**The fence is the first guard.** For a valid transaction on an available store, the record store's contract
judges the guards in list order and returns the first failure, so the first commit attempt a look makes after
its lease is lost meets `Fenced`, which the kernel maps to `LeaseLost` and which ends the attempts at once. A
store that answers `Unavailable`, which takes precedence over every judged result, ends the attempts as well.
A look therefore makes at most one commit attempt after its lease is lost, and no further plan, and that attempt
writes nothing. A `Conflict` the look meets while its token still holds, as behind a renewal that moved the task
row, starts a further plan while plans of `ATTEMPTS` remain, and a look whose last plan conflicts answers `Open`;
where the lease is lost before a further plan commits, that plan's attempt is the one the bound counts. A look
that needs no commit makes none.
The look adds no read: it makes the reads it made before, and each of its commits holds one guard more.

**The answers (rows C17 and C18).** Where the fence refuses the look's commit, the look writes nothing and the
verb answers from its own commit: a step answers `Ok`, and a registration answers `Open`, the state its own
commit stored, whatever the wait's stored state is by then. The refused look leaves the wait and its completion,
the completion's binding among them, as the verb's own commit and the other writers left them; a host's `bind`
or offer can change them later. In the graded schedules, which take the completion in unbound: behind another
worker's claim the wait stands `Open` and its completion `Pending` and unbound, and a host's `settle_wait` with
that completion answers `Settled` in a commit with no fence; behind a cancel the wait keeps the cancel's row and
the completion stands `Pending` and unbound, and a host's offer of it answers `AlreadySettled(Cancelled)` and
marks the completion `Handled` and bound to the wait's task.
A look that finds the wait settled and its completion handled makes no commit and answers the stored state, as
before, under a live or a lost lease.

**What the repair gives up.** In the window between the verb's own commit and its look, a completion that
lands behind a lost lease reaches its wait only through a host's offer to `settle_wait`; before this change the
stale look settled it at once. A wait still `Open` becomes eligible for `next_work` at its deadline: a poll that
lists it offers the first eligible completion in the first page of the id's pending events, which need not be
the one the refused look found, or a timeout where no eligible completion stands in that page. The deadline
itself changes no row, and a host applies the offer. A wait settled before `next_work` reads the due index is
absent from that read. If another writer settles it after the index read, the poll can still return an offer;
`settle_wait` checks the wait again. A completion still `Pending` beside a settled wait reaches it when a host
offers its id to `settle_wait`. A successor that repeats the registration finds the wait stored and takes no look,
since a registration that finds its wait stored takes none.

**Nothing becomes unreachable.** A look whose commit the fence refuses writes nothing, and so does a look whose
read fails, which the kernel already answers `Open` for: the wait and the completion stay as the other writers
left them, and `settle_wait` settles a wait still `Open` or handles a pending completion beside a wait another
writer settled. A look commit that answers `Unavailable` may still have applied, as
`58-the-staged-finish-a-completion-beside-its-settled-wait-and-a.md` records, so the verb's `Open` reports its
own commit and not a fresh read of the wait.

**What decision 12 weighed.**

- A second read of the lease ahead of the look. A claim can still land between that read and the look's commit,
  so the read narrows the window and leaves it open.
- The fence behind the task's version check. A claim moves the task row, so the check would answer a conflict,
  the look would plan again while plans remain, and the fence would refuse that plan; as the first guard it
  refuses the first attempt the look makes after its lease is lost.
- `register_wait`'s answer behind a refused look. `Open` is the state its own commit stored. Reading the wait
  again would cost a read that R19 of the specification does not list, and the caller's lease is lost in every
  schedule that reaches that answer.
- The form of the private plan. An optional lease, against the leases module's helper `guarded`, which builds a
  check of the task at one version ahead of the fence while the settlement chooses its task entry last; and
  against a starting transaction that the caller builds, which would let a caller add any guard, and no caller
  needs one.
