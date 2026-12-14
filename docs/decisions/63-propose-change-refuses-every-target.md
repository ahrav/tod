# `propose_change` refuses every target
Area: Tasks, ledger and gate

Decision 15 of the tasks, ledger and gate specification gives `propose_change` its body. It replaces the
sentences of "`propose_change`: a run's one path to a change of a scope or a judge record" that refuse by target
(a `Scope`, an owner `judges` link or the `Subject` such a link starts from) and that leave the verb returning
`NotBuilt`: the verb never returns `Ok` and never `NotBuilt`. The words of "Lease renewal, the work queue, the wake
context and a cancel that reaches the task tree" on `propose_change` staying `NotBuilt` no longer hold; of that
entry's verbs, `run_tool` and `ask_person` alone stay `NotBuilt`. It answers in this order:

1. `NotFound` for an absent task;
2. `TaskCancelled` for a cancelled task, before the fence;
3. the fence: `NotLeased` for a task no claim leased, `LeaseLost` for a stale token;
4. `IllegalTransition` for a task that is not `Running`;
5. `Denied(Oversight)` for every target, a key of each kind and an absent key alike, whatever the payload.

It reads no target and no payload and writes nothing: no record, store version, commit count or blob changes.
Nothing is admitted in this increment; the approval path is later work with the attention queue. A refusal that
depended on the target would tell a run which subjects are judges, and a refusal by target leaves every other
target open to a grant. The kernel's unit test `a_change_proposal_refuses_and_writes_nothing` now calls under a
lease on an absent task and expects `NotFound` for that task, with the store empty and no commit counted.

The goal that a call acts under is the scope chain, read inside each admitting call. No kernel verb puts a `Scope`,
and no goal file is loaded: `Scope` holds no text, and no criterion needs one.
