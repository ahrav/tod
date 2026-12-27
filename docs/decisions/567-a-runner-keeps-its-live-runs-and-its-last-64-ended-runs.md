# A runner keeps its live runs and its last 64 ended runs
Area: Ports

Both runners kept an entry for every run that ever ended, for the life of the runner's value. A service's runner
lives as long as its process, so its memory grew with every run. The ticket's measurement of a service under a
counting allocator read 344 bytes for each ended run in the in-memory runner, over 108,036 runs with no bend.

A runner now keeps every live run and the last N runs it recorded as ended, and drops the one it recorded first past
that. N is the constant `ENDED_RUNS_KEPT` of `crates/tod-core/src/ports/runner.rs`, 64, which both runners read. An id
inside the window answers as before: `submit` answers `Duplicate` to the run's task and `Refused` to another, `poll`
the first cause, `answer` `Refused` with "the run has ended", and `stop` `Ok`. An id past the window is free, as an id
under which no run was accepted: `poll`, `answer` and `stop` answer `Refused`, and a `submit` answers `New` and starts
one peer. An ended run stays until the runner retains N runs it recorded as ended later, and leaves at the Nth such
record. A run joins the window when the runner records it, which can be later than its end; until then it stands beside
the window. The two join rules below say when a run joins.

## The figure

64 has three grounds:

- It is above what the suites need. Each suite function accepts five runs in one value, ten where one value runs
  both, and every landed case of both crates passes at 3. At 2 a landed case of the core fails, and at 1 the poll
  suite fails over each runner that has a window.
- It costs little. At 344 bytes an entry, the service's in-memory runner keeps about 22,016 bytes of ended runs, the
  window's own list aside. The bytes of an entry of the child-process runner are unmeasured.
- It is far above the ends that can fall between one run's end and the `stop` of its worker, since a service steps
  one worker and the worker calls `stop` once at each end.

A changed figure is a decision file.

## The two join rules

**In memory, on a runner made by `InMemoryRunner::dropping_ended_logs()`.** The service and the simulation's worker
role make their runner by it. A run joins at its end: where its peer's move is `Exit`, and where `stop`
ends a run between two moves. The runner records a run that `stop` ended inside a peer's move when that move returns,
since the returning move reads the run's entry, and a `submit` of a freed id could have started a second run under it.
The factory call of a `submit` counts with the peer's first move: a run stopped inside either joins in `settle`, behind
both. Limit 3 names the runs that never reach `settle`. The run recorded first past N leaves the map and the order
list. A runner made by `default()` keeps every entry, so the test controls and the kernel's cases, which run over it,
keep their results.

**In the child-process runner.** A run joins once its child is reaped, and never at the record of its end. The runner
records the runs it reaped at its next `submit`, in the order of their ids, so an end counts at its join and not at
its instant. A run whose child is not reaped keeps its entry whatever the count, so its id cannot start a second
child. That holds behind a refused kill, behind a status wait that the system refused once the kill was sent, behind a
status wait that reports a stop, and behind a reap that the adapter's thread has yet to finish; limit 1 names each
case. The join is the first step of `ChildRunner::submit`, under the launch's lock and ahead of the check of the id. It
holds the map's lock and reads each run's state under that run's own lock. `poll`, `answer` and `stop` keep their code:
between two calls of `submit` no entry leaves the map, and a call that began on an entry ends on it. `submit` holds the
join because it is the one call that recurs: the reaper thread can reap a run behind the last call that names it.

The locks are taken in one order: the launch's, the map's, a run's state. No path takes the map's lock or the
launch's lock while it holds a run's state. No path holds a run's state across a wait on the child or on a pipe, and
a wait on the run's condition variable releases it. The join visits each entry of the map and reads the state of each
run that is not yet in the window, so a `poll`, `answer` or `stop` can wait at its lookup for the join, and never for
a child or a pipe.

## The sentences that narrow

Each sentence below holds while its run lives and until the runner retains N runs it recorded as ended later; a runner
may keep the run longer. The entries keep their bytes. The sandbox and the model access port keep the rule of the three
submit ports as it stood.

The rustdoc of `crates/tod-core/src/ports/runner.rs` and `crates/tod-runner-child/src/lib.rs`:

| Where | Before | Now |
|---|---|---|
| `Submitted`, on one value's history and on a failed call | "The rule holds within the acceptance history of one adapter value: a second value of the same adapter starts with no accepted id, and a caller that moved to a fresh value or a fresh backend keeps the outcome unknown." and "A call that fails with `Unavailable` or `Refused` accepts nothing and changes nothing under the id: an id with no accepted work stays free, and work an earlier call accepted, or may have accepted, stays as it was." | Both sentences stay for the three ports, and two follow for the runner: "`Runner::submit` applies the repeat rule to the runs that the runner keeps; the id of a run it dropped is free. A `Runner::submit` that returns an error can have dropped an ended run." |
| `Runner`, on an accepted run | No sentence | "A run counts as accepted until the runner drops it. The runner may drop an ended run once it retains `ENDED_RUNS_KEPT` runs it recorded as ended later." |
| `Runner::submit` | "One id is one run, and the run reports its end through `poll`." | "One id is one run while the runner keeps that run, and the run reports its end through `poll`." |
| `Runner::stop`, on later polls | "If `run` holds accepted work of `task` when `stop` is called, every later successful poll of `run` returns `Idle` or `Ended`, whatever that `stop` call returns." | "If `run` holds accepted work of `task` when `stop` is called, every later successful poll of `run` returns `Idle` or `Ended` while the runner keeps the run, whatever that `stop` call returns." |
| `Runner::stop`, on an ended run | "On an ended run `stop` keeps the first cause and returns `Ok` once any required cleanup is complete." | "On an ended run that the runner keeps, `stop` keeps the first cause and returns `Ok` once any required cleanup is complete." |
| `InMemoryRunner::runs` | "The accepted ids in the order of their acceptance." | "The runner returns its retained run ids in acceptance order." |
| `conformance` | "The suite stops none of the five runs it accepts, and each id stays accepted for the adapter value's life." | "The suite stops none of the five runs it accepts, and each id stays accepted while its run lives and until the runner retains `ENDED_RUNS_KEPT` runs it recorded as ended later; a runner may keep it longer." |
| `ChildRunner` | "Each `ChildRunner` keeps its accepted correlation ids until it drops, through `stop` and every end." | "Each `ChildRunner` keeps the correlation id of each run that `submit` has yet to observe as reaped, and of the last `ENDED_RUNS_KEPT` runs that `submit` observed as reaped." |

The rustdoc of `submits_once` keeps its sentence, "Every repeat is `Duplicate`, so an adapter that forgets an id once
it answers `Duplicate` fails too." It holds for the runner inside the window, and the suite repeats its ids there.

The sentences of earlier entries, each narrowed for the runner alone:

- `76-a-submit-port-s-acceptance-history-is-one-adapter-value-s.md`: "The repeat rule of `Submitted` holds within the
  acceptance history of one adapter value, for each of the three submit ports: the runner, model access and the
  sandbox." The runner's history is its live runs, its window and each ended run that has yet to join.
- `76-the-runner-polls-answers-and-stops-a-run-with-a-scripted-pee.md`: "The trait's doc states each call's rule by
  the state of the run's id: requests are numbered from 1 in the peer's order, a request stays outstanding and equal at every poll until an answer under its number is accepted, a
  repeated answer delivers nothing, `stop` ends the run as `Stopped` and drops an unanswered request, and an end
  keeps its first cause at every later poll." The last clause holds inside the window.
- The same entry, on `InMemoryRunner`: "It holds a boxed factory, so its `Debug` is written by hand and shows the
  accepted ids." It shows the ids of the runs that the runner keeps.
- `83-the-child-process-runner-s-threads-and-its-end-sequence.md`: "A recorded id answers `Duplicate`, whether its
  child lives or its run ended, and starts nothing." The id of a run that ended is recorded inside the window.
- The same entry: "The acceptance history is the adapter value's memory, so a new value knows no id." The value's
  memory now drops the run it recorded first past N, and each `submit` records first the lowest id among the runs it
  then records.
- The same entry: "The map of accepted runs has a lock of its own, taken for a lookup or an insert alone, so `poll`,
  `answer` and `stop` of an accepted run proceed while another submission starts its child." `submit` also takes that
  lock for the join, which reads the state of each run outside the window and removes the oldest entries. No child
  starts under it, and no run's state is held across a wait on a child or a pipe, so the three calls still proceed
  while a child starts.
- `184-a-run-belongs-to-the-task-of-its-accepted-submit.md`: "The rule holds for a live run and for an ended one,
  within one adapter value, as the repeat rule does." For an ended run it holds inside the window.
- `184-the-worker-names-its-lease-s-task-on-every-runner-call.md`: "The ground: the runner keeps each run under its id
  with the task of its accepted submit and judges that task on every call." It keeps an ended run inside the window.
- `216-the-limits-of-the-service-and-its-loop.md`, which quotes issue #209: "the in-memory runner keeps each accepted
  run for the process's life, so memory grows with ended runs". The limit ends: the service's runner keeps at most N
  runs it recorded as ended. Beside them stands each run that `stop` ended while its factory call or its peer's move
  runs, and each run whose factory call or move never returned, as limit 3 says.
- `371-a-runner-made-to-drop-ended-logs-empties-a-run-s-log-at-its.md`, five sentences:
  - "On a runner made by the constructor a run keeps its entry of `State::runs` and of `State::order` for the value's
    life, and no log." It keeps them until it leaves the window.
  - "`runs()` lists the id at its place of acceptance, `submit` answers `Duplicate`, `poll` answers the end, `answer` is
    `Refused` and `stop` is `Ok`, as on a runner made by `default()`." The five answers hold inside the window.
  - "`log(id)` answers the empty list, as it does for an id with no accepted run; `runs()` or `poll` tells the two
    apart." They tell the two apart inside the window.
  - "Two port families built from one seed can mint an earlier run's id, and a wake's first `submit` answered
    `Duplicate` then ends the wake (`82-a-first-submit-answered-duplicate-starts-no-run.md`); a worker reaches any run
    through the four methods of reason 1 alone, so an id that names an earlier run reaches no log." An earlier run's
    id past the window is answered `New` and starts the wake's own run. The rule of ticket 82 stays: a wake's first
    `submit` answered `Duplicate` starts no run.
  - "The removal of an ended run's record would change the port's sentence "each id stays accepted for the adapter
    value's life", in the rustdoc of `conformance`, and is outside this decision, as is a bound on `State::runs` and
    `State::order`." This entry makes that change and sets that bound.
- Record P5-PORT of the catalog of issue #72: "Requests are handed over in order, one at a time, request n again until
  answered; an answer is delivered once; an end is final; one `submit` of an id answers `New`, and no repeat starts a
  peer". It holds for a live run and inside the window. The same catalog's "the first submit of an id answers `New`
  and every later one `Duplicate`" narrows the same way.

### What a later call reads

Five sentences of the rustdoc on what a call behind a run's end reads take the bound "while the runner keeps the run":

| Where | Before | Now |
|---|---|---|
| `Runner`, on an end | "An end is final: every later poll returns its first cause, and a repeated `submit` starts nothing and restarts nothing." | "An end is final while the runner keeps the run: every later successful `poll` returns the run's first cause, and every later successful `submit` with the same `CorrelationId` returns `Submitted::Duplicate`." The doc of `Submitted` says that a call answered `Duplicate` starts nothing. |
| `Runner::poll` | "A call that ends a process-backed run returns within one bound that the adapter states (10,000 ms for the child-process runner) and answers `Unavailable` where the reap has not finished by then; the adapter finishes the reap, and a later call reads the end." | "A call that ends a process-backed run returns within one bound that the adapter states (10,000 ms for the child-process runner) and answers `Unavailable` where the reap has not finished by then; the adapter finishes the reap, and a later successful `poll` returns `RunPoll::Ended` while the runner keeps the run." |
| `Runner::stop`, on its `Ok` | "After `stop` returns `Ok`, a successful poll of that run returns `Ended` with the run's first cause." | "After `stop` returns `Ok`, a successful `poll` of that run returns `RunPoll::Ended` with the run's recorded end cause while the runner keeps the run." A run records one end cause, its first. |
| `Runner::stop`, on a late reap | "For a process-backed run, `stop` returns with an end already at work and within the adapter's bound for a call that ends the run: where the killed process outlasts that bound, `stop` returns `Unavailable`, the adapter reaps the process with no second kill, and a later call reads the end." | "For a process-backed run, `stop` returns with an end already at work and within the adapter's bound for a call that ends the run: where the killed process outlasts that bound, `stop` returns `Unavailable`, the adapter reaps the process with at most one kill across reap attempts, and a later successful `poll` returns `RunPoll::Ended` while the runner keeps the run." |
| `ChildRunner`, on a late reap | "Where the killed child stands at the deadline, the call answers `Unavailable` and a thread of the adapter waits for the child's exit, so the child is reaped with no further port call; a later call answers `Unavailable` until that reap and reads the run's end behind it, with no new grace and no second kill." | "Where the killed child stands at the deadline, the call answers `Unavailable` and a thread of the adapter waits for the child's exit, so the child is reaped with no further port call; a later call answers `Unavailable` until that reap, and a later successful `poll` returns `RunPoll::Ended` while the runner keeps the run; only the first end attempt waits the grace, and the adapter sends at most one kill." |

Beside them one sentence of `Runner::poll` changes its words and keeps its meaning: "Its errors carry the kinds
`Unavailable` and `Refused` alone." is now "`poll` returns only `Unavailable` or `Refused` errors."

These sentences of earlier decisions narrow with them. Each holds while the runner keeps the run:

- Decision 2 of issue #72: "An end is final: after the peer exits, sends what the adapter cannot judge, or `stop` was
  called, every poll returns that first cause, and a repeated `submit` starts nothing."
- `83-the-child-process-runner-s-threads-and-its-end-sequence.md`: "End of stream between frames and a failed write end
  the run as `Exited`, a wire fault and a reply that the adapter cannot encode or that passes the bound as `Broken`,
  and `stop` as `Stopped`; the first cause stays."
- The same entry: "A later `poll` or `stop` reads what that thread left: `Unavailable` before the reap and the run's end
  behind it, with no new grace and no second kill, or the final `Unavailable` that a stop status behind the kill
  leaves." A run without a reap keeps its entry, so its two `Unavailable` answers need no bound.
- The two entries of ticket 184, in the sentences that the list above quotes.

A further sentence of an earlier entry, or of the rustdoc of the two files, that states what a call behind a run's end
answers is read the same way. One such sentence of the doc of `ChildRunner` keeps its words until a later ticket on the
documents narrows it: "The first cause stays for the poll after a later reap; a failed start and the drop end their
children as far as the system lets them." The first line of the child-process crate's doc, "`ChildRunner` starts one
child per accepted correlation id.", counts an id that a later `submit` accepts anew once more.

## The limits

- **Limit 1.** A run of the child-process runner that is never reaped keeps its entry. The cases:
  - a kill that the system refused, or a status wait that it refused behind a sent kill. The child stays with the run.
    An owner's `poll`, `answer` or `stop` can try the end again, with no second kill where one was sent, and may meet
    the same refusal;
  - a child whose status wait reports a stop;
  - an end that no later `poll`, `answer` or `stop` of the owner names;
  - a killed child that outlasts the end's bound. The adapter's thread waits for its exit with no further call, and
    where that thread has ended the child stays with the run, as behind a refused status wait.

  A repeated `submit` runs no end sequence and reaps nothing.
- **Limit 2.** In the child-process runner a `submit` moves the window whatever it answers. A repeat, a refusal and a
  failed start can each drop an ended run. Where more than N runs were reaped since the last `submit`, the next one
  drops the first of them by id at once.
- **Limit 3.** In memory, a run stopped while its factory call or its peer's move runs joins the window in `settle`:
  behind the factory call and the peer's first move that `submit` makes, or behind the move that `answer` makes. A run
  whose call never returns, as behind a panic of the factory or of the peer, keeps its entry. A `stop` behind such a
  panic ends the run and leaves the entry too.
- **Limit 4.** Past the window `runs()` and `log()` read as for an id that was never accepted.

## What was weighed

A release at the `stop` behind an end turns asserted lines of the shared suite red and lets a repeated `submit` of
the id start a second run. A join in `poll`, `answer` and `stop` of the child-process runner would leave an entry
for good where the reaper thread reaps the run behind the last call that names it.
