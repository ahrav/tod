# How each part of #72's blocking condition is met
Area: Service

`82-either-worker-entry-point-requires-pause-enforcement.md` holds #72's blocking condition: before the first
command of the binary that runs a worker, a pause must stop worker claims and the run's model and tool calls, a
task's restarts must be bounded, and the facts of a task must be joined. The service's entry is the first code
that runs a worker outside a test, so this ticket states how each part is met at its head.

- The pause. `claim` refuses under the store's pause (`215-claim-refuses-under-the-store-s-pause.md`), and the
  service's step function reads the store's scope row ahead of every pass of a seeking worker and calls the
  take-in alone while the store is paused. A run held when the pause lands ends by its own finishing step. The
  fixed peer makes no model call and no tool call, so no run of the service has a model or tool call for the pause
  to stop; the first peer that makes one returns to this question.
- The restart bound. `claim` refuses a task whose count of grants with no committed step stands at
  `RESTART_BOUND` (`215-claim-refuses-a-task-at-the-restart-bound.md`).
- The join of a task's facts. #72's decision 10 stands for the fixed run, held by the cases of what one run
  leaves: one arrival ends as one event `Handled` and one task `Done` with a count of 0 and no operation, wait,
  note or spend row (`sv_16_the_peer_asks_twice` of `crates/tod/tests/serve.rs`).

The binary still holds no command that runs a worker; the word `serve` enters with PR8 of issue #209.
