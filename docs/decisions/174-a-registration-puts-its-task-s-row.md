# A registration puts its task's row
Area: Tasks, ledger and gate

Decision 8 of the specification of the kernel's preconditions of the first deployment (#156), with its rule
R12: no interleaving leaves a finished task with an open wait. Of a `register_wait` that stores an `Open` wait
and a finish under one lease that overlap, the one whose commit lands second is refused. A registration that
stores its wait settled and lands first leaves the finish to commit on its next plan.

**The registering commit.** Its one guard is the lease's fence. Its puts are the task row, the wait, and the
completion where one is stored, in that order. The task put equals, field for field, the row that the lease
check read, under the version read with it, in place of a check of that version, as `request_effect` puts the
task row for a new operation. A registration of a wait found stored still commits nothing, and a stale lease is
refused before any put (R17).

**The two orders.** A finish planned before the registration's commit puts the task row under the version it
read, so its commit conflicts on the task's key; its next plan reads the task's open waits again, finds the new
wait and is refused `IllegalTransition`, or, where the registration stored the wait `Completed`, finds none and
commits `Done`. A registration planned before a finish's commit conflicts on the task's key in the same way; its
next plan reads the task `Done` and is refused `IllegalTransition`, since a new wait needs a `Running` task. So
every commit that stores a new wait of a task puts the task's row, and the row's version guards which waits the
task has, as #52's decision 6 says of its operations. The row does not guard a wait's state: a plan that needs a
wait still `Open` checks that wait's row, as a park's witness does.

**What changes for a caller (row C10).** The registration's answer is the same. A finish planned before a
registration that leaves an `Open` wait conflicts and is refused `IllegalTransition` at its next plan, where it
answered `Ok`. Every call that read the task row before the registration's commit and checks or puts that row
plans again while plans remain of the kernel's eight, and answers `Contended` past them, as before: a settlement
of another wait of the task, a dispatch mark, a renewal, an intent, a cancel, and a step. A step refused before
that commit is judged again in the same way, so a park refused for want of an open wait commits where the
registration left one `Open`, and is refused again where it left none. A lease lost between the registration's
plan and its commit answers `LeaseLost` one plan sooner, and at the eighth plan `LeaseLost` where it answered
`Contended`. At a task version of `u64::MAX` the put conflicts where the check passed, and the call answers
`Contended`. The commit holds one put where it held one check, so it makes the same port calls.

**The entries this one corrects.**

- `11-the-reference-kernel-s-verb-bodies.md`, in its bullet on leases: "The commits of `register_wait` and
  `dispatch`'s mark check the task's store version before the fence" stays true of the dispatch mark alone. The
  commit of `register_wait` holds the fence and puts the task unchanged under its version, as `request_effect`
  does, and the rest of that sentence holds for both: a cancel, a takeover, a finish or a change of the task's
  scope between the read and the commit makes the verb read the task again. The leases module's helper `guarded`,
  which builds the check and the fence, stays for the dispatch mark.
- `58-the-staged-finish-a-completion-beside-its-settled-wait-and-a.md`, in its paragraph on what waits: "a
  registration that overlaps a finish under one lease is not seen by that finish, since a registration puts no
  task row" no longer holds. Such a registration and the finish conflict on the task's key, and the later of the
  two plans again.
- #52's decision 6 and its catalog record W-5: "The wait check holds where the calls under one lease do not
  overlap" now holds across them.

**The cases.** Two hooked rows of the package 3 acceptance file hold the rule: a peer's registration under the
same lease behind a finish's read of the task's open waits, with an open wait and with a pending completion as
its inputs, and a renewal inside a registration's commit, behind which the stored task is the renewal's row one
version above the renewal's. The verb test `no_verb_scans_a_record_kind` holds the commit's put keys, the
task's and the wait's. The verb test of a finish inside a registration's commit stands as before, as a control.
