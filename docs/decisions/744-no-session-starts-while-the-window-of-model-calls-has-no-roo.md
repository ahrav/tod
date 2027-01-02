# No session starts while the window of model calls has no room
Area: Service

Ticket 744. The model access adapter admits a number of units a region in each window of 105,000 ms
(`544-a-region-s-budget-admits-a-call-before-its-child-starts.md`). The service asked that account at the call alone, so
a session could start in a full window, lose its first call and end with its grant counted.

**One account, asked twice.** `Budget::look` judges a call under the lock of the starts, by one clock and one sum of
units, and `Budget::admit` records the start behind it. `ModelCli::room` makes the look alone: it spends no correlation
id and records nothing. It answers `None` with room, its moment with none now, or `Invalid` above a region's budget.
`Worker::with_room` takes the provider policy and its look together, so a policy that replaces another brings its own.
- *Ahead of a claim.* With no room a pass claims nothing, looks up no kept task and reads no page of claimable ones. Each
  round of a pass that could claim looks anew. The take-in goes on with its own reads. A walk of the claimable tasks that
  stands midway asks for no further pass until then, and goes on at its key. A source's scan that stands midway still does.
- *At a provider call of a running session.* `provider_turn` asks behind the checks of the lease, the scope, the pause
  and the run's own open waits, and ahead of the call's id, hold and request entry. With no room the request stays
  pending and the pass reads `Quiet`. Each of those checks, and a store that does not read, answers as it does with
  room. A call that reads `Invalid` is relayed at once. The scope's cap is judged in the write of the hold and the
  body's form by the adapter, so a call that one of these refuses waits for room first.
- *A task that has moved.* Behind its reads of the task and of the run's checkpoint, which answer a refusal of their own as
  before, each call compares the scope and the compartment of the two, ahead of the quote. Where they differ it reads
  `Unavailable`, with no blob, no hold and no send, also where it never waited, as it does for a scope since entry 764. No
  verb moves a stored task. Where a write moves the compartment alone behind the reservation's plan, the commit of the
  request refuses the call: nothing is sent, a payload with no entry stays, and so can a hold, until the next start.

**What a first call weighs.** The worker keeps the longest first body of a run that it has polled, and 0 bytes ahead of
the first one, which leaves the framing and the output limit. Each claim holds that length against the longest body of
an empty region, so behind an oversized first body a start waits for an empty region and no longer. Where it reads too
low, the first call waits by the rule above. Where too high, a start waits longer than it has to.

**How long a call waits.** At the latest behind one window of 105,000 ms, counted from the call's first look with no
room by the account's own clock. Each look gives its moment, read under the lock, and the time between two of them is
held against the window. An answer of any kind ends the wait, and the next request begins its own. A step of the host's
clock does not move that end. At the first look from there on, a call with room is made, however late, and one without
goes on to the account and gets its landed refusal. While one session waits, no other call enters the account, so room
comes by that end, and the refusal needs another caller. Such a caller can also take the room between a look and the
send, and the refusal then comes earlier. That rests on one session at a time, and the ticket that brings a second one
reads it again. A pause, a lost lease and the run's limit of 600,000 ms or the unit's own end the wait too. The loop
sleeps up to 5,000 ms, and a pass's own work or a renewal left due can bring the next look later.
- *The placed program* has to wait for that window and the 45,000 ms of the call, 150 s, and for those delays. Its
  configuration sets both of its timeouts to 1,200,000 ms (ticket 553, line DH-13, on a worker). In a play on a worker,
  with a made provider and without the service, it waited 600 s for one answer and ended its turn with it, in two runs
  of two.
- *A pause ends the wait of a call.* Once the store is paused, the next poll that can answer gives the pause's refusal.
  A pass whose renewal is left due answers no call, and a run at its limit ends with no answer. The 60 s that
  `a-deploy-of-a-new-build.md` and `a-scope-at-its-cap.md` give `leases_held` are the operator's own cutoff.
- *What still counts.* A call refused at the end of its wait, a refusal of the provider and a session at the run's limit
  end as before, and the grant counts. Where that limit and a renewal fall on one instant of the clock, the limit goes
  first. Where a renewal and the room do, one pass renews the lease and makes the call, once and with one charge.
- *Why a wait and no count taken back.* A session that needs more calls than one window gives would be cut, pay again
  and be cut again, and the count is the one bound on that cost. With a wait its paid calls bring their report.

**The landed sentences that this entry qualifies or ends.** One that names the pass of a claim or of a held call, or the
time of a grant, holds where there is room. Those of the first three files and of row 3 are such.
- `272-a-worker-claims-a-task-it-parked-in-the-pass-that-settles-it.md`: "`Worker::pass` answers `Claimed` in the
  seeking pass that takes the settling arrival in, where before it answered `Idle` until the store's clock passed the
  kept lease's expiry. Behind a completion that another handle's take-in settled, it answers `Claimed` in the worker's
  next seeking pass." With no room each reads `Idle`, and the lease can end ahead of the claim.
- `461-a-later-round-of-a-seeking-pass-runs-only-what-it-has-to-act.md`: "Now the first round does all of that, and a
  later round runs its rest and its claim each on its own grounds, so the point reads of kept rows and the page reads
  come in the first round and in each later round that tries its claim." With no room none of them comes.
- `671-a-running-pass-with-a-renewal-left-due-hands-out-no-provider.md`: "The pass that renews is now also the first
  that relays a held call." and "Once the renewal stands, that pass takes in by the rule of #276 and relays the call."
  With no room that pass holds a provider call on.
- `docs/runbook/a-first-configured-start-on-a-fresh-root.md`, point 10: "The journal holds the line below for a task
  every 30 s for up to eight grants, then none for about 5 minutes." and "In the one row played, with the working places
  (`var/tod/agent/work/`, the directories' file) kept empty, that was no stuck service: 65 of 65 tasks were done by 547
  s, none lost and none charged twice." and "The line alone does not tell this wait from a fault of the provider, which
  prints it too (`Cause::word`, `crates/tod/src/peer/mod.rs`)." This wait prints no line now. A call
  that is refused at the end of its wait still prints it.
- The same page, point 9: "A set sent again met about 32 calls a region in one window of 105 s (`WINDOW_MS`,
  `crates/tod/src/serve/agent.rs`), at `TOD_REGION_UNITS` of 100,000 with two regions, and the sessions past them ended
  with no result (played, one row: one host, one setting and one size of a call; no bound)." Those now wait.
- Its row 3: "A line `alert kind=budget` of the root leaves behind the word, and a bundle that was denied is worked at
  its task's next grant: up to 30 s later, or behind its rest where `alert kind=restarts` names it (point 10)."

**Limits.**
- A session that waits keeps the one worker. The neighbor is served behind it, in the order of the index, and behind a
  parked task under a live lease (entry 272). Where the session ends meanwhile, its run ends and, from the poll that
  reads that end on, the call is not made. The call of a whole turn is (entry 783).
- A task that would end with no model call, such as a repeat that cites its report, waits for room too.
- A share of turns for each project is another piece of work. On a second project one worker filled the window with
  calls of 1 s and of 1.5 s, and not of 2 s (findings 399 and 407). Two ways out by hand were found (416 and 417).
