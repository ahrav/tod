# A runner made to drop ended logs empties a run's log at its end
Area: Ports

`InMemoryRunner` gains a constructor beside `default()`, `InMemoryRunner::dropping_ended_logs()`, which sets one
flag of the runner's state, `drops_ended_logs`. On a runner made by it, `Run::end` assigns `Vec::new()` to the
run's log where a runner made by `default()` pushes `Ended(cause)`, and `stop` pushes no `Stopped`. An ended
run's log is then empty and stays empty, and the list's allocation is released at the end; a `clear()` would
keep its capacity. A live run's log reads as on a runner made by `default()`. `poll` and `answer` keep their
code: neither logs on an ended run. A runner made by `default()` leaves the flag unset and logs every entry in
the order it logged before. The flag is set once, at the value's making, so no value switches between the two
behaviors within its life.

The service's `peer::runner` makes its runner by the constructor, so `wire::Fixed::default`, which builds its
runner through `peer::runner`, and every caller of the wired value, `tod load concurrent` and the drills among
them, take the option through unchanged code. No method or sentence of the trait `Runner` changes, and no
caller of the port sees a change.

The log leaves at the run's end in the runner: inside the `answer` or the `submit` whose peer move is
`PeerMove::Exit`, or inside the `stop` that ends a live run. That moment is safe because nothing reads the log
at any later moment but a test:

1. The trait has four methods, and none answers a run's events. `RunEvent` is the entry type of the adapter's
   own `log`, and no file under a crate's `src` or `benches`, under `sim/` or under `crates/xtask` calls
   `InMemoryRunner::log` or names `RunEvent` outside `runner.rs`.
2. The worker holds `Arc<dyn Runner>` and reaches the four methods alone.
3. A worker made anew starts with no run held, and the service makes its runner anew at each start, so a
   restarted service holds no earlier run. The worker mints a run's `CorrelationId` at each wake, and no record
   stores it; what a restarted worker reads again is the task's rows of the record store. Two port families
   built from one seed can mint an earlier run's id, and a wake's first `submit` answered `Duplicate` then ends
   the wake (`82-a-first-submit-answered-duplicate-starts-no-run.md`); a worker reaches any run through the
   four methods of reason 1 alone, so an id that names an earlier run reaches no log.

The worker's `stop` behind each end was weighed as the moment. For a finished run the worker calls `stop` in
the pass of the `answer` that ends the run, with no port call between the two, and `stop` carries the run's id
and task alone; a run that ends with no `stop` behind it would keep its log.

On a runner made by the constructor a run keeps its entry of `State::runs` and of `State::order` for the
value's life, and no log. `runs()` lists the id at its place of acceptance, `submit` answers `Duplicate`,
`poll` answers the end, `answer` is `Refused` and `stop` is `Ok`, as on a runner made by `default()`. `log(id)`
answers the empty list, as it does for an id with no accepted run; `runs()` or `poll` tells the two apart. The
removal of an ended run's record would change the port's sentence "each id stays accepted for the adapter
value's life", in the rustdoc of `conformance`, and is outside this decision, as is a bound on `State::runs`
and `State::order`.

The measurement: the service ran through `tod::serve::entry` in a transient user unit with memory accounting,
fed 6,000 deliveries of 1-byte bodies, 200 at a time, each batch waited on to its ends, on Linux 6.18
(aarch64) with the root on XFS. The `anon` figure of the unit's `memory.stat`, read two seconds behind the
settled start and two seconds behind the last end, read:

| Tree | First reading | Second reading | Bytes a delivery |
|---|---|---|---|
| Base, the default branch at `da761b47` | 1,478,656 | 30,765,056 | 4,881 |
| `1cc97dfe`, the runner of `peer::runner` made by the constructor | 1,478,656 | 8,368,128 | 1,148 |
| `f30f0cc1`, the same production code with its tests | 1,478,656 | 8,384,512 | 1,150 |

The figure is the second reading less the first, divided by 6,000, so an allocation made once between the two
readings counts in it beside each delivery's growth. What stays a delivery beyond the run's record is not
attributed by this measurement; the candidates are the page caches of the stores' connections and the
allocator's own bookkeeping.

Two sentences of earlier entries narrow:

- `docs/decisions/76-the-runner-polls-answers-and-stops-a-run-with-a-scripted-pee.md`: "its controls are
  `on_submit`, `fail_next`, `runs` and `log`". The constructor `dropping_ended_logs` joins them, and
  `InMemoryRunner` keeps `Default`.
- `docs/decisions/184-a-run-belongs-to-the-task-of-its-accepted-submit.md`: "Each `stop` call under an accepted
  id for the run's task logs one `Stopped`; a refused `stop` returns ahead of the log." The sentence holds for a
  runner made by `default()`; on a runner made by `dropping_ended_logs` no `stop` logs.

The record SV-16 of the catalog of issue #216 reads "the runner's log reads two requests and the end". The case
`the_fixed_peer_asks_for_the_context_then_commits_one_finishing_step` of `crates/tod/tests/serve.rs` reads the two
requests from the live run's log, ahead of answer 2, and the end from `poll`, which answers `Ended(Exited)`; the
ended run's log equals the empty list.
