# An operation keeps its id between two states
Area: Invariant tests

The sealed cases judge a stored operation at a kill cut by its destination, task, compartment and hash, so a
kernel that commits two intents with their ids swapped between destinations, and corrects them in a later
commit, passes them. The oracle closes that gap with a step function, `i2_a`: an operation stored in the earlier
of two snapshots stands in the later one under the same id, with the same task, destination and compartment,
and a change fails under I2.a. The one change of task it allows is the replace rule of "The operation id hashes
four inputs and nothing else": while an operation is `Intended`, a later request replaces its task, so an
operation `Intended` in both snapshots may pass to another task that serves the same finding in the same
compartment. Both tasks qualify in the earlier snapshot, and the receiving task still qualifies in the later
one, so a commit that rewrites the receiving task's finding or compartment beside the transfer fails. A
goal-serving task's operation id takes the task's id, so a goal-serving operation keeps its task, and from the
dispatch mark on the task is fixed: a pair in which an operation returns to `Intended` from any other state
fails I2.a. Where both snapshots store the task that keeps an operation, its `serves` and its compartment are
equal in both, and a difference fails I2.a as a changed action under a kept id. The check compares those two
stored fields and derives no id; the kernel test of issue #61 compares the derived id with the stored one
(`24-operation-id-limits`). An operation's id at one task, effect kind and destination never changes, and two
kinds at one task and destination are two ids. The operation record stores no effect kind, so the rule keys on
the stored id, which the kind enters, and holds each id to its task and destination; a new id at a task and
destination that already hold one may be another kind's, and `end_work`'s I2.c judges a row with two at the end.
`check_step` runs `i2_a` after the three step functions of the table, so the engine's check after each change
applies it to the state before and the state after. I2.a is the clause of invariant 2 that one logical action
keeps one identity across attempts.
