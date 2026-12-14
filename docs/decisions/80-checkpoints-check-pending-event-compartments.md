# Checkpoints check pending event compartments
Area: Kernel verbs

This replaces the compartment rule in step 3 of
`80-begin-run-stores-a-run-s-checkpoint-once-as-ids-and-state-na.md`. When building a checkpoint,
`begin_run` returns `WrongTask` before writing a blob or entry if an operation, wait or pending
event belongs to a compartment other than the task's. The checkpoint persists each pending event
id in the task's compartment, so it checks the compartment on the same event row that supplies
the id. The public `wake_context` still lists every pending event id bound to the task.
