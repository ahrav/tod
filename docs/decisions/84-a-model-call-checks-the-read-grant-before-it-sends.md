# A model call checks the read grant before it sends
Area: Kernel verbs

This adds to `80-model-call-is-the-one-path-to-a-model-reserved-before-and-se.md`. `model_call` sends the run's stored checkpoint, its stored inputs and outputs and the appended bytes, which are the task's context in its compartment. Before it quotes and reserves, `model_call` now reads the task's scope chain and answers `Denied(Read)` where a scope of the chain does not read the task's compartment, with no hold placed and nothing written or sent. The check reads the chain once per call, as `job_log` does for a job's log, so a grant revoked between two calls of one run denies the second on the same lease, and a grant restored admits the next.

The reason: a run's stored context was read under a passing gate at the wake, and a revocation took effect only at the next wake; a model call is a send of the compartment's data to a port outside the store, so the host admits it against the current grant at the moment it executes.
