# A hold that its turn left is settled at the task's next wake and ahead of its finish
Area: Kernel verbs

Issue 287, an addition under the specification of issue 72, "package 5, the host's side". Before it, only the
turn that reserved a hold settled it. A host killed between the reservation's commit and the settle's commit left
the hold, and so did a settle that the store refused; the hold then counted against the scope's cap at every later
reservation, and no code removed it. This entry changes the model path (`crates/tod-kernel/src/model/`), the
crate-private reservation under `reserve_spend` and the crate-private settle under `settle_spend`
(`crates/tod-kernel/src/spend/`), the waking pass of the worker and the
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
  hold that the winning turn sends under. Each of a turn's two reservations carries one condition on the trace
  more than `reserve_spend`'s plan: the input entry of the turn's position is absent. The condition stands in
  two places, a read of the plan ahead of the cap and a check of the plan's commit. Both stand: the check is
  added beside the read, and the read stays.

  The read is a preflight. Each plan reads the entry's key behind its read of the spend row, its read of the
  store's clock and its check of that row's compartment, and ahead of `Spend::admit`. Where a row stands at the
  key at that read, the plan puts no blob and commits nothing, and the turn answers `Contended`; a read that
  fails answers `Unavailable`. The read judges the key alone: a row of any task, run or label counts as taken.
  In the order of one plan's answers the read stands behind the refusals of the task row, the lease, the quoted
  placement and the scope row, a failed read of the spend row or of the clock, and the spend row's compartment.
  `Spend::admit` comes behind it and gives one of three results, and each later check stands on one arm alone:

  - An id that stands among the holds: `IllegalTransition`. `Spend::admit` makes this test ahead of the cap.
  - A hold that fits under the cap: `OutOfRange` where the put and one settle for each hold of the grown row
    would pass the store's version ceiling, and otherwise the put of the grown row.
  - A hold over the cap: the alert's path, which makes no test of the version ceiling. It answers `OutOfRange`
    where the alert's note id cannot be made, `Denied(Budget)` with no write where the note stands, and
    otherwise puts the alert's blob, commits the note and answers `Denied(Budget)`. A quote over the cap on a
    spend row at the version ceiling therefore still writes a new note.

  So a turn whose plan finds the key taken beside a hold under its derived id answers `Contended` and mints no
  id, where the refusal of the id would have led to a mint and a second reservation, and a turn over the cap
  whose plan finds the key taken writes no alert. The read costs each plan that reaches it one key read, a plan
  that then ends at an id that stands or over the cap included. Where that read fails, `Unavailable` takes the
  place of the answer the plan would have given behind it: the refusal of the id with the mint it leads to, or
  the cap's denial with its alert.

  The check is a condition of the plan's one transaction, the put of the grown spend row or the put of the
  alert's note: an `Expect::Absent` check of the entry's key beside the fence and the check of the scope row's
  version, which the commit judges in that order. A plan that ends with no transaction carries no check: the
  refusal of an id that stands, of the version ceiling or of an alert's note that stands, and a failed blob
  put. An entry that lands at the key behind such a plan's read is not judged again, so a turn over the cap
  whose note stands answers `Denied(Budget)` beside a key taken behind its read; it writes nothing. Where a
  transaction is made and an entry lands at the key between the plan's read and its commit, the commit is
  refused and nothing of it lands: no hold, and no note from that put. An over-cap plan has put the alert's
  blob ahead of that commit, and the blob stands with no note. The refused plan runs again from fresh reads, as
  after every conflict, up to eight plans in all. The turn's answer is then the fresh plan's: `Contended`
  where it reaches the read of the key, an earlier refusal of that plan where one applies (a cancelled task, a
  lost lease, a moved placement), and `Contended` where the eighth plan's commit is refused.

  A taken key shows that a row stands at it and nothing on who put it. Another turn of the run may have taken
  the position behind this turn's walk of its history, and may have sent and settled under the id this turn
  derived or hold the hold under that id; a host's `record_trace` at a minted id that equals the key, or a store
  write, puts such a row as well. The public `reserve_spend` makes no such read and carries no such check.
  Against the base of this entry, `46ecc01f`, each plan of a turn's reservation that reaches the read makes one
  key read more.
- **The settling pass.** `Kernel::settle_left_holds(lease, task)`, crate-private, takes a lease and the task row
  of the lease's task. Ahead of any read it refuses a task row of another task with `WrongTask`, and then a task
  row that holds no holder or half a lease with `NotLeased`, by the shape test that the lease read `fenced` makes
  of a row; it reads the task row no more often for that. Its caller holds
  the lease and has no turn of the task under way under the lease's token, which no code of the pass checks. It
  reads the spend row of the task row's scope by one key read, and an absent row ends it. For each hold of the
  row, in the row's order, it makes one key read of the trace entry at the hold's bytes. A hold whose bytes name
  no entry, or an entry of another task, stays as it stands. A checkpoint entry of the task stands behind the turn
  at position 0 alone, and an input entry of the task behind the turns from position 1 up, so the entry's label
  gives the positions to search; a hold under an entry of any other label stays. The position is the first of
  those whose hold id equals the hold's, found by computing ids up to 61,676, the count of trace parts that one
  turn's manifest holds; a hold that fits none stays. No turn reserves above that count: a turn refuses a history
  whose part index reaches it ahead of its quote and its hold, and each earlier turn adds at least its input to
  the parts. The pass then reads the turn's entries at that position through `run_entry`, the read that the
  turn's own walk makes of an entry of its run, and settles the hold at the charge of this table:

  | The turn's entries at its position | The charge |
  |---|---|
  | no request entry and no output, fault or late-output entry | nothing: the turn sent nothing |
  | a request entry of another scope, beside an input entry of the same scope and compartment | nothing: no call was sent under this row's hold |
  | a request entry of the row's scope and one output, fault or late-output entry of its scope and compartment whose payload is stored | the `cost` that entry stores: the answer's cost, or the fault's charge |
  | a request entry of the row's scope and one such entry whose payload is a pointer | the hold's amount: the model path stores the payload of each outcome entry it writes, so the pass takes no charge from that entry's `cost` |
  | a request entry of the row's scope and none of the three | the hold's amount: the call may have been billed |

  A turn's entries carry the scope whose row took its hold: the turn reserves in the scope of its task snapshot,
  and its reservation plan refuses a task found outside that scope or compartment with `Contended`; every entry of
  the turn takes its scope and compartment from that one snapshot, and its input and request commits check the
  task row's version. A coherent request entry of another scope is therefore the entry of a turn that reserved in
  another row, and this row's hold sent nothing. The pass refuses with `Contended`, and so ends there, a position
  with an output, a fault or a late-output entry of this turn and no request entry, a position
  whose outcome entries number more than one or name another scope or compartment than its request entry, and a
  request entry of another scope whose input entry is absent or names another placement; the turn's own walk of
  its history, at a position that holds an input entry,
  refuses an output beside a fault or a late output and reads neither id where no output stands, so the pass alone
  refuses a fault beside a late output there. A turn commits its request entry ahead of its send and its outcome
  entry behind it, so the model path's own writes leave no outcome entry at a position with no request entry.
  Where the pass meets one, it has made two reads at two instants: it read the key of the request entry and found
  no row, and it then read an outcome entry of this turn. No state is known in which both held: a request entry
  can land between the two reads, as where a host that continues the run under a newer lease commits the request
  entry and its outcome behind the pass's first read. The two reads show nothing on a send and nothing on how the
  position came to hold the one entry without the other, so
  the pass leaves that hold; a turn cut ahead of its request entry leaves none of the three, and its hold is
  released at nothing. The pass's settle refuses a spend row that holds two holds under one id
  with `Contended`, ahead of any write, since a charge could then be posted once for each copy; it judges the row
  that its own plan read and every id of it, so an id that was doubled behind the pass's opening read of the row
  is refused as well, whichever hold is being settled. A row at one of the
  turn's ids that names another task, another run or another label ends the pass there with `WrongTask`, as it
  ends the turn's own walk. The arm of an absent request entry reads the three outcome ids through `run_entry`,
  as every read of a turn's entries does, in the order output, fault, late output, and ends at the first row it
  meets or the first read that fails: `Contended` for an outcome entry of this turn, `WrongTask` for a row of
  another task, run or label. An output of this turn ahead of a foreign row at the fault id therefore answers
  `Contended`, and either answer leaves the hold. At
  each such end that hold stays, and so does every hold behind it in the row. A later pass goes on past that
  point once the spend row it reads afresh holds each id once and the entries at the hold's position no longer
  end it, and where no other refusal meets it. Removing one copy of one doubled id is in general not enough: a
  third copy of that id, or another doubled id, still ends each fenced settle of the row, whichever hold it
  settles. The public `settle_spend` and a turn's own settle take no fence and make no test of doubled ids, so
  they remove a copy. They also settle a hold at which the pass ended, at the charge their caller gives, and a
  later pass then finds no such hold and goes on, with the position's entries standing as they were. A store
  write can put the position's entries right. The model path's own writes never put such rows, since each
  derives its id from its run, its
  label and its position, and `Spend::admit` refuses an id that stands. A host's `record_trace` or
  `record_model_request` puts an entry at a minted id under `Expect::Absent`, which lands on a turn's vacant id
  only where the host's clock reads the run's millisecond and its entropy draw holds that id's 80 digest bits,
  and a store write can put any row. Matching placements show that the rows read agree, and nothing on who wrote
  them. The first read, at the hold's bytes, is no such case: an entry of another task there means a hold of
  another task's turn, which the pass leaves. A hold that another writer removed between the pass's read and its
  settle posts nothing. The first failed read or settle, a settle that the fence refuses among them, ends the pass
  with its earlier settles standing and returns the error.
- **The fence.** The pass's settle is the plan of `settle_spend` with the fence of the caller's lease added to its
  commit and the refusal of a doubled id, stated above, ahead of it. The crate-private settle takes an optional
  lease for both, and `settle_spend` and a turn's settle of its own hold pass none and stay unfenced. A turn that
  ends ahead of its send releases its hold at nothing through the same settle with no lease, and passes the hold
  that its reservation put: where the first hold under the id has another amount or another reservation time, the
  release finds no hold and writes nothing (limit 10). The holder of the task's newest lease may sort a turn it
  did not make, and no one
  else does. Every commit of a turn ahead of its send carries its lease's fence: the reservation, the input entry
  and the request entry. The pass's settle commits only while its caller's token is the task's. A turn under an
  older token that had not committed its request entry cannot commit it any more and so cannot send, and the pass
  that finds no request entry and no outcome entry releases a hold under which nothing can be sent. A turn under
  the same token is the
  caller's own, and none is under way. A caller whose lease another worker took over is refused by the fence, so
  it settles nothing of the later holder's turn. Without the fence it could: a worker whose renewal answers
  `Unavailable` or `Contended` goes on into its waking pass under the lease it has, and `wake_context` checks no
  lease. A turn under an older token that had committed its request entry may still send and write its outcome.
  Where the pass reads the turn's entries before its outcome entry commits and the pass's settle lands first, the
  pass posts the hold's amount for it; that turn's own late settle then finds no hold, posts nothing and reports
  the hold's amount as its charge, as decision 80 has it for a hold that another writer removed. By the decision
  panel's ruling of 16 December (3 of 3), which the published body of issue 287 holds, a turn answered after a
  takeover is charged so; limit 2 states when and what that costs.
- **Where the worker runs the pass.** At two points, and the pass's error is dropped at both: a pass that fails
  leaves the hold for the next one, and while the worker's store handle stays usable neither a wake nor a finish
  gains a way to fail (limit 9 names the handle that a damaged row quarantines). The pass guards nothing: a hold
  that it does not settle still counts, and the cap is judged at each reservation. A settle below its hold frees
  room, and limit 5 names a charge above the hold, which raises the row's sum. In the waking pass that prepares a
  run, once a wake, behind `reconcile_task` and `wake_context` and ahead of the mints of the submit's id and of the
  run id, with the worker's lease and the task row that `wake_context` returned, so ahead of the run's first
  reservation; the waking pass reads the task row no more often than before. And ahead of each finishing step: the
  relay, behind its checks of the step's waits and ahead of the step's verb, reads the task row under the lease's
  token and runs the pass with that lease where the read answers. A step that parks or continues runs no pass, and
  neither does a seeking pass or the take-in. The worker makes one request of a run at a time and holds no run in
  a waking pass, so no turn under the worker's own token is under way at either point. The wake serves a kill: the
  next holder settles what the dead turn left before its own first reservation. The finishing step serves a
  settle that the store refused inside a run that then ends, which has no later wake.
- **What it costs.** A waking pass makes one key read more, of the spend row, and one key read for each hold of
  the row that it visits before it ends. A finishing step makes those and one read of the task row; where that
  read meets a token other than the lease's it makes a guard-only commit attempt and runs no pass. A visited left
  hold of the task costs one digest for each position up to its turn's and, for a settle whose first plan still
  finds the hold (each `Conflict` plans again, up to eight plans), one commit and five further key reads where no
  request entry stands or a request entry of the row's scope stands (the request entry, the three
  outcome entries and the spend row of the settle's plan), and six where a request entry of another scope stands
  (the input entry too). A settle whose reread finds the hold gone costs its spend read and no commit, and a
  position that the pass refuses ends it with no commit. A hold under an input entry of the task whose id carries
  the time of the entry's run and fits no position costs 61,676 digests at each pass; a hold under an entry of
  the task of another label, or of another run's time, costs none. Each plan of the pass's settle copies the ids
  of the row's holds, 16 bytes for each, and sorts them to find a doubled one, beside the whole row that the plan
  decodes and writes. The count of holds in a row is the
  count of turns in flight in the scope, one for each worker that runs a task of it, plus the holds that no pass
  settles (the limits below); the stored form bounds a row's body at 1 MiB, about 40,000 holds. The pass's reads
  grow with the row as each reserve and each settle already does, which rewrites the whole row.

## The landed sentences this entry narrows

Every landed entry and the specification's body keep their bytes. Each sentence below, quoted word for word, now
reads as this entry says.

- From `80-model-call-is-the-one-path-to-a-model-reserved-before-and-se.md`: "commit 1, the reservation under a
  correlation id minted for the turn, with `reserve_spend`'s refusals returned as given". The id is the hold id
  above. A refusal of that reservation with `IllegalTransition` is answered by one reservation under a minted id;
  every other refusal, and each refusal of the second reservation, is returned as given. Each of the two
  reservations also answers `Contended`, with no blob put and nothing committed, where a row stands at the key
  of the turn's input entry at the plan's read, which comes ahead of the hold's admit and so ahead of the
  refusal of an id that stands and of the cap. Where an entry lands at that key behind the read and ahead of the
  plan's commit, the commit's check of the key refuses the commit: no reservation and no alert's note of that
  plan lands, an alert's blob put ahead of the commit stands, and the turn's answer is that of the plan that
  runs next, `Contended` where that plan reaches its read of the key.
- From the same entry: "A turn whose input id another turn took first has lost its position: it settles at nothing,
  writes no trace entry and returns `Contended`, and a new call takes the next position. It leaves two commits on
  the spend row and `append` as an unreferenced blob, so it commits by design (C6)." From the specification: "A
  turn that finds its input's id taken settles at nothing, writes no trace entry and is refused; it leaves the
  spend row's version moved and its bytes as an unreferenced blob (C6)." (#72:158). A reservation plan that reads
  an occupied input key answers `Contended` with nothing committed and no blob put. A turn that reserved and meets
  the taken key at its input commit still leaves two commits on the spend row, its reservation and its release,
  and `append` as an unreferenced blob. An entry that lands between the plan's read and its commit follows the
  bullet above.
- From the same entry: "A settle refused before it applied leaves the hold" and "A kill leaves its hold, which
  counts until a settle". Both stand; the settle that ends the hold is now the settling pass's, at the task's next
  wake or ahead of its finishing step.
- From `79-spend-is-the-twelfth-record-kind-with-the-code-12.md`: "A hold whose run died stays a hold and counts
  against the cap; a rule that clears a dead run's hold is OQ5's and a later ticket's". From the specification:
  "A dead run's hold counts against its scope's cap until it is settled; the one remedy here is a raised cap, a
  store commit that no command makes" (#72:274), and OQ5's "Now: nothing clears it; its reservation time is
  stored so that a later rule changes no stored form, and no record links a hold to its task" (#72:291). This
  entry is that rule for a hold that the settling pass reaches and places, at its task's next wake or ahead of
  its finishing step. The hold's derived id is the link to its turn, and no record gains a field. The holds of
  limits 3, 4, 6 and 9 still stay, but for the hold of a task that rests at the restart bound, which limit 3 names
  as a delay.
- From `337-the-limits-of-a-stand-that-ends-by-time.md`: "Each grant behind a rest whose wake starts a run is a
  started run under its task's budget rule, and a hold that a dead run placed stays against its scope's cap, as
  #72 states it." A hold that a dead model turn left at a task at the restart bound stays through the task's
  rest. The waking pass of the grant behind the rest settles it where the pass reaches the hold and its settle
  applies.
- From `80-model-call-is-the-one-path-to-a-model-reserved-before-and-se.md`: "A recovery other than stop permits
  a new call under a fresh id and a fresh reservation". The new turn's id is fresh because its position is new.
- From `79-reserve-spend-and-settle-spend-hold-a-request-s-spend-and-se.md`: "a correlation id is single use
  within a scope, and once its hold is settled no reservation of that scope uses it again". Where a run's turns
  are made one after another, as the worker makes them, a turn's id is reserved again only by a later turn at the
  same position of the same run, after the earlier hold was released at nothing, and no call was made under the
  earlier reservation: `call` follows the input entry's commit and the request entry's, and an input entry put
  under `Expect::Absent` would have moved the position. Limit 5 states what a caller of the public `model_call`
  that overlaps two turns of one run reaches. Where the settling
  pass released the earlier hold on its turn's behalf, that turn's own release can still be outstanding: a turn
  under an older token that stalls ahead of its input commit keeps its unfenced release, which removes only a hold
  of the amount and the reservation time of its own. The worker
  mints a fresh run id at each wake, so its turns never reserve the id of another worker's run; limit 10 states
  what a host reaches that continues such a run. Where the earlier turn released its own hold, as a run's turns
  made one after another do, none of the earlier hold's settles is outstanding either: every reservation and
  every settle puts the whole spend row under `Expect::Version` or `Expect::Absent`, and `Spend::admit` refuses
  an id that stands, so the id is reserved again only after the settle that removed it landed, and a late copy of
  a commit planned on an older version of the row is refused. Beside that premise stands a second one: a caller
  of the public `reserve_spend` that holds under the 16 bytes of the checkpoint entry or of an input entry of any
  task of the scope is, to the settling pass, a turn of that task, and its hold is settled by that turn's entries
  under the fence of that task's newest lease. No caller in the repository does so, and a minted id meets such
  bytes by chance alone.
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
   the call. Three kills at such a site cost a scope three quotes as settled spend with a bill of nothing. A
   whole-system kill sweep cut one goal's run of two model turns once at each
   site of its driver's list, 88 cuts, and four of them ended unlike the clean run, each by `settled` above the
   bill alone: the site behind the request entry's commit and the site ahead of the call, in each of the two
   turns. The sweep read the tree of `c3a6f5ae`. This ticket's own commits from there to its merge of the default
   branch change no production line. The merge brought other changes of the wake path, and the release of limit 10
   changed behind it; the sweep was not run on either tree. So a
   spend row's `settled` can stand above the bill wherever a hold's amount was posted for a call: by the settling
   pass, or by a turn's own settle of a fault that charges the hold. `settled` with the standing holds covers the
   bill where each billed call's hold covers its charge and that charge is posted once to its own row, or its hold
   still stands; limit 10 names a call that neither covers. Where that condition holds and no hold of a billed
   call stands, `settled` alone covers it. An operator sees none of this but the row itself: no command of the
   binary prints a spend row. By a recorded ruling of the project the conservative rule of decision 80 stays.
   The pass reads the request entry by its task, its run, its label and its scope and reads no manifest, so the
   bytes of a manifest select no charge: a request entry of the row's scope with no outcome entry is charged the
   hold's amount whether or not its manifest is well formed, and the rules of the outcome entries and of the
   placements apply to it as to every request entry. The model path writes a
   checked manifest at a turn's derived request id, and the public `record_trace` writes unchecked bytes under
   the label `request` at a minted id, so an entry with a malformed manifest stands at a turn's request id only
   where a minted id equals that derived id or a store write from outside the kernel put it.
2. A turn whose worker lost the lease after its request entry is charged its hold's amount and not its cost where
   the next holder's settling pass reads the turn's entries before the turn's outcome entry commits, and the
   pass's fenced settle commits before the turn's own settle: the turn's own settle then finds no hold. The
   provider may have answered already while the outcome entry's write is pending. It needs no kill: the span from
   the request entry's commit to the outcome entry's commit has to outlast the rest of the lease beside a second
   worker. A worker renews only at the top of a pass, and only once 20,000 ms or less of its lease remain on the
   store's clock (`RENEW_AHEAD_MS` of `crates/tod-kernel/src/worker/mod.rs`), so a pass can start with just over
   20 s left, and a span longer than about 20 s can reach this wherever another worker seeks work; behind a
   renewal that answered `Contended` or `Unavailable` a shorter span can. Before this entry that turn's settle
   posted its cost. The late turn's outcome entry stores the answer's cost, and the amount posted above the bill
   is the removed hold's amount less that cost. Neither the trace nor the spend row keeps the hold's amount, so
   no record alone shows that excess for one turn.
3. A hold of a task whose settling pass does not run again stays: a task cancelled with a hold left, and a task
   whose finishing step's settling pass failed. A task that rests at the restart bound delays the pass: `claim`
   answers `RestartBound` until the store's clock passes the last lease's expiry plus the rest of the task's count
   (`337-claim-grants-a-task-at-the-restart-bound-behind-a-rest.md`), so a hold that its last holder's turn left
   stays through the rest. Where `claim` then grants the task, the waking pass of that grant settles the hold if it
   reaches the hold and its settle applies. A task row with no stored expiry rests for good, and a cancel inside
   the rest settles nothing, since a cancelled task takes no claim. So does a hold at or behind a row that ends the
   settling pass stay: a
   position with an outcome entry and no request entry, with more than one outcome entry or with entries of
   disagreeing placements, a spend row with two holds
   under one id, or a row at a turn's id that names another task, run or label, which the model path's own writes
   never put. So does a reservation whose commit answered `Unavailable` and that a store applies after it answered,
   behind the finishing step's pass, on a task that no pass reaches again; the stores of this repository apply or
   refuse a commit before they answer.
4. A hold under a minted id stays where its turn does not settle it: one made by a caller of the public
   `reserve_spend`, and one of a second reservation at one position.
5. Where a second turn ran at a position under a minted id, the settling pass sorts the first try's hold by that
   turn's entries: it posts that turn's stored cost a second time or, where that turn left a request entry and no
   stored outcome, the first hold's own amount. That amount is the first try's quote, and it can stand below the
   second turn's bill: a second call with a longer append quotes more than the first try reserved, and can be
   billed more. The second turn's own hold, under its minted id, then still stands (limit 4) and holds that
   turn's quote, the greatest cost of its call, against the cap; it is a hold, and no pass posts it. In that case
   `settled` alone can stand below the bill, and `settled` with the standing holds covers it. Before this entry
   the first hold stayed whole. One unknown outcome is enough to reach it: a reservation
   whose commit applied and whose reply was lost leaves its hold under the turn's id, the run's next model call
   is a turn at the same position under a minted id, and the finishing step's settling pass then posts that
   turn's cost once more for the first hold. A caller of the public `model_call` that overlaps two turns of one
   run reaches the same post where the turn that loses the position reserved first: the winning turn then
   reserves under a minted id, the losing turn's input commit meets the winning turn's entry, so it sends
   nothing and releases its hold at nothing, and a kill after the loser's reserve and before its release at
   nothing leaves a hold that the
   settling pass charges at the winning turn's cost once more. In the other order, where the first turn has
   committed the position's input entry when the second turn plans its reservation, that plan reads the entry
   and reserves nothing, and where the first turn commits it between that plan's read and its commit, the
   commit's check of the entry refuses the put; either way the second turn leaves no hold for the pass to charge.
   Where that cost is above the first hold's amount, as a second call with a longer append can quote, the post
   raises the row's sum above what its reservations held, and it can carry the sum above the cap, where each
   later reservation of the scope is refused.
6. The settling pass reads the spend row of the scope that the task row names at the pass. A hold in the row of
   another scope, where a store write moved the task between the reservation and the pass, stays. Where store
   writes moved the task to a second scope and back, and the run's turn at the hold's position reserved and sent
   in the second scope, the pass releases the first row's hold at nothing, since the request entry names the
   second scope.
7. A task that parked keeps its left holds until its next wake.
8. The settling pass's reads, and the ids that each plan of its settle sorts, grow with the count of holds in the
   scope's row.
9. The settling pass reads on the worker's own store handle rows that a wake or a finish did not read before: the
   scope's spend row, the trace entry at each hold's bytes, other tasks' entries among them, and the turn's
   entries. On the SQLite adapter a read that meets a damaged row quarantines that handle, and every later commit
   on it answers `Unavailable`. The dropped error of the pass does not undo that: the wake's checkpoint commit or
   the finish's commit fails, and `tod serve` ends on the fault of its records. The pass ends at the damaged row
   and leaves the hold, so each later wake or finish of any task of the scope that reaches the row meets the fault
   again, behind a restart as well, until the row is repaired or the hold is removed. A read that fails with no
   damage leaves the handle usable. The in-memory store quarantines no handle at a read, so no case of this ticket
   observes this.
10. A host that continues a dead run's id under a newer lease, through the public `begin_run` and `model_call`,
    reserves a turn's id again once the newest holder's settling pass released the dead turn's hold at nothing.
    Where the dead turn's host still runs, stalled ahead of its input commit, that turn's input commit is fenced,
    and its unfenced release removes the hold under the id only where that hold has the amount and the reservation
    time of its own. Two reservations of one id for one amount in one millisecond of the store's clock are equal in
    both. There the stalled turn's release removes the new turn's hold, so the new turn sends with no hold
    standing, its settle finds no hold, and the row counts nothing for its call. A field that told those two apart
    would change the hold's stored form. The worker mints a fresh run id
    at each wake and continues no run of another worker.

What stays outside this entry: a read of a provider's bill by correlation id, which could settle an unsent
request at nothing (a turn that reserves under its derived id sends under it, so such a bill joins to its turn;
a second reservation at one position sends under a minted id that no trace entry records, and a model hold
reserved before this entry stands under a minted id too, so neither bill joins to a turn); a command that raises
a scope's cap, and one that prints a spend row; the cost of rewriting the whole spend row at each reserve and
settle; and the settling pass for a cancelled task. A stored link from a hold to its turn is unnecessary for a
hold under a derived id, since that id is the join, and by a recorded ruling of the project this form stands in
place of such a link.
