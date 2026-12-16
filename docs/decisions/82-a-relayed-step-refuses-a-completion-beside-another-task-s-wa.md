# A relayed step refuses a completion beside another task's wait
Area: Worker loop

This adds one refusal to the relay's step, `commit_own_step`, beside the rule of
`82-the-worker-keeps-the-submitted-run-and-each-source-s-scan.md` that the relay checks ownership inside every plan.
It leaves the direct `commit_step` as `58-the-staged-finish-a-completion-beside-its-settled-wait-and-a.md` states it:
there the completion rule "reads the wait of the event's correlation id whatever task that wait serves". The decision
panel did not confirm the decline of review finding C23 of round 2 on pull request 151, and the lead took the change.

A step lists a pending event as handled, and the event carries a correlation id. Where the step does not name the wait
of that id, the plan loads it. In a relayed step the plan now answers `WrongTask` where that stored wait belongs to a
task other than the lease's, before the wait's state is read. The waits a relayed step names are already the lease's
own or refused, so the rule covers every wait whose state the completion rule consults. An absent wait, and an own
wait that is `Open`, are refused with `IllegalTransition` as before, and an own settled wait admits the mark.

The ground: the event is bound to the lease's task, but its correlation id can name a wait of a task the run has no
claim on. The direct verb judged the mark by that wait's state alone: `IllegalTransition` while it was `Open`, a
committed mark once it had settled. Through the relay those two answers reached an untrusted run as the refusal
invalid and as `Stepped`, so a run could tell whether another task's wait had settled, and could mark a completion
handled on the strength of it. The relay now gives one answer for both states and commits nothing. That answer still
tells the run that another task's wait stands under the id, as a registration of the id does. The refusal is
`WrongTask`, which the relay's map answers as the refusal wrong task and which keeps the run.

The direct verb keeps decision 58's rule because its callers are the host's own code and the cases of #58 pin it:
`finish_beside_other_tasks_wait` of `crates/tod-kernel/tests/acceptance_p3_finish.rs` stands as it was. The take-in's
offer of such a completion to the wait is refused with `WrongTask` by `settle_wait`, as before.

The case `step_refuses_a_completion_beside_another_tasks_wait` of `crates/tod-kernel/tests/acceptance_p5_loop.rs`
stores a pending completion bound to the worker's task under the correlation id of another task's wait, and has the
run finish with the events its wake context lists. With that wait `Open` and with it `Cancelled` the step is refused
with `WrongTask`, replied as the refusal wrong task, with every record as it was and the run kept. A third leg
registers a wait through the relay, times it out and lists a pending completion of its id: the finish commits.
