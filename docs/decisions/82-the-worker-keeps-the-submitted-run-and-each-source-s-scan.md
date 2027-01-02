# The worker keeps the submitted run and each source's scan
Area: Worker loop

This replaces the retained-state list and qualifies the end and relay rules in
`82-the-worker-is-a-value-its-caller-steps-and-its-relay-answers.md`. A caller steps even a quiet run at least
every 10,000 ms of store time: renewal and deadline checks happen in passes. `NotStarted` means no submit answered
`New` or `Duplicate`; a submit with an unknown outcome may still have started the peer. The worker therefore keeps
the submitted run ID until `stop` takes it. `Drop` stops that run once without a commit and catches a panic from
`stop`, forgetting its payload to avoid a second unwind. If the caller resumes after a pass panics with a run
still held, the next seeking pass stops that run before seeking work.

In addition to the phase, lease, run ID, deadline and unknown-submit count, intake needs each distinct source's
page key and remaining page budget (or a count still to retry), and retry state for known completions. These
survive passes; tallies and replies do not. The first-page timestamp of `82-a-page-of-new-events-ends-the-scan.md`
is historical: `82-the-pending-count-bounds-each-source-s-scan.md` replaces it with the pending count so even
full pages with equal timestamps can wrap.

An end reports what the worker observed. A cancel seen by `renew` or `dispatch` ends the run as `Cancelled`;
a fenced step, wait or effect request can see `LeaseLost` because cancellation advanced the token. A takeover
leaves the task with its new holder. An unavailable final step leaves the task as stored. A committed park or
finish ends the run as `Parked` or `Finished` even if `answer` fails; a completion may already have moved the
parked task from `Waiting` to `Pending`. Other answer failures end the run as `AnswerFailed` without repeating
the verb. Ending the run commits nothing.

The relay checks ownership again inside every `commit_own_step` plan. A wait registered by another task after
the relay's first read therefore yields `WrongTask`; direct `commit_step` callers keep their original rule.
If another handle settles an operation between the relay's read and dispatch, the relay replies with its state:
`Confirmed`, `Failed` or `Unknown`. `Turn::refused` records a kernel error sent to the error map. A refusal based
on the relay's own loads can leave it empty even after a verb ran. `Turn::dispatched` records the call itself.

The former exception for contention from `dispatch` treated it as an unknown outcome.
`82-the-relay-answers-contention-with-busy.md` mapped every `KernelError::Contended` to `RunRefusal::Busy`.
`82-a-busy-reply-keeps-the-same-effect-identity.md` states the lead's ruling that brings the exception back: a
`Contended` of `dispatch` is answered as outcome unknown, since part of the effect request, including delivery, can
already have applied, and every other `Contended` as busy. The run retries the same action identity.
