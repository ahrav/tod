# `propose_change` refuses every target
Area: Tasks, ledger and gate

This entry replaces the sentences of "`propose_change`: a run's one path to a change of a scope or a judge
record" that refuse by target (a `Scope`, an owner `judges` link or the `Subject` such a link starts from), as
decision 15 of the specification of packages 3, 4 and 6 (#52) has it. The verb answers, in order: `NotFound`
for an absent task; `TaskCancelled`; the fence's `NotLeased` or `LeaseLost`; `IllegalTransition` for a task that
is not `Running`; and then `Denied(Oversight)` for every target, a key of every kind and an absent key among them.
It never returns `Ok`. It reads no target and no payload and writes nothing: no record, store version, commit
count or blob changes. A refusal that depended on the target would tell a run which subjects are judges, and a
grant honored for the proposer alone would let a run widen its own oversight. Nothing is admitted in this
increment; the approval path is later work with the attention queue.

The kernel's unit test `a_change_proposal_refuses_and_writes_nothing` calls under a lease on an absent task, so
its expected value is now `NotFound` for that task, with the store empty and no commit counted.
