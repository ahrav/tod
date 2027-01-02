# No session starts while the window of model calls has no room
Area: Service

Ticket 744. The model access adapter admits a number of units a region in each window of 105,000 ms
(`544-a-region-s-budget-admits-a-call-before-its-child-starts.md`). The service asked that account at the call alone, so
a session could start in a full window, lose its first call and end with its grant counted.

**One account, asked twice.** `Budget::look` judges a call under the lock of the starts, by one clock and one sum of
units, and `Budget::admit` records the start behind it. `ModelCli::room` makes the look alone: it spends no correlation
id and records nothing. It answers `Ok`, `Overloaded` with no room now, or `Invalid` above a region's whole budget.
`Worker::with_room` takes the question "no room now?" and the longest body that an empty region holds.
- *Ahead of a claim.* With no room, `claim` returns ahead of its first read. The pass goes on with its take-in. A walk of
  the claimable tasks that stands midway goes on at its key behind the wait, and the loop waits once in 65 passes until then.
- *At a provider call of a running session.* `provider_turn` asks behind the checks of the lease, the scope, the pause
  and the run's own open waits, and ahead of the call's id, hold and request entry. With no room the request stays
  pending and the pass reads `Quiet`. Each of those checks, and a store that does not read, answers as it does with room.
  A call that reads `Invalid` is relayed at once. The scope's cap is judged in the write of the hold and the body's form
  by the adapter, so a call that one of these refuses waits for room first.

**What a first call weighs.** The worker keeps the longest first body of a run that it has polled, and 0 bytes ahead of
the first one, which leaves the framing and the output limit. Each claim holds that length against the longest body of an
empty region, so behind an oversized first body a start waits for an empty region and no longer. Where the figure reads
too low, the first call waits by the rule above. Where it reads too high, a start waits for more room than it needs.

**How long a call waits.** Until the account has room, the store is paused, the lease is lost or the run ends at its
limit of 600,000 ms or at the unit's own. No clock of the worker judges the wait, so a step of the host's clock can end
it by that limit alone. It ends by itself: while one session waits, no other call enters the account, so room comes
inside one window of the account's own clock. This rests on one session at a time, and the ticket that brings a second
one reads it again. The loop sleeps up to 5,000 ms, so the pass that finds room can come that much behind it.

**The placed program** has to wait as long as the run, for an answer up to 600 s behind its request. Its configuration sets
both of its timeouts to 1,200,000 ms (ticket 553, line DH-13, on a worker). In a play of that program on a worker, with a
made provider and without the service, it waited 600 s for one answer and ended its turn with it, in each of two runs.

**A pause ends the wait of a call.** Once the store is paused, the next poll that can answer gives the pause's refusal.
A pass whose renewal is left due answers no call, and a run at its limit ends with no answer. The pages
`a-deploy-of-a-new-build.md` and `a-scope-at-its-cap.md` give `leases_held` 60 s to read 0. That is the operator's own
cutoff for the sign, and no bound of the service.

**What still counts.** A refusal of the provider and a session at the run's limit end as before, and the grant counts.
Where that limit and a renewal fall on one instant of the clock, the limit goes first. Where a renewal and the room do,
one pass renews the lease and makes the call, once and with one charge.

**Why a wait and no count taken back.** A session that needs more calls than one window gives would be cut, pay again
and be cut again, and the count is the one bound on that cost. With a wait its paid calls bring their report.

**The landed sentences that this entry qualifies or ends.** The first three files hold where there is room.
- `272-a-worker-claims-a-task-it-parked-in-the-pass-that-settles-it.md`: "`Worker::pass` answers `Claimed` in the seeking
  pass that takes the settling arrival in, where before it answered `Idle` until the store's clock passed the kept
  lease's expiry." With no room that pass reads `Idle`, and the lease can end ahead of the claim.
- `461-a-later-round-of-a-seeking-pass-runs-only-what-it-has-to-act.md`: "Now the first round does all of that, and a
  later round runs its rest and its claim each on its own grounds, so the point reads of kept rows and the page reads come
  in the first round and in each later round that tries its claim." With no room no round reads a kept row or a page.
- `671-a-running-pass-with-a-renewal-left-due-hands-out-no-provider.md`: "The pass that renews is now also the first that
  relays a held call." and "Once the renewal stands, that pass takes in by the rule of #276 and relays the call." With no
  room that pass holds a provider call on.
- `docs/runbook/a-first-configured-start-on-a-fresh-root.md`, point 10: "The journal holds the line below for a task
  every 30 s for up to eight grants, then none for about 5 minutes." and "In the one row played, with the working places
  (`var/tod/agent/work/`, the directories' file) kept empty, that was no stuck service: 65 of 65 tasks were done by 547
  s, none lost and none charged twice." and "The line alone does not tell this wait from a fault of the provider, which
  prints it too (`Cause::word`, `crates/tod/src/peer/mod.rs`)." This wait prints no line now.
- The same page, point 9: "A set sent again met about 32 calls a region in one window of 105 s (`WINDOW_MS`,
  `crates/tod/src/serve/agent.rs`), at `TOD_REGION_UNITS` of 100,000 with two regions, and the sessions past them ended
  with no result (played, one row: one host, one setting and one size of a call; no bound)." Those now wait.

**Limits.**
- A session that waits keeps the one worker. The neighbor is served behind it, in the order of the index.
- A task that would end with no model call, such as a repeat that cites its report, waits for room too.
- A share of turns for each project is another piece of work. On a second project one worker filled the window with calls
  of 1 s and of 1.5 s, and not of 2 s (findings 399 and 407). Two ways out by hand were found (findings 416 and 417).
