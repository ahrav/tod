# The worker names its lease's task on every runner call
Area: Worker loop

This corrects `82-a-first-submit-answered-duplicate-starts-no-run.md`, which keeps its bytes, by the runner port's
rule of `184-a-run-belongs-to-the-task-of-its-accepted-submit.md`. Its paragraphs that open "The ground:" and "The
limit:" are replaced by the three paragraphs below. Its rule on a wake's first submit stays, and the case of its
last paragraph now seeds a run of the wake's own task. It also qualifies
`82-the-worker-keeps-the-submitted-run-and-each-source-s-scan.md`: the "submitted run ID" that the worker keeps
until `stop` takes it is now kept with the lease's task.

The ground: the runner keeps each run under its id with the task of its accepted submit and judges that task on
every call. The worker's five runner calls stand in `crates/tod-kernel/src/worker/mod.rs`, and the relay makes
none. `submit` names the lease's task, as before, and the worker keeps that task beside the run id it holds, so
`poll`, `answer` and the two `stop` calls, at an end of the run or the wake and in `Drop`, name it too. A
`Duplicate` therefore says that the runner accepted work under the id for this task, and a run of another task
under the id answers every call of this worker that the runner judges `Refused`. A wake's first submit under
another task's id, where the runner judges it, is now answered `Refused` where it was answered `Duplicate`, and
ends the wake by the same rule.

The arms of a wake behind an unknown submit stay. A repeat answered `Duplicate` enters the running phase: by the
port's rule that run is the task's own, so the poll, the answers and the `stop` reach the task's run under the
id. That run is the one the unknown submit started unless another worker of the same task started it, as the
limit below says. A repeat that fails `Unavailable` or `Refused`, and the third unknown submit, end the wake with
one `stop(id, task)`. Where the id's run is another task's, the port refuses that `stop` and nothing changes under
the id; where the unknown submit started the task's own run, the `stop` ends it. The third unknown submit sends
its `stop` in any design, since the worker cannot know whether its run stands, and only the port's refusal keeps
that `stop` from another task's run; a worker that sent no `stop` behind a refused repeat would protect nothing
more and would leave a run that its unknown submit started with no caller.

The limit: two workers of one task that meet on one id are not told apart. The second's first submit is answered
`Duplicate` and ends its wake, and its repeat behind an unknown submit adopts the run. A reservation handle apart
from the task would tell them apart; it waits for a design in which two hosts run workers for one task at once
outside a takeover. The task a worker names is the worker's word, so the rule keeps honest workers of two tasks
apart and is no boundary against a caller that names another task.

The case `another_tasks_run_is_refused_after_an_unknown_submit` of `crates/tod-kernel/tests/acceptance_p5_loop.rs`
holds the rule at the worker. Two fixtures share one in-memory runner through `Fixture::over`, each with its own
rig, store and port families of the same seed. The first worker starts a run X for its task and relays its first
request. The second binds its task one millisecond later by its rig's clock port, so the two task ids differ, and
its worker mints X. The runner drops its first submit with `OutcomeUnknown`, the repeat is refused, and the pass
ends `NotStarted` with no poll and no write to the second worker's store; the second worker's one `stop` of X is
refused, the first run's log stands as it was, and the first worker's next pass relays request 2 with the first
task's wake context. On the pull request's base the pass behind the repeat is `Started`.
`duplicate_first_submit_ends_the_wake` seeds its run under the minted id for the wake's own task, so its first
submit is still answered `Duplicate`; its expected values and messages stay.
