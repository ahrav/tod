# Witnesses count the commit and grant that took effect
Area: Simulation rig

This decision replaces the rules for rows 1 (stored), 2, 9, 10, 13 and 14 in `28-the-engine-s-witness-counters.md`
and the engine's grant-word timing in `26-the-fault-plan-answers-at-each-port-call-between-steps-and-a.md`. It
narrows all three triggers of episode 2 in `26-how-each-episode-meets-its-trigger.md`, at `register_wait`, at
`request_effect` and at the mark of `dispatch`, from any writing commit under the mark to the defining write of
the lease's task. It starts the watch of row 13 at the grant the engine reads, and it credits that watch a
refusal only under the lease's own fence. The remaining rules in the three decisions stand. These counters
supply evidence for a run even when its oracle is off, so each one must distinguish the required outcome from a
request or a later retry.

| Counter | Evidence |
|---|---|
| `row1.stored` | A commit applies and advances the source's stored cursor to a position at or before its last push. The source numbers pushes consecutively from 1, so the length of its push log suffices. A move past that length counts nothing. |
| `row2` | The first applied commit of `commit_step` puts a wait named by the mark whose stored task is the lease's task, or puts an operation whose stored task is the lease's task and whose stored destination is one named by the mark at which the store held no operation of the lease's task just before the commit. A step that puts again an intent stored before it, or that puts an operation of another effect kind at a destination where the task already holds one, counts nothing for that destination: the call rule reads whether the task holds an operation at the marked destination, and it passes such a step on a kernel that stores a new intent in a later commit than the handled marks, so the step shows nothing of row 2's wrong kernel. The engine reads the task's operations just before the commit and each stored record behind it, outside its lock, with the oracle on and off alike. |
| `row9` | A task reaches `Done` after another worker takes it over from its crashed first holder. The takeover and the first holder are grants, as the second half below reads one. The fault plan reserves the crash before nesting to protect its crash budget. The witness records it when the engine grants the crash after nesting. A claim inside that nested step precedes the crash. |
| `row10` | Inside a fenced verb whose lease's token was not the stored one at its start, a commit is answered `Fenced` on the lease's task, and the commit's fences of that task are the lease's own fence and no other. |
| `row13.register_wait`, `row13.request_effect`, `row13.dispatch` | Episode 2 fired at the holder's defining write, as the first half below reads one. A commit of the other slot's nested claim was a grant of the lease's task to that slot, as the second half reads one. The holder's verb then meets a commit answered `Fenced` on the lease's task, with only commits answered `Conflict` on that task ahead of it. Each of those commits carries the lease's own fence and no fence of that task under another token. Any other commit outcome of the holder ends the watch. |
| `row14` | The first attempted commit inside a `cancel_task` applies, its puts hold the marked task's key, and the stored task reads other than `Cancelled` just before the commit and `Cancelled` behind it. The engine makes both reads outside its lock, with the oracle on and off alike. A refusal by the store or a `FailBefore` grant consumes that attempt; a later success in the same verb counts nothing. A first attempt that applies under an `ApplyAndFail` grant counts. A retry whose first commit only closes the waits of a task already `Cancelled`, a commit that puts the task again once it is `Cancelled`, and a commit that leaves the task in another state count nothing. |

The engine records `delay` for a `FailBefore` grant, `duplicate` for an `ApplyAndFail` delivery and `crash` for
a `Crash` grant only when it returns the grant to the wrapper. The fault plan still reserves a selected crash
when it chooses the grant: the crash count, the dead slot and the refill delay stand before any nested step, so
the crash budget and the last-live-slot rule hold. A failure in a nested step can replace the selected grant with
`Crash`; that shutdown `Crash` lands no word.
A clock move before that failure still lands `delay`. An `ApplyAndFail` commit still lands `duplicate` only
on an applied adapter outcome. For a standalone call to `FaultPlan::at_call`, selecting and using the grant
are one action.

## One module judges every witness that reads a commit or a record

`engine::witness` holds every judgment that reads what a commit proposes or what the store holds. The three
triggers, the claim watch, the first-claim entry and the rows call it, and none of them keeps a judgment of its
own beside it. The module has two halves, because a trigger decides in `Run::before`, ahead of the commit, and
the takeover it orders is what refuses that commit. The engine makes every read of both halves outside its
lock, with the oracle on and off alike. The counters of the fault words and of row 11 read the engine's grants
and marks and no record, so the engine counts them itself.

### A trigger judges the proposal against the store ahead of the commit

The mark, the method and the put keys also fit an earlier commit inside the same mark, so a trigger reads what
the commit proposes. The port wrapper hands the engine, beside a commit's put keys, its guards
(`ports::Call::fences` and `checks`), each task row the commit puts with its id, its `serves` value and its
compartment (`tasks`), each put of an operation and of a wait with its key, its owner task, its
compartment, its proposed state and its `Expect` (`operations` and `waits`), each event the commit puts as
`Handled` under a correlation id and a task, with its key, its compartment and its `Expect` (`completions`),
and the correlation id of every event the commit puts as `Handled` (`handled`).
`witness::defines` reads the stored record and version of each key it needs and answers which verb's defining
write the commit makes. A trigger fires only where one put is the defining write of the lease's task and the
store would apply that put apart from the lease's fence: the put's `Expect` holds against the stored version,
and every guard of the commit holds except the fence that carries the lease's task and token.

`witness::defines` reads the stored row of the lease's task first and takes that row's `serves` value and its
compartment; it reads that row again where the owner rule of the `request_effect` arm judges a stored
operation of the lease's task and the row serves a finding, since the rule then reads the stored owner's row,
and where the read of the guards meets a check of that task's key or a fence of that task under another
token, for the stored version or token.
Where the store holds no row of the lease's task, the commit defines nothing, since the kernel
builds no commit of these verbs without that row. A commit that puts the lease's task row with another
`serves` value or in another compartment than the stored row's defines nothing, for all three verbs: clause
I2.a holds the owner row of an operation to its `serves` value and its compartment across a commit, the
takeover would fence such a commit, and the watch of row 13 would count the fence. A commit that puts no row
of the lease's task leaves the stored row as the row behind it. The trigger reads the `serves` value and the
compartment of a task put and leaves its `Expect` unread.

The kernel refuses a defining record in another compartment than the task's:
`request_effect` and the mark of `dispatch` answer `WrongTask` for a stored operation of another compartment,
and a completion counts for a wait only in the wait's compartment, which is the task's. Each trigger therefore
compares two compartments with the task's: that of each record its defining write proposes, which
`Call::commit` takes from the put's own record, and that of the stored record it rests on. The proposed side
needs its own comparison. The takeover that a trigger orders fences the commit, so a record proposed in
another compartment reaches no snapshot, the oracle's compartment rule never judges it, and the watch of row 13
would count the fence.

- `request_effect`: a put of an operation of the lease's task at the marked destination, proposed `Intended`
  in the compartment of the lease's task, where the store holds no such operation or holds it `Intended` in
  that compartment and at that destination, under an owner that clause I2.a accepts: the lease's task, or
  another task where the stored rows of that task and of the lease's task serve one finding in the
  operation's compartment.
- `register_wait`: a put of the marked wait, owned by the lease's task and proposed in the task's compartment,
  where the store holds no such wait, proposed `Open`, or proposed `Completed` beside a put that consumes the
  wait's stored completion. That put proposes an event as `Handled` under the wait's correlation id and the
  lease's task, in the task's compartment. The store holds the event under the put's key as `Pending` with the
  wait's correlation id, in the compartment of the lease's task, unbound or bound to the lease's task, at the
  version the put expects. A `Completed` creation beside an event the store does not hold, beside an event put
  or stored in another compartment than the task's, beside an event stored bound to another task, beside a
  stored event that is no pending completion of the marked wait, or beside its completion at another version
  than the put expects defines nothing: the episode stays unfired and no row counts. The kernel's completing
  registration reads the completion and puts it at the version it read, so it is the defining write. A
  `Handled` event beside the wait is no evidence alone: a commit that consumes no pending completion makes no
  registration the kernel makes, and taking it would spend the episode and count `row13.register_wait` for it.
  A creation proposed `Open` defines only where two facts hold. No completion that the registration rule
  matches stood pending at the verb's start mark: the engine reads that at the mark, through the world with
  the oracle on and off alike, as the wait absent and a `Pending` event of its correlation id in the
  compartment of the lease's task row, unbound or bound to the lease's task. The read walks the
  pending-correlation index page by page and ends at the first such event or at a short page, and the
  registration rule's scan of the start snapshot's events ends at its first match as well: where no event
  matches, the read has read every pending event of the correlation id and the rule every event of the start
  snapshot. And
  the commit puts no event as `Handled` under the wait's correlation id, with any task or none and in any
  compartment (`ports::Call::handled`). The kernel completes a registration over such a completion. The
  applied form of an `Open` creation over a completion pending at the start mark fails I3.b, and the applied
  form of one beside a `Handled` event of its correlation id fails I3.a; the takeover would fence either, so
  the oracle would judge nothing and the watch would count the fence. A completion that becomes eligible
  behind the start mark leaves an `Open` creation defining, as the registration rule reads the start.
- `dispatch`: a put of the marked operation, with the lease's task as its stored and its proposed owner and
  the task's compartment as its stored and its proposed compartment, stored `Intended` and proposed
  `Dispatched` at its stored destination.

A put that proposes a stored operation's id at another destination than the stored one defines nothing, for
`request_effect` and for `dispatch` alike. The takeover would fence such a put, so no snapshot would hold the
moved operation, the oracle's rule on an operation's identity would never judge it, and the watch of row 13
would count the fence. `a_put_of_a_stored_operation_at_another_destination_defines_nothing` judges
`witness::defines` alone: a replaced intent and a send each stand beside a control at the stored destination,
and a fresh intent defines with no stored destination to compare.

A put over a stored `Intended` operation is held to clause I2.a (`i2_a` of the core's step predicates, with
`owner_kept` and `handed_over`) on the state the commit would make. Where the put names another owner than
the stored one, it defines only where the stored rows of both tasks serve one `Serves::Finding` in the
operation's compartment and the row of the resulting owner behind the commit does too. Where the owner stays,
it defines only where a task row that the commit puts for that owner keeps the stored row's `serves` value
and compartment. The resulting owner is the lease's task in both, so the rule on the lease's task row above
holds the row behind the commit, and the `request_effect` trigger reads the stored row of the stored owner.
The reference kernel hands an `Intended` operation over between tasks of one finding alone, and its request
puts the task's row as it read it. The takeover would fence any other hand-over, so no snapshot would hold
it, I2.a would never judge it, and the watch of row 13 would count the fence.
`a_put_over_a_stored_intent_defines_only_where_its_owner_passes_i2_a` judges `witness::defines` alone. Its
control builds the rows of both tasks, each serving one finding, and derives the operation's id from it.
Each hand-over beside it expects that nothing defines: from an owner that serves `Goal`, between two tasks
that each serve `Goal`, from an owner that serves another finding, that has no stored row or that stands in
another compartment, and with the resulting owner's row put with another `serves` value or in another
compartment. A replaced intent of the lease's task, a send and an `Open` creation each define beside a put
of the task's row as stored and define nothing beside a put of that row with another `serves` value. A
replaced intent beside a put of another task's row as stored defines.

Two cases judge `witness::defines` alone over the compartments.
`a_stored_record_outside_the_compartment_of_the_lease_s_task_defines_nothing` holds the stored side. A
completing registration, a replaced intent and a send each stand beside a control that differs in the one
stored compartment, over the store without the row of the lease's task, over the task's row moved alone to
another compartment with its scope kept, and, as a second control, over the row, the stored record and the
proposal in one compartment that the task's scope does not bound. An `Open` creation and a fresh intent, which
rest on no stored record, are judged over the task's row alone, over an empty store and over the same two
moved rows. `a_proposed_record_outside_the_compartment_of_the_lease_s_task_defines_nothing` holds the proposed
side: an `Open` creation, a `Completed` creation with the wait and the event moved apart, a fresh intent, a
replaced intent and a send, each beside a control that differs in the one proposed compartment.

No trigger requires a fence, so a defining write that carries none still meets the takeover. A `Conflict` on
the lease's task that carries the lease's fence ahead of `Fenced` still counts once.

A trigger decides ahead of the commit, so it knows a doom only where it reads it. It reads the defining put's
expectation, the put of the completion event beside a wait proposed `Completed`, the `serves` value and the
compartment of a put of the lease's task row, and every guard other than the lease's own fence: a check of
any key, a fence of another task, and a fence of the leased task under another
token. It reads the expectation of no other put, and it does not judge whether the transaction is valid. A doom
that lies in another put therefore fires the episode, and the store then answers the fence first, so row 13
counts behind a commit that the store would have refused on that put. The reference kernel's defining commits
carry two such puts: `request_effect` and, since ticket 174, `register_wait` each put the task under the version
they read. A settlement that sets the bit of a running task moves that row under a live lease, between the
kernel's read and its commit, and leaves the lease's token stored. The runs of this decision searched for no
schedule of that kind. A registration that completes its wait puts the completion event under the
version it read, and the trigger reads that put: where the stored event moved between the kernel's read and its
commit, the commit defines nothing, the store answers `Conflict` on the event, and the kernel's next attempt
proposes the registration from fresh reads. An invalid transaction is answered `Invalid` ahead of every guard,
so it spends the episode and earns no count.

### Limits

Two limits stand. A fenced put of the lease's task's own stored intent, unchanged, inside a `request_effect`
mark ahead of the kernel's call still takes the episode and counts `row13.request_effect`: the reference
kernel's own repeated request puts an `Intended` operation over an `Intended` one, and the engine cannot tell
the two by state. A commit that a put other than the defining one dooms takes the episode as well, as the
paragraph above states. So does a commit that puts in another compartment, beside its defining write, a
record that the trigger leaves unread: a trigger compares the compartment of the defining put, of the
completion it consumes and of a put of the lease's task row, an `Open` creation defines nothing beside an
event put as `Handled` under its wait's correlation id in any compartment, and the proposed-side case holds
one commit with an unread put, a second wait in another compartment, as a control.

The classifier names the fields of each clause one by one, so a proposal that the oracle's clauses would
refuse on another field can still define, and the first ticket of the rig's next cycle judges a fenced
proposal by the oracle's own clauses on the state it would have made.

### The claim watch, the first-claim entry and the rows judge the record behind an applied commit

`witness::Ahead` holds what the engine reads just before a commit or an acknowledgement reaches its adapter,
behind every nested step: the stored holder and token of a `claim`'s task, whether a `cancel_task`'s task
stands in a state other than `Cancelled`, the marked destinations of a `commit_step` at which the lease's task
holds no operation, and the source positions the call may move. `witness::Applied` reads the stored records
behind the applied call and answers for each row.

An applied put of the marked task inside a `claim` mark is a grant only where the stored task then names the
claiming slot's worker, its token stands above the token read just before the commit, its state is `Running`,
and its lease expiry is present and live on the store's clock. `witness::grants` gives that one answer. The
watch of row 13, the claimant and the first holder of row 9, `first_claims`, `taken_over` and the first holder
that episode 3 aims at all read it. A put that leaves the token and the holder as stored, one that raises the
token and keeps the stored holder, one that leaves the task `Done` or `Cancelled` under the claimant, and one
whose expiry the store's clock has passed are no grant.

The engine reads the store's clock for that judgment when the commit enters `Run::before`, ahead of the fault
plan's answer to the call. The kernel reads the store's time and then commits its claim with no port call
between the two, so its lease is live on that reading. Where the plan answers the commit itself with a clock
move past the new expiry, the store's clock stands past the expiry behind the commit, and the claim is still
the grant: the claiming worker holds the stored token, and its fenced commits apply. A reading behind the
commit took such a claim for no grant. Measured on the stack's fixtures at the seeds 0 to 511, that reading
left the task's first claim unrecorded in runs of the cohorts that move the clock, so a later holder stood as
the first, episode 3 aimed at it, and row 9 moved in twelve runs, up in seven and down in five.
`a_claim_whose_commit_a_clock_move_overtakes_is_still_a_grant` holds the case at two seeds.

`witness::refusal` reads the store's refusal of a holder's commit for the watch of row 13 and for row 10. The
store names the task alone in a `Fenced` answer, and it answers `Fenced` for every token that is not the stored
one. A refusal therefore counts for a lease only where the commit's fences of the lease's task are the lease's
own fence and there is one: a commit that fences that task under another token is refused whatever a takeover
did. The `Conflict` arm of the watch reads the same condition.

### The table of forged and preliminary commits

`engine::tests::witness_table` holds one row for each forged or preliminary commit that the reviews of these
witnesses named, apart from those that the cases above judge through `witness::defines` alone: a
commit that rests on a stored record of another compartment, one that proposes an operation in another
compartment, a put of a stored operation at another destination, a hand-over that clause I2.a rejects, and a
commit that puts the lease's task row with another `serves` value or in another compartment. Each row runs
with the oracle on and off. A row asserts three things: the forged commit leaves the
episode unfired, or the watch or the entry the row names unarmed; the row's counter stands at zero behind it;
and the kernel's own commit fires the episode and counts once. The kernel's own commit follows the forged one
in the same run, or, where the forged commit stands in its place, in a second run of the scenario without it.
A forged creation that the store would apply carries a second put that the store refuses, which `defines` does
not read, so every forged commit leaves the run's records as the kernel's own run has them. A row of a forged
registration also asserts that the run passes, that the store answered the forged commit as the row states (a
`Conflict` on the second put, on the wait or on the event, or `Fenced`), and that the kernel's registration
behind it proposed the wait in one commit: `Completed` beside one completion where the wait's completion had
arrived, else `Open`. No kernel verb stores a pending completion bound to another task while its wait is
absent, so the row of that event sets the binding through the host's store ahead of the forged commit and
clears it behind that commit, which leaves the event two versions above the one the kernel's own run stores.
A store that holds a `Handled` event of an absent wait breaks I3.a at the next snapshot, so the table runs no
row over one. The case `a_completed_creation_defines_where_its_event_put_consumes_the_stored_pending_completion`
judges `witness::defines` alone over each field the `Completed` arm reads apart from the compartments: a stored
event that is absent, `Handled`, of another wait or of none, bound to another task, or at another version than
the put expects, and a put under another wait's correlation id or bound to another task. The stored event's
compartment stands in `a_stored_record_outside_the_compartment_of_the_lease_s_task_defines_nothing`, and the
proposed wait's and event's in `a_proposed_record_outside_the_compartment_of_the_lease_s_task_defines_nothing`.

| Row | What the forged commit differs in |
|---|---|
| a put that leaves the operation `Intended` ahead of the send mark | the `dispatch` trigger reads the proposed state |
| an unchanged put of the task inside a claim mark | a grant raises the token under the claiming worker |
| another task's intent at the marked destination | the `request_effect` trigger reads the proposed owner |
| a rewrite of a stored marked wait | the `register_wait` trigger requires that the store holds no such wait |
| a nested claim that raises the token and keeps the old holder | a grant names the claiming worker; the watch of row 13 |
| a nested put that leaves the task `Done`, or `Cancelled`, under the claimant and a raised token | a grant leaves the task `Running` |
| a nested put under the claimant and a raised token whose expiry the clock has passed | a grant's expiry is live |
| a creation of the marked wait under another task | the `register_wait` trigger reads the proposed owner |
| a creation of the marked wait proposed `TimedOut`, or `Cancelled` | the `register_wait` trigger reads the proposed state |
| an `Intended` reset over a stored `Dispatched` operation | the `request_effect` trigger reads the stored state |
| a creation of the marked wait whose own expectation the store does not hold | a trigger reads the defining put's `Expect` |
| a creation of the marked wait as `Completed` with no completion event beside it | the `register_wait` trigger reads the completion |
| a creation of the marked wait as `Completed` beside a `Handled` event the store does not hold | the `register_wait` trigger reads the stored event under the put's key |
| a creation of the marked wait as `Completed` beside its completion, stored bound to another task | the `register_wait` trigger reads the stored event's task |
| a creation of the marked wait as `Completed` beside the task's own event, stored `Pending` with no correlation id | the `register_wait` trigger reads the stored event's correlation id |
| a creation of the marked wait as `Completed` beside its completion under the version above the stored one | the `register_wait` trigger reads the event put's `Expect` |
| a claim that raises the token and keeps the crashed first holder | a grant names the claiming worker; `taken_over` of row 9 |
| a step that restates an intent the store already holds | row 2 credits a destination the task held no operation at |
| a request whose operation another task of the same finding stored inside the request | a trigger reads the defining put's `Expect`; the reference kernel's own schedule |
| a defining commit under another token, ahead of the takeover | a trigger reads every guard other than the lease's fence |
| a defining commit under another token, behind the takeover | the `Fenced` arm of the watch of row 13 |
| a commit under another token in a stale flight | row 10 |
| a creation of the marked wait proposed in another compartment than the task's | the `register_wait` trigger reads the proposed wait's compartment |
| a creation of the marked wait as `Completed` beside its completion put in another compartment than the task's | the `register_wait` trigger reads the proposed event's compartment |
| a creation of the marked wait as `Open` beside a `Handled` event of its correlation id, in the task's compartment, in another compartment, or with no task | the `register_wait` trigger reads each `Handled` event the commit puts under the wait's correlation id |
| a creation of the marked wait as `Open` over its completion pending at the start mark | the `register_wait` trigger reads the completion at the verb's start mark |

Three cases beside the table hold the `Open` arm.
`an_open_creation_beside_its_handled_event_or_over_a_pending_completion_defines_nothing` judges
`witness::defines` alone, with its controls: an `Open` creation alone, one beside a `Handled` event of another
correlation id, one whose completion the store holds behind the start mark alone, and a `Completed` creation
that consumes its completion, pending at the start mark or stored behind it.
`a_pending_completion_is_read_as_the_registration_rule_matches_it` judges the read at the start mark over a
world, among its forms a store that holds more than one page of pending events of the correlation id that
match no registration of the lease's task, with keys below the one event that matches and without that
event. `an_open_creation_defines_where_its_completion_becomes_eligible_behind_the_start_mark` runs the engine
with the oracle on and off: the completion stands bound to another task at the start mark and unbound behind
it, and the `Open` creation fires the episode and counts once.
