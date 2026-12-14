# Checkpoints and job inventory follow task placement
Area: Worker loop

A task index identifies candidate operations and waits. A wake context includes a candidate only if its compartment matches the task's compartment. Pending event IDs remain notification handles. The checkpoint preserves the wake context's order and checks supplied job probes against the open wait and its tool note. A supplied probe with no stored wait can still describe a synthetic job.

These filters replace the wake membership rule in `57-lease-renewal-the-work-queue-the-wake-context-and-a-cancel-t.md` and the supplied-probe rule in `80-begin-run-stores-a-run-s-checkpoint-once-as-ids-and-state-na.md`.

This replaces the job inventory read rule in `81-run-tool-and-ask-person-have-bodies-and-jobs-and-job-log-joi.md`. If the open-wait index contains no row for the task, inventory needs no task read. On the first indexed wait, inventory reads the task and its scope chain. It filters by the task's compartment and rechecks the versions before returning, even if every candidate was filtered out. Two matching foreign rows, a wait and its note, cannot establish the task's authority to read either row.
