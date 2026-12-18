# A worker that holds a run takes in within 1,000 ms of store time
Area: Worker loop

Ticket 276, an addition under package 5 of the specification of the host's side (#72), behind the landed unit #82.
Before this change a pass of a held run relayed a request and nothing else, and the take-in stood in the seeking
pass alone. With one worker in a host, a delivery appended during a held run was stored as an event only after the
run ended, a wait's completion or timeout was settled only after it ended, and a source cursor's last good check
stood still, since only a take-in's commit moves it. In a run of the whole system in one process under the system
clock, with a cursor whose staleness bound is 2,000 ms and a run that lasts 8,000 ms, the operator's `tod status`,
read 4,000 ms after the host started, named the source stale and stored a stale alert's note for a live host with a
drained spool.

**The take-in beside a run.** The worker keeps one more private value, `taken_at`: the store's clock reading of its
last pass that ran the take-in. A seeking pass sets it and runs the take-in, as before. A running pass, behind its
deadline judgment and its renewal and ahead of its relay, compares the reading of the store's clock at the pass's
top with that value:

| The running pass | What it does ahead of its relay |
|---|---|
| the reading stands less than 1,000 ms past `taken_at` | nothing more than before |
| the reading stands 1,000 ms or more past it, and the lease's renewal is not left due by this pass | sets `taken_at` to the reading and runs the take-in once |
| the reading stands 1,000 ms or more past it, and the renewal is left due (the store refused it in this pass) | nothing more than before; the next pass judges again |

- The bound is one private constant, `TAKE_IN_MS` of 1,000 ms, beside the worker's renewal constant. It is no field
  of `RunLimits` and no parameter of any method: a figure of the caller would need a fourth field and a default for
  a choice that no criterion asks for.
- The take-in is the landed one, called as the seeking pass calls it: every source in order, one page of arrivals a
  source, the due waits settled. It answers a count and no error, so a take-in that fails cannot end the pass;
  `taken_at` is set in every such pass, so a failed take-in is tried again one bound later and not in every pass.
- The renewal comes first: a pass whose renewal the store refused as `Contended` or `Unavailable` takes nothing in,
  and the pass that renews does. The landed case `renewal_refused_for_now_is_due_again` holds a pass of a refused
  renewal to the renewal's commit attempts alone, and it passes unedited.
- A waking pass takes nothing in; a wake holds at most three of them. The pass whose top reading stands at or past
  the run's deadline returns ahead of the take-in, and the next pass seeks and takes in.
- The pass reads the store's clock at its top and judges the deadline, the renewal and the take-in's turn by that
  reading; a running pass that took in reads the store's clock once more behind the take-in and judges the deadline
  by that second reading ahead of its poll (Scope item 1 of #276, as the lead amended it on finding C1 of the first
  review round). At or past the deadline that pass ends the run with `Deadline` by the path of the top judgment: one
  stop of the peer, no poll and no relay, and what the take-in committed stays. Where the second reading fails, the
  pass answers `Quiet`, polls nothing and keeps its phase, a lease that it renewed and `taken_at`. A pass that takes
  nothing in makes no added port call. The take-in reads the clock itself, as it does in a seeking pass.
- The cost in port calls, counted over one source with in-memory adapters: a relayed read below the bound makes 7
  record-store calls beside the runner's poll and answer, as before. A pass at the bound adds the take-in's calls:
  8 record-store calls and 2 spool calls (a read and an acknowledgement) for the first source where nothing is new,
  6 record-store calls (one of them the cursor's commit) and 2 spool calls for each further source where nothing is
  new, 2 record-store calls for each bound event pending in a page, and 10 record-store calls, 2 spool calls and one
  blob put more for an arrival that it stores and binds. The take-in's walk of open tool calls, from ticket 288,
  adds one reading of the store's clock where it rests and its own reads where it runs, and the pass reads the
  store's clock once more behind the take-in. A relayed read whose own trigger is pending in the page thus makes 19
  record-store calls and 2 spool calls at the bound against 7 record-store calls below it. So the readings at the
  tops of a held run's passes that take in stand at least 1,000 ms of store time apart, whatever the caller's step,
  and each take-in's own calls come behind its pass's top reading.

**What the bound gives.** A caller's step is the store time between two passes it makes. A delivery appended to a
listed source during a held run is taken in by the first running pass whose reading stands 1,000 ms or more past
`taken_at`. That pass reads the store's clock within 1,000 ms and one step of the caller behind the append, and the
delivery's event commits behind that reading by the time the pass spends in its port calls ahead of the source's
commit, the term that the rule below counts. Where a pass ends the run ahead of its take-in (at the deadline, or on a
cancel or a lost lease that the renewal reports), the next pass seeks and takes in, so the figure is two steps; each
pass whose renewal the store refused adds one more, and a take-in whose reads or commits fail is tried again one bound
later. A pass whose poll or relay ends the run has run its take-in first. The figures hold for an item in the
take-in's current page: an arrival among the first page of its source behind the cursor's position, and a completion
whose stored event falls in the take-in's page of its source's pending events, which a take-in walks one page at a
time in ascending event key, resuming behind the last key it read. A due deadline, or a completion that the due walk
alone finds, is settled by the take-in whose due page holds the wait, a page that resumes behind the last wait it read.
Where the search for one wait's completion reads a full correlation page with no eligible event, it saves its position
and ends that walk (`82-due-waits-resume-their-completion-search.md`), so that wait and the later waits of the page
stay open until a later take-in. The due walk's settlement is the landed one and no promise that a stored completion
wins: limit 8 names the two cases where a completion of a due wait can lose to the wait's timeout.

**The rule that ties a cursor's staleness bound to the take-in.** A host registers a cursor whose `stale_after_ms`
stands above 1,000 ms plus three of its longest store times between two passes of a worker, seeking passes included,
plus the longest time one pass spends inside its port calls. Three, since a waking pass takes nothing in and a pass
that ends the run at its deadline or on its renewal's answer returns ahead of its take-in: a seeking pass, the waking
pass, a first running pass that ends the run so, and the next seeking pass. Each further waking pass behind an unknown
submit, at most two a wake, and each pass whose renewal the store refused adds one more step. Under the specification's C10 (a pass at least every 10,000 ms),
with seeking passes at the same rate, a bound above 31,000 ms plus the longest pass serves, but for unknown submits
and refused renewals. While the store refuses every renewal, no running pass takes in, until a renewal commits, a
cancel or another worker's claim ends the run, or its deadline does: up to `RunLimits::deadline_ms`, 600,000 ms in the
service. In the service of #216 the bound is 60,000 ms, and behind an idle step the loop asks the host's wait
function for 5,000 ms, so the store time between two pass readings is the rest of one step, its alert call and that
wait as the host serves it: the rule holds while the wait stays near 5,000 ms and one step with its alert call lasts
under 11,000 ms of store time. A seeking step whose read of the store's scope fails, and a pass whose clock read
fails, make no pass reading and take nothing in; each adds one step and one wait to the gap, and while such reads keep
failing no figure bounds the age of the last good check. The rule sizes the bound against the gaps between take-ins
whose cursor commit lands. The operator's read judges a source's health from its newest attempt, good or failed, with
the cursor's creation before any attempt, and the stale-intake alert from the last good check, with the cursor's
creation before one (`70-the-long-outage-reads-unreadable-and-the-stale-alert-counts.md`). A take-in stores a
failure on the cursor where its spool read fails or its first arrival is refused, so such a source reads
`Unreadable`, and beside it a stale-intake alert once its last good check is older than the bound, as that entry
intends; a take-in that fails at a row read, a blob put, a clock read or a commit stores nothing, and its source reads
`Stale` once its newest attempt is older than the bound.
Where a cursor's bound lies under the time between two take-ins, the operator's read still names a live host's source
stale and `raise_alerts` stores the note; this change leaves every line of the operator's read as it stands.

**What a take-in beside a run changes for that run.** Its commits carry no fence, as before, and the specification
already allows a caller to make them beside a run ("A seeking pass calls the take-in first, and the caller may call it
at any time, also while a run is in flight", #72's decision 6).

- The cursor's row moves by one version with a new last good check where nothing is new, and by one more for each
  chunk of arrivals that the take-in stores.
- A completion or a due deadline of one of the running task's own waits is settled by the due walk's rules, with the
  cases of limit 8: the wait reads `Completed` or
  `TimedOut`, and the settlement sets the task's bit (#174). The task's state, holder, token and expiry stand, and the
  run's next read is served as before. Its park passes where the task holds an open wait behind the step, one that
  stood before or one the park registers, and the park's other checks pass: it then stores the task `Pending`, and
  the task joins the kept list of `272-a-worker-claims-a-task-it-parked-in-the-pass-that-settles-it.md`, where a
  seeking pass claims it once its walk reaches the entry under this worker's live lease and `claim` grants it. That is
  one more wake of a run behind a settlement it may already have read, the cost that #174's entry names.
- **Relayed verbs can now be refused where they passed.** Where the take-in settled the task's last open wait and the
  park registers none, the run's park is refused as `IllegalTransition` and replied as invalid, by the landed rule that
  a park needs an open wait (`174-one-stored-bit-on-the-task-turns-a-park-behind-a-settlement.md`: "A park judges its
  refusals as before, so the bit turns no refusal into `Ok`"). Before this change that park stored `Waiting`, and the
  settlement came behind it; a run that reads its waits again behind the refusal finds its wait settled and goes on
  with its work. Where the take-in stores a completion ahead of the wait's registration, a park that would register
  that wait leaves its completion unlisted and is refused even beside another open wait
  (`58-a-park-takes-no-completion-that-its-step-leaves-unlisted.md`); it stores no wait, and the run registers the
  same correlation with `RegisterWait` and plans again from the state that registration returns. A probe of a job's
  presence, a `JobRead` with a `max` of 0, is refused as `NotFound` and replied as invalid once the take-in settled the
  job's wait, where before it answered the presence. A `Finish` that a stored open wait refused is judged again where
  the run asks for it behind the take-in that settled the task's last open wait: the open wait no longer refuses it,
  and it commits where its fence, its handled events, its evidence and its protected checks pass and the step leaves
  no wait open. A peer that ends on a refused park leaves its task `Running`, listed one
  millisecond past its expiry; `claim` grants it again only while its count of grants since a committed step stands
  below `RESTART_BOUND` (`215-claim-refuses-a-task-at-the-restart-bound.md`), so a peer that ends so under its task's
  eighth grant leaves the task to an operator's cancel. A caller's own take-in beside a run, which the specification
  allows, had each of these effects before this change.
- The relay's wait rule reloads by its key each wait of the run's set that may still count, ahead of an effect, a tool
  call, a question, a step with an effect and a model call; a read and a `RegisterWait` reload nothing. Once a take-in
  during the run settled the last open wait of the run's set, the next such reload that finds no wait of the set
  `Open` ends the run's read-and-plan state, where before that took a park or a caller's take-in (#72's decision 15).
  A wait that joins the set ahead of that reload and stands `Open` keeps the state, and a failed load answers busy and
  keeps it.
- New arrivals are stored and bound to new tasks, which this worker claims only after its run ends.
- In the service of #216 a running pass at the bound now calls the spool, so a spool whose handle died ends the host
  behind that pass's step, as a fault of the record store inside a running pass already did; before this change only
  a seeking pass met the spool.

**Forms weighed.** Three forms were weighed and run in trials before this change. (1) The worker's running pass
takes in: at every pass, which turned 32 landed cases red and costs a take-in's port calls in every pass; in the pass
that renews, which keeps every landed case and gives a bound of a third of the lease term, too long for the case that
found the defect, since a run of 8,000 ms holds no renewal; or at a bound of 1,000 ms, which is taken. (2) The host
steps a second worker that seeks while the first holds a run: it holds only until the second worker claims a task,
and then both hold runs; it also changes the records of #216, which fix one worker behind one step function, and it
leaves every other host of a worker unrepaired. (3) The host's step function calls the worker's take-in beside a held
run, which the specification allows: every later host must then carry the timer itself, and no kernel check holds
the duty. The renewal comes ahead of the take-in because the landed case `renewal_refused_for_now_is_due_again` moves
the clock by a third of the lease term in one step, refuses the renewal's eight commit attempts and holds the pass to
those eight; the condition keeps the case unedited and costs one exception to the bound, behind a refused renewal's
passes.

**The figure.** 1,000 ms is a working figure with no measurement behind it, as the specification's C10 figures are.
It stands under the staleness bound of the case that found the defect (2,000 ms) by more than a step, and it caps
the added load at one take-in a second for each worker that holds a run, counted by the readings at the tops of its
passes. Three facts would set it: the measured cost
of one take-in on a deployment's stores, the delay that a deployment accepts for a delivery behind a held run, and
the smallest staleness bound that a deployment registers.

**The sentences this narrows.** The specification's body, #82's body and every landed entry keep their bytes; this
entry states what replaces each sentence.

- The specification's decision 4 (#72): "A running pass judges the deadline, renews where a third of the lease term
  has passed on the store's clock since the grant or the last renewal, then relays at most one request." The pass now
  also takes in at the bound, between the renewal and the relay, and a pass that took in judges the deadline again
  behind its take-in, ahead of the relay.
- #82's text on the take-in: "A waking or running pass never calls it." A running pass calls the take-in at the
  bound; a waking pass still never does.
- `82-the-worker-is-a-value-its-caller-steps-and-its-relay-answers.md`: "does one bounded piece of work in a pass and
  returns what it did". A running pass's `WorkerPass` names its renewal and its relay and holds no report of its
  take-in, so a pass that took in returns `Quiet`, `Relayed` or, where its poll or relay found the run's end,
  `Ended`, as one that did not; it also returns `Ended(Deadline)` where its reading behind the take-in stands at or
  past the deadline, and `Quiet` where that reading fails. An end judged ahead of the take-in (the deadline, or a
  cancel or a lost lease that the renewal reports) comes from a pass that took nothing in. The service's
  `Stepped::idle` of `crates/tod/src/serve/run.rs`, which chooses the idle wait, and the tally of
  `crates/tod-runner-child/tests/support/world.rs` read the pass kind and infer no take-in from it.
- The specification's named limits (#72): "A run sees its own tool result or answer only after it parks or after the
  caller runs the take-in." Or after a pass of the run takes in: a pass that reads the store's clock at most 1,000 ms
  and one step behind the result's arrival and settles the wait by the figures of "What the bound gives", but for the
  cases of limit 8.
- `82-the-worker-is-a-value-its-caller-steps-and-its-relay-answers.md`: "A pass reads the store's clock once, at its
  top, and judges the deadline and the renewal by that reading". It judges the take-in's turn by that reading too,
  and a running pass that took in reads the store's clock once more behind its take-in and judges the deadline again
  by that reading.
- `82-the-worker-keeps-the-submitted-run-and-each-source-s-scan.md`: "In addition to the phase, lease, run ID,
  deadline and unknown-submit count, intake needs each distinct source's page key and remaining page budget (or a
  count still to retry), and retry state for known completions. These survive passes; tallies and replies do not."
  The reading of the last take-in is one more item that survives. The same entry's "renewal and deadline checks happen
  in passes" gains the take-in beside a run.
- `70-raise-alerts-records-each-onset-of-stale-intake-and-old-work.md`: "stale intake holds while
  `now - base > stale_after_ms`", with `base` the last good check. The sentence stands. It left unsaid that `base`
  stood still while a host's one worker held a run, and the rule above ties a cursor's staleness bound to the take-in's
  bound.
- `82-the-worker-keeps-the-submitted-run-and-each-source-s-scan.md`: "Ending the run commits nothing." The end itself
  still commits nothing. A pass at the bound that ends the run by its reading behind the take-in, or whose poll or
  relay finds the end, has made its take-in's commits first, as a renewal in the same pass already could before this
  change.

The first half of the sentence of `82-the-worker-is-a-value-its-caller-steps-and-its-relay-answers.md` quoted above,
that the worker "does one bounded piece of work in a pass" (also #72's decision 4), stands: a pass at the bound makes
one take-in of at most one page a source and one relay, as a seeking pass makes one take-in and one claim.

**The limits that stay.**

1. The bound holds for a pass, not for a host: a caller whose step is longer than 1,000 ms takes in once a step at
   most, and not in a waking pass or in a pass that ends the run ahead of its take-in. At the slowest step the
   specification allows, the cursor's check can be 30,000 ms old and more, by the rule above.
2. A pass that blocks inside one port call, a model call or a dispatch among them, holds the take-in for that call's
   length. Only a second thread or a second worker covers it. The take-in's own time lies between the pass's
   judgments and its relay, under the run's lease, where before this change the worker held no run while it took in;
   one take-in is at most one page a source. That page bounds the rows a take-in returns and handles, and the store's
   work for them can be larger: at a scan's start the pending summary counts the source's whole pending set, and the
   SQLite adapter's paged read visits that set for each page
   (`171-pending-events-reads-the-ids-of-a-source-s-pending-events.md`), both ahead of the relay. A take-in starts
   only where the renewal is not left due, so at the pass's reading more than 20,000 ms stand to the lease's expiry; a
   slow renewal commit in the same pass and the take-in's own calls spend that margin, and the pass judges the lease no
   more ahead of its relay. The deadline is sampled at the top of every pass and, in a running pass that took in, once
   more behind the take-in and ahead of the poll: at or past the deadline that pass ends the run with no poll and no
   relay, so a take-in longer than the time left to the deadline ends the run in its own pass, and P5-END's "none at
   or past its deadline" (#72) holds at each sampled reading. The second reading is no fence on a later poll, verb or
   commit: the poll, the relayed verb and its commits run behind it in store time, and in a pass that takes nothing in
   the renewal's commit attempts between the top judgment and the poll keep their gap, as on the default branch before
   this ticket. The code gives the take-in no bound in store time, only counts. Each source makes one chunk
   for each spool read that returns arrivals, until its page of arrivals is consumed or a read returns none: one chunk
   for each `COMMIT_BOUND` arrivals where every read fills its chunk, and up to one for each arrival of the page where
   reads come back short. Each chunk takes up to eight plans, and a chunk whose spool read fails takes up to eight more
   to store the failure. Then the source takes one pending summary and one page read, and each event of that page gets
   up to eight plans of a bind and eight of a settlement, or eight of a retirement. The due walk reads one page of
   waits and gives each wait one correlation search and at most two settlement calls of up to eight plans each. Each
   plan makes at most one commit. A bind of an event with no correlation id reads the event, the store's scope and
   every scope of the event's chain, a count that no constant bounds: `TRANSACTION_BOUND` (64) bounds the commit, and
   a chain past 60 scopes is read once more and refused as `TooLarge`
   (`205-the-verbs-write-a-task-s-first-trace-entry-and-an-outcome-s.md` counts 126 point reads at 61 scopes). Such an
   event stays pending, so each later take-in whose page lists it walks the chain again. So a relay behind a take-in
   starts after its pass's second deadline judgment by the store time of the runner's poll that hands the request
   over and the worker's own work between them, and a relay in a pass that takes nothing in starts after the top
   judgment by the store time of the renewal's calls as well; the take-in's calls to the record store, the spool and
   the blob store spend the lease's margin, these are counts and no budget of time, and the sum follows the slowest of
   those calls. A take-in longer than the lease's margin
   lets the lease expire, open to another worker's claim. A successor's grant raises the token, so the run's fenced
   verbs answer `LeaseLost` from then; its reads, its wake context and its row keys, which the relay serves by the task
   alone, are served until a renewal or a fenced verb ends the run, and the grant retracts no effect admitted before
   it. `taken_at` holds the reading at the top of the pass, so where one take-in lasts the bound or longer, every
   running pass takes in.
3. One take-in stores at most one page of arrivals a source, so a burst behind a held run drains at one page a source
   for each take-in. The readings at the tops of the passes that take in stand at least one bound apart, and the
   take-ins themselves can start closer together, behind a slow renewal. A caller that waits behind a quiet
   pass, as the service's loop asks its wait function for `IDLE` (5,000 ms) of `crates/tod/src/serve/run.rs`, drains at
   that caller's step.
4. A park behind a take-in that settled the task's last open wait, where the park registers no open wait, is refused,
   and so is a park that leaves unlisted the completion of a wait it registers, which a take-in stored ahead of the
   registration; an open wait does not waive the park's other checks. A peer that ends on such a refusal leaves its
   task to a claim only below the restart bound, as stated above. A leg of case 2 plants it for a timeout: the run's
   own wait falls due at a running pass more than 1,000 ms behind the last take-in, the pass's take-in settles it
   `TimedOut` ahead of the relay, and the run's park behind it is refused as `IllegalTransition` and answered
   invalid. Landed cases hold that a park with no open wait is refused, and a rule that would let such a park store
   `Pending` changes a landed decision of #174.
5. A cursor whose staleness bound lies under the time between two take-ins still reads stale for a live host, and
   nothing clears a stored alert's note: the note records an onset, and the operator's read prints no line for it once
   the condition has ended.
6. The old-work alert: a delivery behind a held run now counts as pending from its take-in, so with one worker its
   old-work onset can fall inside the run, which is true to the fact that its task waits behind the run. A run that
   leaves its own trigger pending for longer than the old-work bound is named old work before and after this change.
7. Two workers on one store that both hold runs each take in at their own bound; the cursor's version guard and the
   intake's lookup by delivery keep each delivery stored once, as they do for two seeking workers.
8. A take-in beside a run settles the running task's own waits by the landed due walk, so the limits of
   `82-due-waits-resume-their-completion-search.md` now reach a held run's own waits. Findings C12 and C13 of the first
   review round on pull request 357 name them: C12 is that entry's landed limit, a completion stored behind a saved
   correlation position, which this change applies to a held run's own waits, and C13 is a completion stored after the
   walk's last correlation read and ahead of the timeout's commit. The walk's reads share no snapshot, and the
   timeout's commit checks the wait's state and deadline and no completion, so in both cases the completion can lose
   to the wait's timeout. C12's case needs a completion whose event id sorts at or before the saved position, as an
   id minted in the same millisecond or by a writer whose clock runs behind can; C13's case needs a second writer of
   events between the walk's last correlation read and the timeout's commit. The take-in and the timeout's commit stay
   as they stand in this change. A later change can make the absence of an eligible completion a condition of the
   timeout that the worker's due walk offers, in seeking and running passes alike. `settle_wait` and the due walk share
   one settling plan, and a caller's own `settle_wait` that offers a timeout first still settles `TimedOut`, the rule
   of first settlement that the sealed invariant case holds; that later change keeps it. The leg of case 2 named in
   limit 4 is this limit's case: the take-in beside a run reaches the run's own waits.
9. The merge of the default branch after ticket 288 showed the same reach in a landed case of that ticket,
   `stored_call_with_no_live_instance_of_its_limit_is_cancelled`: its legs at a stored call's limit placed the run's
   first pass more than 1,000 ms behind the claiming pass's take-in, so that pass timed the run's own job wait out
   ahead of the relay. By the lead's ruling those legs now claim one millisecond short of the call's limit, and every
   assertion of the case stands.

**The cases.** Four cases of `crates/tod-kernel/tests/acceptance_p5_loop.rs` hold the rule.
`held_run_stores_a_delivery_within_its_take_in_bound` holds a run more than four times a cursor's staleness bound of
1,600 to 3,000 ms beside a quiet peer and a peer that reads the source's cursor at every pass, checks each running pass
against the first two rows of the table above, with one due walk in a pass that takes in and none in another, and the
operator's read ahead of it, and stores a delivery pushed during the run in the count of passes that the bound and
the step give. Its reading peer's one answer of the pass holds the cursor's last good check of the pass, so a take-in
placed behind the relay turns it red.
`held_run_takes_in_at_its_bound_and_in_no_pass_before` places seven passes at stated store times: the waking pass at
the bound, the run's first pass at the bound, a pass one millisecond short of it whose clock moves to the bound
behind its one reading, the pass at it, a pass whose renewal the store refuses, the pass that renews and the pass at
the deadline. The claiming pass and the run's first pass move the clock behind their top reading too, so a worker
that kept a later reading misses the next bound. A second leg holds three waking passes, one behind an unknown submit
at the bound, one behind a second unknown submit a millisecond short of the renewal, and one that renews, to no read
of the cursor and no due walk, and the run's first pass behind them to the cursor's one commit. A third leg holds a
run's own wait due at a running pass behind the bound: that pass's take-in settles it `TimedOut` ahead of the relay,
the relayed wake context holds it `TimedOut`, and the park behind it is refused. A fourth leg holds a completion of
the run's own wait at that pass, in three placements: pushed to the source with the wait due at the pass, pushed
with the wait due later, and stored from a source outside the worker's list with the wait due at the pass. In each
the pass's take-in settles the wait `Completed` ahead of the relay, and the relayed wake context holds it
`Completed`. Behind the pass at the deadline, two seeking passes at the same reading each answer `Idle` with the
cursor's one commit. Case 1 also pushes a
page and one more arrival during the run and holds the next take-in to that page and the one behind it to the tail.
`held_run_ends_at_a_deadline_that_its_take_in_reaches` holds the reading behind the take-in: a hook on the take-in's
cursor commit carries the store's clock to the run's deadline, and the pass commits the cursor alone, ends with
`Deadline`, stops the peer once and polls nothing, and the next pass seeks: it answers `Idle` with the cursor's one
commit and stops no run again; in a leg 1 ms short of the deadline the pass relays the peer's
queued read. Its pass below the bound reads the store's clock once, as before this change, and each pass that takes
in reads it six times: at the top, four times in the take-in and once behind it.
`held_run_keeps_its_phase_where_the_reading_behind_its_take_in_fails` fails that reading in a pass that renews and
takes in: the pass answers `Quiet` and polls nothing, the next pass a millisecond short of the bound relays the run's
read with no renewal and no take-in, and the pass at the bound takes in.
