# A hold that its turn left is settled at the task's next wake and ahead of its finish
Area: Kernel verbs

Issue 287, an addition under the specification of issue 72, "package 5, the host's side". Before it, only the
turn that reserved a hold settled it. A host killed between the reservation's commit and the settle's commit left
the hold, and so did a settle that the store refused; the hold then counted against the scope's cap at every later
reservation, and no code removed it. This entry changes the model path (`crates/tod-kernel/src/model/`), the
crate-private settle under `settle_spend` (`crates/tod-kernel/src/spend/`), the waking pass of the worker and the
relay's commit of a step (`crates/tod-kernel/src/worker/`). No record's stored form, no port, no verb's signature
and no public item changes; `reserve_spend` and `settle_spend` keep their signatures and their doc comments.

- **The hold's id.** A turn reserves under the 16 bytes of the derived id of the trace entry behind which it
  stands, read as a correlation id: the run's checkpoint, `run_entry_id(run, Checkpoint, 0)`, for the turn at
  position 0, and the input entry of the position before, `run_entry_id(run, Input, p - 1)`, for the turn at
  position p. Both entries stand before the turn reserves: a turn refuses a run with no checkpoint, and its
  position is the first with no input entry, so the input of the position before stands. One key read at a hold's
  bytes therefore leads to an entry that names the hold's task and run. The turn's own input id would not do:
  six of a turn's sites lie between the reservation's commit and the input's commit, and a hold left there would
  name no entry. The id has the form of a minted one, six bytes of time (the run id's) and ten bytes of digest,
  and every check that the kernel and the records make of a correlation id takes it. A turn whose reservation is
  admitted under this id draws nothing from the entropy port. Three places read a hold's id: `Spend::admit` and
  `Spend::settle`, which compare it with the row's holds, and the model port's `call`, which takes it as the key
  of one attempt. One turn alone commits the input entry of a position, and only that turn sends, so the kernel
  makes at most one `call` under an id. A hold's id belongs to one run and one position, and each scope has a
  spend row of its own; the same id stands in two rows only where a store write moved the task to another scope
  between two reservations at one position (limit 6).
- **A second reservation at one position.** Where `reserve_spend` refuses the turn's id with
  `IllegalTransition`, the turn mints a correlation id, one entropy draw, and reserves once more under it. A
  refusal of that second reservation is returned as given. `reserve_spend` gives that answer for a hold that
  stands under the id: an earlier turn's at this position that committed no input entry and did not release its
  hold (a kill, a release that the store refused, or a reservation whose commit applied and whose reply was
  lost), or a turn of the same run that overlaps this one. It also gives it for a task that is not `Running`,
  which the second reservation then refuses the same way at the cost of one draw and one more plan. Issue 287
  rules that a second reservation at one position goes under a minted id: a form that replaced the standing hold
  under the same id would let the turn that loses the position, which releases its hold at nothing, remove the
  hold that the winning turn sends under.
- **The settling pass.** `Kernel::settle_left_holds(lease, task)`, crate-private, takes a lease and the task row
  of the lease's task; its caller holds the lease and has no turn of the task under way. It reads the spend row of
  the task row's scope by one key read, and an absent row ends it. For each hold of the row, in the row's order,
  it makes one key read of the trace entry at the hold's bytes. A hold whose bytes name no entry, or an entry of
  another task, stays as it stands. Otherwise the entry gives the run, and the position is the first whose hold id
  equals the hold's, found by computing ids from position 0 up to 61,676, the count of trace parts that one turn's
  manifest holds; a hold that fits none stays. No turn reserves above that count: a turn refuses a history whose
  part index reaches it ahead of its quote and its hold, and each earlier turn adds at least its input to the
  parts. The pass then reads the turn's entries at that position through `run_entry`, the read that the turn's
  own walk makes of an entry of its run, and settles the hold at the charge of this table:

  | The turn's entries at its position | The charge |
  |---|---|
  | no request entry | nothing: the turn sent nothing |
  | a request entry, and an output, a fault or a late-output entry, read in that order | the `cost` that entry stores: the answer's cost, or the fault's charge |
  | a request entry and none of the three | the hold's amount: the call may have been billed |

  A row at one of the turn's ids that names another task, another run or another label ends the pass there with
  `WrongTask`, as it ends the turn's own walk; that hold stays, and so does every hold behind it in the row, until
  the row is gone. No writer of the kernel puts such a row, since an entry's id is a digest of its run, its label
  and its position. The first read, at the hold's bytes, is no such case: an entry of another task there means a
  hold of another task's turn, which the pass leaves. A hold that another writer removed between the pass's read
  and its settle posts nothing. The first failed read or settle, a settle that the fence refuses among them, ends
  the pass with its earlier settles standing and returns the error.
- **The fence.** The pass's settle is the plan of `settle_spend` with one guard added, the fence of the caller's
  lease: the crate-private settle takes an optional lease, and `settle_spend` and a turn's settle of its own hold
  pass none and stay unfenced. The holder of the task's newest lease may sort a turn it did not make, and no one
  else does. Every commit of a turn ahead of its send carries its lease's fence: the reservation, the input entry
  and the request entry. The pass's settle commits only while its caller's token is the task's. A turn under an
  older token that had not committed its request entry cannot commit it any more and so cannot send, and the pass
  that finds no request entry releases a hold under which nothing can be sent. A turn under the same token is the
  caller's own, and none is under way. A caller whose lease another worker took over is refused by the fence, so
  it settles nothing of the later holder's turn. Without the fence it could: a worker whose renewal answers
  `Unavailable` or `Contended` goes on into its waking pass under the lease it has, and `wake_context` checks no
  lease. A turn under an older token that had committed its request entry may still send and write its outcome.
  The pass posts the hold's amount for it; that turn's own late settle then finds no hold, posts nothing and
  reports the hold's amount as its charge, as decision 80 has it for a hold that another writer removed. By the
  decision panel's ruling of 16 December (3 of 3), which the published body of issue 287 holds, a turn answered
  after a takeover is charged its hold's amount; limit 2 states what that costs.
- **Where the worker runs the pass.** At two points, and the pass's error is dropped at both: a pass that fails
  leaves the hold for the next one, and neither a wake nor a finish gains a way to fail. The pass frees room and
  guards nothing, since a hold that it does not settle still counts. In the waking pass that prepares a run, once
  a wake, behind `reconcile_task` and `wake_context` and ahead of the mints of the submit's id and of the run id,
  with the worker's lease and the task row that `wake_context` returned, so ahead of the run's first reservation;
  the waking pass reads the task row no more often than before. And ahead of each finishing step: the relay,
  behind its checks of the step's waits and ahead of the step's verb, reads the task row under the lease's token
  and runs the pass with that lease where the read answers. A step that parks or continues runs no pass, and
  neither does a seeking pass or the take-in. The worker makes one request of a run at a time and holds no run in
  a waking pass, so no turn under the worker's own token is under way at either point. The wake serves a kill: the
  next holder settles what the dead turn left before its own first reservation. The finishing step serves a
  settle that the store refused inside a run that then ends, which has no later wake.
- **What it costs.** A waking pass makes one key read more, of the spend row, and one key read for each hold of
  the row. A finishing step makes those and one read of the task row. A left hold of the task costs two to five
  further key reads and one commit, and one digest for each position up to its turn's; a hold whose bytes name an
  entry of the task and fit no position costs 61,677 digests at each pass. The count of holds in a row is the
  count of turns in flight in the scope, one for each worker that runs a task of it, plus the holds that no pass
  settles (the limits below); the stored form bounds a row's body at 1 MiB, about 40,000 holds. The pass's reads
  grow with the row as each reserve and each settle already does, which rewrites the whole row.

## The landed sentences this entry narrows

Every landed entry and the specification's body keep their bytes. Each sentence below, quoted word for word, now
reads as this entry says.

- From `80-model-call-is-the-one-path-to-a-model-reserved-before-and-se.md`: "commit 1, the reservation under a
  correlation id minted for the turn, with `reserve_spend`'s refusals returned as given". The id is the hold id
  above. A refusal of that reservation with `IllegalTransition` is answered by one reservation under a minted id;
  every other refusal, and each refusal of the second reservation, is returned as given.
- From the same entry: "A settle refused before it applied leaves the hold" and "A kill leaves its hold, which
  counts until a settle". Both stand; the settle that ends the hold is now the settling pass's, at the task's next
  wake or ahead of its finishing step.
- From the same entry: "A recovery other than stop permits a new call under a fresh id and a fresh reservation".
  The new turn's id is fresh because its position is new.
- From `79-reserve-spend-and-settle-spend-hold-a-request-s-spend-and-se.md`: "a correlation id is single use
  within a scope, and once its hold is settled no reservation of that scope uses it again". A turn's id is
  reserved again only by a later turn at the same position of the same run, after the earlier hold was released
  at nothing, where a run's turns are made one after another, as the worker makes them. No call was made under
  the earlier reservation: `call` follows the input entry's commit and the request entry's, and an input entry
  put under `Expect::Absent` would have moved the position. None of the
  earlier hold's settles is outstanding either: every reservation and every settle puts the whole spend row under
  `Expect::Version` or `Expect::Absent`, and `Spend::admit` refuses an id that stands, so the id is reserved
  again only after the settle that removed it landed, and a late copy of a commit planned on an older version of
  the row is refused. Beside that premise stands a second one: a caller of the public `reserve_spend` that holds
  under the 16 bytes of the checkpoint entry or of an input entry of any task of the scope is, to the settling
  pass, a turn of that task, and its hold is settled by that turn's entries under the fence of that task's
  newest lease. No caller in the repository does so, and a minted id meets such bytes by chance alone.
- From the same entry: "`settle_spend` takes no lease, and its one put of the settled row under `Version(v)`
  carries no fence and no guard". The verb stands so, and a turn's settle with it; the settling pass settles
  through the same plan with the fence of its caller's lease added.
- From the specification, issue 72: "(2) `reserve_spend` with the quote under a correlation id minted for the
  turn; a refusal is returned with nothing sent" (#72:152), narrowed as the sentence of decision 80 above. "It
  leaves the row by a settle alone: a dead run's hold stays and counts" (#72:146). "Only a kill, a failed settle
  and a reservation with an unknown commit outcome leave a standing hold" (#72:153). "one that fits beside it is
  admitted" (#72:178), of the leg of a dead worker's hold: its refused reservation is made before the task's next
  wake and stands as written, and its admitted reservation, the fresh run's model call, follows the fresh worker's
  waking pass, so it is admitted with the dead hold released. And P5-CAP's "A settle replaces its hold by its
  charge once, also after its worker lost the lease, and a dead run's hold counts until then", with its
  falsifiers "a hold released at a takeover" and "a fenced settle" (#72:217). A dead run's hold counts until its
  task's next wake. What a takeover then does is a settle by the turn's entries, which releases at nothing only a
  hold whose turn left no request entry. A turn's settle of its own hold stays unfenced and applies after its
  worker lost the lease where the hold still stands; where the next holder's settling pass came first, it finds
  no hold. The settling pass's settle of a hold it did not make carries the fence.
- From the specification: "A waking pass runs `reconcile_task`, `wake_context`, from the last ticket on
  `begin_run` (decision 14), then `submit`" (#72:103). From the specification and from
  `82-the-worker-is-a-value-its-caller-steps-and-its-relay-answers.md`: "The relay answers each request with one
  run-side verb under the worker's lease" (#72:104). From `274-the-waking-pass-repeats-a-contended-read.md`: "In
  the first waking pass of a wake the worker calls, in this order, `reconcile_task`, `wake_context`, the mint of
  the submit's id, the mint of the run's id, `jobs` and `begin_run`." The waking pass runs the settling pass
  between `wake_context` and the mint of the submit's id, and the relay of a finishing step runs it ahead of the
  step's verb.

## The limits that stay

1. A turn that left a request entry and no outcome is charged its hold's amount, since no record tells a request
   that was never sent from one whose answer was lost. Six of a turn's 18 sites lie there, two of them ahead of
   the call. Three kills at such a site cost a scope three quotes as settled spend with a bill of nothing. So a
   spend row's settled amount is an upper bound of the bill, and equals it where every turn's own settle applied.
   An operator sees none of this but the row itself: no command of the binary prints a spend row. By a recorded
   ruling of the project the conservative rule of decision 80 stays.
2. A turn whose worker lost the lease between its request entry and its outcome entry, and whose task the next
   holder woke before the answer came, is charged its hold's amount and not its cost: the settling pass comes
   first, and the turn's own settle then finds no hold. A call that outlasts the rest of its lease beside a second
   worker is enough; it needs no kill. A worker renews only at the top of a pass, and only once 20,000 ms or less
   of its lease remain (`RENEW_AHEAD_MS` of `crates/tod-kernel/src/worker/mod.rs`), so a pass can start with just
   over 20 s left and a call that takes longer than about 20 s can reach this wherever another worker seeks work;
   behind a renewal that answered `Contended` or `Unavailable` a shorter call can. Before this entry that turn's
   settle posted its cost. The late turn's output entry stores the answer's cost, so the amount posted above the
   bill is the hold's amount less that entry's cost and can be read from the trace.
3. A hold of a task whose settling pass does not run again stays: a task cancelled with a hold left, and a task
   whose finishing step's settling pass failed. So does a hold at or behind a row that ends the settling pass, one
   at a turn's id that names another task, run or label, which no writer of the kernel puts.
4. A hold under a minted id stays where its turn does not settle it: one made by a caller of the public
   `reserve_spend`, and one of a second reservation at one position.
5. Where a second turn ran at a position under a minted id, the settling pass sorts the first try's hold by that
   turn's entries: it posts that turn's cost a second time, or the hold's amount. It never posts less than a turn
   was billed. Before this entry that hold stayed whole. One unknown outcome is enough to reach it: a reservation
   whose commit applied and whose reply was lost leaves its hold under the turn's id, the run's next model call
   is a turn at the same position under a minted id, and the finishing step's settling pass then posts that
   turn's cost once more for the first hold. A caller of the public `model_call` that overlaps two turns of one
   run can also reserve a turn's id again after the first turn's settle at its cost; the second turn's input
   commit then meets the first turn's entry, so it sends nothing and releases its hold at nothing, and a kill
   between those two commits leaves a hold that the settling pass charges at the first turn's cost once more.
6. The settling pass reads the spend row of the scope that the task row names at the pass. A hold in the row of
   another scope, where a store write moved the task between the reservation and the pass, stays.
7. A task that parked keeps its left holds until its next wake.
8. The settling pass's reads grow with the count of holds in the scope's row.

What stays outside this entry: a read of a provider's bill by correlation id, which could settle an unsent
request at nothing (the hold's id is the id the adapter's `call` receives and is derived from the trace, so such
a bill joins to its turn); a command that raises a scope's cap, and one that prints a spend row; the cost of
rewriting the whole spend row at each reserve and settle; and the settling pass for a cancelled task. A stored
link from a hold to its turn is unnecessary, since the derived id is the join, and by a recorded ruling of the
project this form stands in place of such a link.
