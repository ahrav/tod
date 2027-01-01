# No session starts while the window of model calls has no room
Area: Service

Ticket 744. The model access adapter admits a number of units a region in each window of 105,000 ms
(`544-a-region-s-budget-admits-a-call-before-its-child-starts.md`). The service asked that account at the call alone, so
a session could start in a full window, lose its first call and end with its grant counted.

**One account, asked twice.** `Budget::look` judges a call under the lock of the starts, by one clock and one sum of
units, and `Budget::admit` records the start behind it. `ModelCli::room` makes the look alone: it spends no correlation
id and records nothing. It answers `Ok`, `Overloaded` with no room now, or `Invalid` above a region's whole budget.

**The worker asks.** `Worker::with_room` takes the look and the longest wait of a call. `Made` hands the look on, and
`Stepper::for_projects` gives it to the worker with `WINDOW_MS`.

- *Ahead of a claim.* Under `Overloaded`, `claim` returns ahead of its first read. The pass goes on with its take-in.
- *At a provider call of a running session.* Under `Overloaded` the request stays pending and the pass reads `Quiet`.
  Each later pass renews a due lease, takes in and asks again. A call that reads `Invalid` is relayed at once.

**What a first call weighs.** The look ahead of a claim takes the longest first body that this worker has polled, and 0
bytes ahead of the first one, which leaves the framing and the output limit. A first body above a region's whole budget
is not kept, so it neither lets every start pass nor stops every start. Where the figure reads too low, the first call
waits by the rule above. Where it reads too high, a start waits for more room than it needs, one window at most.

**How long a call waits.** A call is relayed once the store's clock reads 105,000 ms past the pass that first left it.
The loop passes at least every 5,000 ms, a call ends by 45,000 ms and its reap by 2,000 ms, so an answer comes up to
about 157,000 ms behind its request. The configuration of the placed program sets both of its timeouts to 1,200,000 ms
(ticket 553, line DH-13, on a worker). That is a reading of a setting, and no play of the wait is made yet.

**A pause ends the wait of a call.** Once the store is paused, the next pass relays the waiting call and the pause
refuses it. The runbook pages `a-deploy-of-a-new-build.md` and `a-scope-at-its-cap.md` give a pause 60 s to bring
`leases_held` to 0, and have the operator stop where it does not.

**What still counts.** A call with no room at the end of its wait, a refusal of the provider and a session at the run's
limit of 600,000 ms each end as before, and the grant counts. That limit and the unit's own go on while a call waits.

**Why a wait and no count taken back.** A session that needs more calls than one window gives would be cut, pay again
and be cut again, and the count is the one bound on that cost. With a wait its paid calls bring their report.

**The landed sentences that end.**

- `671-a-running-pass-with-a-renewal-left-due-hands-out-no-provider.md`: "Once the renewal stands, that pass takes in by
  the rule of #276 and relays the call." It relays a provider call by the rules above.
- `docs/runbook/a-first-configured-start-on-a-fresh-root.md`, point 10: "The journal holds the line below for a task
  every 30 s for up to eight grants, then none for about 5 minutes." and "In the one row played, with the working places
  (`var/tod/agent/work/`, the directories' file) kept empty, that was no stuck service: 65 of 65 tasks were done by 547
  s, none lost and none charged twice." and "The line alone does not tell this wait from a fault of the provider, which
  prints it too (`Cause::word`, `crates/tod/src/peer/mod.rs`)." This wait prints no line now.
- The same page, point 9: "A set sent again met about 32 calls a region in one window of 105 s (`WINDOW_MS`,
  `crates/tod/src/serve/agent.rs`), at `TOD_REGION_UNITS` of 100,000 with two regions, and the sessions past them ended
  with no result (played, one row: one host, one setting and one size of a call; no bound)." Those now wait.

**Limits.**

- One worker holds one session, so a session that waits keeps the worker. The next room goes to its call and not to a
  neighbor's first one. The neighbor is served behind it, in the order of the index.
- A task that would end with no model call, such as a repeat that cites its report, waits for room too.
- A walk of the claimable tasks that stands midway keeps its place, and the loop waits once in 65 passes meanwhile.
- A share of turns for each project is another piece of work. An outside reader on a second project saw one worker fill
  the window with calls of 1 s and of 1.5 s, and not with calls of 2 s (findings 399 and 407). It found two ways out by
  hand: a lowered share, and a window ten times as wide, which left a bundle behind 674 tasks (findings 416 and 417).
