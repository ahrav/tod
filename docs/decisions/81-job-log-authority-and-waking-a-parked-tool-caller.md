# Job log authority and waking a parked tool caller
Area: Tasks, ledger and gate

This decision gives the `job_log` access rule, in place of the one in
`81-run-tool-and-ask-person-have-bodies-and-jobs-and-job-log-joi.md`, and the wake of a parked tool caller,
which `81-a-refused-or-unavailable-submit-is-a-second-writer-of-cancel.md` states with it. The other rules in
those entries stand. The clause of `58-a-park-takes-no-completion-that-its-step-leaves-unlisted.md` that only
`settle_wait` wakes a `Waiting` task no longer holds, since the fenced cancel of a refused or unavailable submit
puts a `Waiting` task `Pending` in the commit that cancels the open tool wait; the other rules of that entry
stand.

`job_log` requires the lease's task to own the wait, the task, wait and tool note to share a compartment,
and every scope in the task's chain to grant read access to that compartment. A task, a wait or a note outside
that compartment, a chain that does not resolve and a scope that withholds the read each answer `Denied(Read)`,
judged ahead of the log read. After the sandbox supplies bytes, the kernel checks the versions of the task, wait,
note and scopes it used. A changed version discards the bytes and starts a fresh bounded attempt. This ensures
the lease and grants held when the sandbox read the bytes. A failed validation read returns no bytes. Where every
attempt found a changed version, `job_log` answers `TaskCancelled`, `LeaseLost` or `NotLeased` where a fresh
lease check finds one, and `Contended` otherwise. The read commits nothing.

When a submit definitively fails, the fenced cancel settles an open tool wait. If the task is parked,
the same transaction changes it to `Pending`, as completion and timeout do. Otherwise the cancel checks
the task version and writes only the wait. This prevents both a parked task with no wake-up and an open
wait for a job the sandbox refused. A later timeout observes the cancellation and makes no change.

On a conflict before submission, `run_tool` and `ask_person` reuse the blob only if the fresh task row
still names the compartment that holds it. This preserves the link between the note and the stored bytes.
