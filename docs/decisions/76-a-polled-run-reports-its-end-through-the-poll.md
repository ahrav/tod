# A polled run reports its end through the poll
Area: Ports

This entry narrows one sentence of the M0 contract's C9 (#1) for the runner, by the decision panel's ruling
`ask:c8-run-end`. "Port traits are synchronous and object-safe" says that work which outlasts a call is submitted
under a correlation id and that its completion arrives later as an intake event, and "Six ports are called at M0
and thirteen are provisional" gives `Runner` one submit method keyed by the wake's correlation id. Both now read
with this narrowing: an adapter whose run outlives its caller publishes the completion as an intake event that
carries the run's correlation id; a run that its caller polls reports its end through the poll. `Runner` is such a
port. Its run reports `RunPoll::Ended` with its first cause, no wait stands under the run's id, and no end-of-run
event is published.

The reason is the staged finish of tasks, the ledger and the gate (#52's decision 6): a finishing `commit_step` is
refused while a wait of the task is `Open`, so a wait registered for the run would refuse the peer's own finish
and, after a killed supervisor, the successor's finish. The host polls the run it supervises, so the poll is the
one place where the end is read. `Submitted` keeps its sentence on the completion, which the model access and
sandbox ports share, and `Runner`'s doc states the narrowing.
