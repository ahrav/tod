# The worker is a value its caller steps and its relay answers as the lease's task
Area: Worker loop

`Worker` in `crates/tod-kernel/src/worker/` holds one run, does one bounded piece of work in a pass and returns what
it did (the specification's decisions 4 and 5, #72). The caller steps it at least every 10,000 ms of store time
while it holds a run (C10), `Quiet` passes included, since the renewal, the deadline and the stop of a run's peer each
happen in a pass and the worker runs no timer of its own. A pass reads the store's clock once, at its top, and judges the deadline and the
renewal by that reading; the worker's own clock mints ids alone. The renewal is due once the reading reaches the
lease's expiry less 20,000 ms, a third of `LEASE_TERM_MS` after the grant or the last renewal. `Contended` and
`Unavailable` from `renew` leave the renewal due in the next pass, `TaskCancelled` ends the run as `Cancelled`, and
every other error as `LeaseLost`.

The limits are the caller's `RunLimits`: 200 turns and 600,000 ms are the caller's working figures of C10, with no
constant for them in `src/`. A turn is every request that a poll hands over, whatever its answer: a request whose
number is above `turns` ends the run with no call and no answer. The deadline counts from the pass in which the
run started and is judged before every poll, so a silent peer is stopped at it. Three unknown submits of one wake
are the loop's constant: the third ends the wake with `stop`. `Ended(NotStarted)` says that the wake ended before a
submit answered `New` or `Duplicate`; an earlier submit that answered an unknown outcome may have started a peer, and
the end's `stop` names its run. The worker keeps the phase, the lease, the run's id,
the deadline, the count of unknown submits, the run id of its last `submit` until a `stop` names it, and
each source's page key with the pages left in its scan, and no tally and no reply.

The relay answers each request with one run-side verb under the worker's lease, acting as the lease's task, and
decides from typed requests and stored rows; it decodes no byte that a run supplied. Its map from each
`KernelError` to a reply, a refusal or an end is one match with no wildcard arm, under
`#[deny(clippy::wildcard_enum_match_arm, clippy::match_wildcard_for_single_variants)]`. A lost lease, a cancel and
an `Unavailable` final step end the run with no answer. A cancel ends the run as `Cancelled` where `renew` or
`dispatch` meets it first, and as `LeaseLost` where a step, a wait or an effect request meets it first, since
`cancel_task` raises the fencing token. `LeaseLost` also covers a takeover and every other refusal of the lease, so
an end cause says what the worker saw; a caller that needs the task's outcome reads the task's record. At every end the host calls `stop` once, where a `submit`
was made under the run's id, and commits nothing: a committed `Park` or `Finish` leaves the task `Waiting` or
`Done` (a park whose wait met its completion in the look after its commit may already have returned the task to
`Pending`), a cancel leaves it `Cancelled`, a takeover leaves it with its new holder, an `Unavailable` final step leaves
it as the record holds it, and every other end leaves it `Running`, listed one millisecond past its expiry. A committed `Park` or
`Finish` ends the run as `Parked` or `Finished` whatever `answer` returned. Any other failed `answer` ends the run as
`AnswerFailed`: any commit the request made stands, no verb runs again and no reply is kept. `Turn::refused` holds
the kernel's error wherever the error of a kernel call went to the map, the kernel's own read of a stored operation
among them, and the `Contended` of a `dispatch` below. It is none where the relay refused from its own loads, before
a verb or after one that returned `Ok` (the load after `register_wait`, an absent operation after `request_effect`),
and where it replied a state; so `None` does not show that no verb ran. `Turn::dispatched` is true wherever the relay
called `dispatch`, whatever `dispatch` answered.

The worker keeps the run id of its last `submit` call until a `stop` call names it. Dropping a `Worker` that keeps
one calls `stop` on that run once and commits nothing; a panic that `stop` raises there is caught and its payload
leaked, so a drop during an unwind does not abort. A panic inside a pass leaves the id kept: a dropped worker stops
the run, and a caller that catches the unwind and steps the worker again gets a seeking pass that stops the run
first, so no request of that run is relayed again.

An effect request is `request_effect`, then the kernel's own read of the stored operation, beside #52's decision 10.
A stored `Confirmed`, `Failed` or `Unknown` is replied as that state with no `dispatch`; an `Intended` or
`Dispatched` one is dispatched by the host that holds the lease. A `dispatch` that answers `OutcomeUnknown`, because
another handle stored `Unknown` between the relay's read and the call, replies `Unknown`; a `Confirmed` or `Failed`
that another handle stored there is replied as that state. A `dispatch` that answers `Contended` is replied as the
refusal outcome unknown, with `Contended` in `Turn::refused`: `request_effect` committed the intent and the dispatch
may have committed its mark, while the refusal busy says that contention stopped the call before it committed
(`RunRefusal::Busy`). This is the one place where the relay departs from the issue's table, which answers every
`Contended` as busy; a `Contended` of `request_effect` itself, before its intent commits, is still busy. A run that asks again with other bytes after the mark gets the id and the state
of the first bytes, and the next wake's `reconcile_task` is what confirms an `Unknown`. The relay dispatches no
effect that only a step names. Before a `RegisterWait`, and before a step for each wait it names, the relay loads
the wait's key through the kernel's own load: another task's wait is refused as wrong task and a failed load as
busy, each with nothing called. The relay then commits a step through `commit_own_step`, a crate-private form of
`commit_step` whose plan refuses with `WrongTask`, on every attempt, a wait that another task registered after the
relay's load, so a registration that races the load cannot slip a foreign wait into the run's commit.
`Kernel::commit_step` keeps its form and its rule for a direct caller.

A served cursor failure crosses with its kind alone (the specification's decision 18): the relay replies a copy of
a `SourceCursor` whose stored failure keeps its time and kind and holds an empty detail, and the stored row keeps
its text.
