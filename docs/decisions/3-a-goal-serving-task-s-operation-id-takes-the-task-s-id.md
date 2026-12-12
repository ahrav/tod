# A goal-serving task's operation id takes the task's id
Area: Records

This replaces the shared goal rule of "The operation id hashes four inputs and nothing else" (commit `43ccd6e`):
the sentences there that the tasks of one compartment that serve the goal share one id for each kind and
destination, and that `digest_follows_the_recorded_encoding` pins the `Goal` field as the tag byte 0 alone. The
campaign's decision panel ruled it, 3 of 3, on review finding C30.

`OperationId::derive(compartment, task, serves, kind, destination)` takes five inputs: the compartment, the task's
id, the task's `serves` value, the effect kind and the destination. Where `serves` is `Goal`, the encoded field is
the goal tag byte (0) followed by the task id's 16 bytes. Where `serves` is `Finding(subject)`, the encoded field is
the finding tag byte (1) followed by the subject id's 16 bytes, as before, and the task's id stays out of the
digest, so two tasks that serve one finding keep one id for one kind and destination. `Serves::Goal` stays a unit
variant and `Task.serves: Serves` keeps its type. The payload, the worker, the run, the attempt, the time and every
random draw stay out, as before. The encoding's version stays 1, since no id of the earlier form was ever stored.
The rest of the earlier entry stands, and "Admission reuses stored operation ids across encoding versions" applies
to the five inputs.

The reason: the kernel gives each event with no correlation id and no subject a new task that serves its scope's
goal. Under the shared rule the tasks of unrelated events would share one operation for a kind and a destination,
and every write after the first would never be sent. A variant that names the scope leaves that collision inside
one scope. The task is the durable thing that tells such actions apart, and a takeover keeps the task, so the id
holds across attempts, replacement workers and new wording.
