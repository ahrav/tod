# The reference kernel's verb bodies
Area: Kernel verbs

Thirteen verbs have bodies; `run_tool` and `ask_person` keep returning `NotBuilt`. For those thirteen this entry
replaces the paragraph "At M0 every body returns `KernelError::NotBuilt`" of "Fifteen verbs on one handle": the
lint expectations of the built bodies are gone, and the unit test that called them retires. The kernel's own
tests in `crates/tod-kernel/tests/verbs.rs` call the bodies, and the sealed file calls them once the two test
tickets' changes stand on this branch.

Each verb reads what it needs through the record store, plans a transaction from those reads, and commits it.
`intake` commits once for each chunk and once for a failed read, `cancel_task` commits the task and then its
waits in batches, and `dispatch` commits its mark before the destination call and its outcome after it; an error
in one phase keeps the commits of the phases before it. A commit that returns `Conflict` means another handle
wrote first, so the verb plans that transaction again from fresh reads; a plan whose reads disagree with each
other, as `read`, `intake_health` and the dispatch mark check, starts over the same way. Each transaction gets up
to eight plans, and then the verb returns `Contended`. A failure the verb cannot store as an outcome ends it with
an error and no panic. `dispatch` stores a destination's refusal or unknown outcome and returns the stored state,
which can be an outcome another handle stored first; `intake` stores a failed read unless the cursor holds newer
evidence and returns `SourceUnreadable`; an error of that storing commit, `Contended` or `Unavailable` among them,
takes the place of the answer. A row of another record variant under a key of a loaded type breaks the store's
contract and ends the verb with `Unavailable`. `Unavailable` from a commit says nothing on whether the commit
applied: the verb acknowledges nothing and sends nothing on it, and the next call reads the store before it
acts. A `Park` or `Finish` step whose commit applied and reported `Unavailable` is refused when it runs again:
with `IllegalTransition` where the task stands `Waiting`, `Pending` after a wake, or `Done`, and with
`LeaseLost` after a cancel or another claim. The task's state alone then may not tell whether the step applied;
its handled events and new waits show it. The kernel
reads time through `RecordStore::now` and the worker's `Clock` (for the time prefix of a minted id only),
randomness through `Entropy`, keeps no state between calls and iterates ordered collections only.

`KernelError` gains the variants for failures outside the six asserted ones: `Unavailable` (a port or the store
failed the call), `NotFound(Key)` (a record the call names is absent), `NotDue` (a timeout before the deadline by
the store's clock), `IllegalTransition` (the state machine refuses the move, a step or a new wait or intent names
a task that is not `Running`, a finish would leave an operation unsent, a step marks handled a pending completion
whose correlation id has no wait stored or among the step's waits, or a `Continue` step marks events handled with
no wait and no intent to continue them), `WrongTask` (an event a step marks handled that is not bound to the lease's task, an operation of
another task, or a completion bound to another task than the wait's), `NotCorrelated` (a completion event that
lacks the wait's correlation id), `PayloadMissing` (the blob store lacks an operation's payload), `TooLarge` (a
commit past the transaction bound), `Contended`, `OutOfRange` (a clock past an id's time range, a fencing token at
its largest value, a lease expiry with no later store time, or an operation's store version with too few versions
left for `dispatch`'s commits, by "A send mark takes three store versions of its operation") and `NotLeased` (a lease whose token matches a
task that no claim has granted). Minting returns `OutOfRange` on `None` and never unwraps.

- **Leases.** A lease is live while the store's clock stands at or before `lease_expires_at`; another worker's
  claim returns `LeaseHeld` then and is granted once the clock passes it. The holder's own claim is granted
  again with a new token. Each grant raises the token and sets the expiry to the store's time plus
  `LEASE_TERM_MS`; a grant whose expiry would leave no later store time is refused with `OutOfRange`, so every
  lease can pass. A fenced verb reads the task first; where the stored token differs from the lease's, it
  commits the bare fence, so `LeaseLost` comes from the store's `Fenced` result and a stale holder's call writes
  nothing. A matching token on a task with no lease holder, or with one of its two lease fields set alone, is
  refused with `NotLeased`. `commit_step` acts on a
  `Running` task only, after the token check. `register_wait` and `request_effect` answer a registered
  correlation id or an operation past `Intended` from the store under any current lease, as decision 8's repeat
  rule says, and need a `Running` task for a new wait or a new or replaced intent. Such an answer reads the task
  again after the record and returns only where the task's version stands, so the lease and the answer held
  together; a moved task starts the plan over, where a stale token gives `LeaseLost`. `dispatch` refuses a
  `Cancelled` task with `TaskCancelled` and acts on a task in any other state whose stored token is the lease's,
  a `Pending` task that a settlement woke among them, so an intent of a park step is still sent. The commits of
  `register_wait` and `dispatch`'s mark check the task's store version before the fence, and `request_effect`
  puts the task unchanged under its version, so a cancel, a takeover, a finish or a change of the task's scope
  between the read and the commit makes the verb read the task again; `commit_step` puts the task under its
  version. A step, a park and a finish leave the lease fields as
  they are, so after a wake another worker's claim waits for the stored expiry, up to `LEASE_TERM_MS` after the
  last claim, while the holder's own claim is granted at once. Package 3 owns lease release and that wake
  latency.
- **`commit_step`** refuses a task that is not `Running` before any plan or blob put, so a parked or woken task
  runs again by a claim, the holder's own included, and a step on it before that claim is `IllegalTransition`.
  It then plans the step's waits, as `register_wait` does, then the handled events, then the effects, keeping
  the last request of each operation id, as `request_effect` does, then the task's move through
  `machines::task`. A handled event that is not bound to the lease's task refuses the step with `WrongTask`, and
  every other listed event is marked, by the lead's ruling on request `11-review-spec-readings`: an event bound
  to the task and carrying a correlation id is the run's to handle, and invariant 1 is an atomicity rule, so a
  `Continue` step with no wait and no intent marks its events in the commit of the task's own record. Whether a
  step may handle such a completion before its wait registers is the tasks, leases and waits package's. A
  park that rests on an open wait stored before the step checks that wait's version in its commit, so a
  settlement that lands first makes the park read again and find no open wait; a witness the step itself puts
  under `Absent` takes no check, since that put conflicts and the plan runs again. The move is judged before any
  payload is stored. A `Finish` step is refused with `IllegalTransition` while the task would keep an operation
  that is `Intended` or `Dispatched`, its own new intents included, because no claim grants a `Done` task a lease
  to send it; `request_effect`'s task put makes a finish that read the task before a new intent read it again. A
  `Finish` step may carry new waits; they settle as any wait does, and a settlement wakes only a `Waiting` task.
- **`register_wait`** takes as the early completion the first pending event, in key order, that carries the
  correlation id and is unbound or bound to the task; the registering commit marks it handled and binds it to
  the task.
- **`settle_wait`** refuses a completion event that lacks the wait's correlation id with `NotCorrelated` and
  one bound to another task than the wait's with `WrongTask`, binds an unbound completion event to the wait's
  task, and returns a `Waiting` task to `Pending` in the same commit. A settlement that reads the task in another
  state checks the task's version, so a park that lands first makes the settlement read again and wake it.
- **`cancel_task`** raises the token in its first commit, then cancels the open waits, at most
  `TRANSACTION_BOUND` in each further commit. A cancel of a cancelled task commits only the waits a crash left
  open; a cancel of a `Done` task is `IllegalTransition`.
- **`intake`** dedupes against the source's stored events, read by one scan for each chunk, and stores each new
  payload in the blob store before the chunk's commit. It reads chunks until a chunk consumes no delivery or the
  call has consumed `max`, so a source that returns short pages is read to its end. It acknowledges through the
  stored position after every good check, an empty one included, so an acknowledgement lost to a crash between a
  commit and its `ack` is made again by the next check. A chunk's check carries a store reading taken when the
  read returned, and its events one taken after their payloads were stored, before the commit; a failed read
  carries a store reading taken after the read returned, with the cursor version read after it. A failed read is
  stored on the cursor by a commit of its own, retried on a conflict without a second read, unless the cursor
  already holds a good check or a failure later than it, or as old while the cursor's version has moved past the
  one read after the failure; an error of that commit, `Contended` or `Unavailable`, returns in place of
  `SourceUnreadable`. A read that returns nothing scans no event. Each other scan reads every stored event, so the
  time of a chunk grows with the stored history; a measure of intake states the stored event count beside its
  figure.
- **`intake_health`** reads the cursor, the store's clock, the source's pending events and the clock again, then
  the cursor's version again; a staleness verdict that differs between the two clock readings, or a changed
  version, starts the reads over, up to eight times, and then the call returns `Contended`, so one answer
  describes one cursor at the instant of the scan.
- **`request_effect`** derives the operation id from the compartment and the `serves` value of the task's
  stored record, never from the request. The lead's ruling on the operation id of a goal action
  (`ask:goal-operation-id`) adds the task's id as a fifth input of `OperationId::derive`, and `operation_id` in
  `ledger/` passes the stored task's id.

- **`dispatch`** refuses with `OutOfRange` an operation whose store version leaves too few versions for its
  commits, by the budget of "A send mark takes three store versions of its operation". It checks the publish
  set of the task's effective authority before any destination call: on `Dispatched` it looks the write up only after that check, so a revoked grant calls the destination neither
  for a lookup nor for a send. Before a denial and before a lookup, it reads the task, the operation and each
  scope of the chain again and starts the plan over where a version changed, so both rest on rows that held
  together at one instant; a grant changed after that instant is not undone. It commits the dispatch mark with a check on the task's version, the fence, a
  check on the version of each scope it read for the publish set, and the operation's put. On `Dispatched` with
  no held write it commits the same guards with a put of the operation unchanged, which raises its version, then
  delivers again under the same id. A destination error of kind `Unavailable` took no effect, so the operation
  stays `Dispatched` and the call returns `Unavailable`; `OutcomeUnknown` and every other kind store `Unknown`.
  `Refused` stores `Failed` only for a first send whose mark still holds the operation's version: a send again,
  or a first send after which another send was admitted, stores `Unknown`, since that other send can still land
  and `Failed` is final. The outcome commit carries no fence, as a receipt does, because a receipt is a fact of
  the destination; where it meets `Conflict`, the verb reads the operation again and keeps the stored state
  wherever `machines::operation` refuses the move from it. The fence is judged at the mark, and the send follows
  that commit. So "at most one write" rests on the `Destination` contract of one held write for each operation
  id. `deliver` is called again for an id after an `Unavailable` answer, after a mark whose send never ran, and,
  where a holder pauses between its mark and its send, in overlap with a successor whose lookup found no write.
  The kernel cannot tell an `Unavailable` send that took no effect from one still in flight, so a refusal of the
  send again stores `Unknown`; with no write held and no receipt, `reconcile` leaves that `Unknown` as it stands,
  and package 4 owns its settlement. The sealed cases reach no commit inside another running verb, and the
  simulation rig of the next increment does.
- **`record_receipt`** returns `Confirmed` unchanged for a repeated receipt and refuses a receipt for an
  `Intended` or `Failed` operation with `IllegalTransition`. **`reconcile`** looks up `Dispatched` and `Unknown`
  operations only.
- **`read`** denies a key that holds no record, a scope chain that returns to a scope it holds or holds an
  ill-formed scope (its `scope` other than its `id`), and a missing cited record, all as `Denied(Read)`. It follows citations through notes only; another cited record is a leaf
  whose compartment it checks. A source admitted at some depth is skipped when it is reached again at that depth
  or nearer and checked again when it is reached deeper, so a chain longer than `NOTE_CHAIN_DEPTH` denies in
  every order of the sources, and the citation walk of one pass makes at most one store read for each cited key
  and depth. After a pass that admits or denies, `read` reads the version of every row the pass used again, one
  read each: the actor's task, each scope, the record and each cited source, an absent key as absent. Equal
  versions show that the rows held their values together at one instant; a changed version starts a fresh pass,
  up to eight, and then the read returns `Contended`. A pass that fails on a port error returns that error.
