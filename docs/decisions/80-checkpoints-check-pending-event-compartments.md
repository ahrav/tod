# Checkpoints list pending event ids of any compartment
Area: Kernel verbs

This entry states the compartment rule of step 3 of
`80-begin-run-stores-a-run-s-checkpoint-once-as-ids-and-state-na.md` for pending events. It follows
`57-pending-event-ids-of-any-compartment-the-task-row-in-the-wak.md`. Intake stores each event in its source
cursor's compartment and binds it to the task an arrival names, so a task can hold a pending event of another
compartment. Entry 57 rules that such a binding leaves the task wakeable: the pending list holds the id of each
pending event bound to the task, whatever the event's compartment, and a listed id grants no read.

`begin_run` follows that ruling. The checkpoint lists the id of every pending event that `wake_context` lists,
in ascending order, each as one `event` line. The ids come from the index read of `wake_context`; `begin_run`
reads no event row by its key and stores no byte of an event's payload, and `read` judges the event when the run
asks for it. A task with such an event therefore begins its run, and the run's turns go on from the stored
checkpoint. For an operation or a wait of the task in a compartment other than the task row's, `begin_run`
answers `WrongTask` before it writes a blob or an entry, as step 3 states.

An earlier text of this entry, which never reached the default branch, had `begin_run` answer `WrongTask` for a
pending event of another compartment as well. The delta round of pull request 157 (finding C6) showed that the
kernel's own intake creates that binding, so the task could begin no run while the event was pending. The case
`acceptance::p5::checkpoint_rejects_rows_from_another_compartment` binds such an event through `Kernel::intake`
beside an event of the task's compartment, and sees the checkpoint stored with both ids, the wake context's list
complete, the event row unchanged and a turn of the run answered.
