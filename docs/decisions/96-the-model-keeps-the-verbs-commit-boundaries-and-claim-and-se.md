# The model keeps the verbs' commit boundaries, and claim and settle read and then commit
Area: Formal evidence

Each of the model's nineteen actions is a direct alternative of `step` with its own picks, and assigns the
verdict. A commit tests its guards and applies its puts as one step; `claim` and `settle` are each a read step
that saves what the verb saw in the worker's pending read and a commit step that applies only where the stored
version is still the one read (decision 8 of issue 75).

| Action (picks) | Kernel item it follows |
|---|---|
| `claimRead` (`w`), `claimCommit` (`w`) | `claim`: its reads, then its put under the version read; a conflict is the retry loop `attempt` |
| `expire`, `kill` (`w`) | no verb: the store's clock passing the expiry; a crash at a commit boundary |
| `renew` (`w`) | `renew` of decision 4 of issue 52; the base holds no such verb |
| `staleCommit` (`w`) | a passed holder's fenced verb: `fenced` and the store's commit check |
| `registerWait` (`w`, `early`) | `register_wait`; `early` is the pending completion of `plan_wait` |
| `park` (`w`), `finish` (`w`) | `commit_step` with `StepEnd::Park` and `StepEnd::Finish` |
| `settleRead` (`w`, `pick`), `settleCommit` (`w`) | `settle_wait`: its reads, then both rows under the versions read |
| `cancelTask`, `cancelWaits` | `cancel_task`: its first commit, then `cancel_open_waits` |
| `requestEffect` (`w`) | `request_effect` |
| `mark` (`w`), `send` (`w`, `got`), `outcome` (`w`) | `dispatch`: the private `mark`, the `deliver` call read by `delivery_outcome`, the private `store_outcome` |
| `reconcile` (`i`), `recordReceipt` (`i`) | `reconcile` and `record_receipt` |

Two kernel commit shapes stand as other model steps. `dispatch`'s confirmation of a write that its lookup finds
for a `Dispatched` row is the model's `reconcile` step. One commit of `commit_step` that registers a wait and
parks is two model steps, `registerWait` then `park`, and `request_effect`'s put of the task is its own step
before a later `park` or `finish`. The split adds intermediate states, so at those steps the invariants are
checked on a superset of the kernel's states.

The picks stand as these names: `w` a worker, `early` a Boolean, `pick` the settlement's target (`Completed` or
`TimedOut`), `got` the send's answer (`delivered`, `lost`, `dropped` or `refused`, the set `ANSWERS`) and `i` an
operation row's id, drawn from the two workers' ids. The verdict takes six words: `Init`, `Ok`, `ClaimConflict`,
`SettleConflict`, `Fenced` and `Refused`. The link that a later ticket builds reads the action names, the picks
and the verdict words by name.

The guards and writes that no sheet fixes, each with the kernel item it follows:

- `kill` sets the flight to `idle`: a crash loses the worker's call state, and a write the destination already
  took stands.
- `renew`'s put clears `expired` and keeps the token (decision 4 of issue 52).
- `registerWait` needs a `Running` task and an absent wait (`register_wait` on a running task's one wait).
- `finish` passes `false` as the open-wait argument of `taskEdge` and tests no operation (`commit_step`). Its
  guard of no open wait is the sheet's, and it is narrower than `commit_step` at this base, which accepts
  `Running` to `Done` whatever the open-wait argument says; issue 58 makes that edge require no open wait too,
  which the model's guard already matches.
- `cancelTask` keeps `holder` and `expired`; `cancelWaits` needs a `Cancelled` task and
  `waitEdge(wait, "Cancelled")` (`cancel_task`, then `cancel_open_waits`).
- `reconcile` and `recordReceipt` are guarded by `opEdge(state, "Confirmed")`, since an edge guards every move.
  Their held-write guard is the sheet's: the model assumes that a receipt belongs to a write held under its id,
  while `record_receipt` takes its caller's receipt on trust and only `reconcile` looks the write up.
- `mark` picks its path by the row's state: a first send from `Intended` also tests `opEdge(state,
  "Dispatched")`, and a send again from `Dispatched` needs an empty lookup (the private `mark` matches `Intended`
  for a first send and `Dispatched` for a send again); both need the row to exist.
- `send` accepts only the four answers of `ANSWERS`, which the step's pick and `outcome`'s guard read too.
- `staleCommit` is enabled in every task state, since the store's fence refuses a stale token whatever the task's
  state.
- `reconcile` and `recordReceipt` draw `i` from the ids the two workers derive (`actionIds`, a `pure val`), and
  `confirmable` tests that the row exists. That set reads no state, so TLC's trace names the action and its pick
  at every step; a pick from the stored rows' ids prints such a step as `step` alone.

Left out beside decision 8's list (time beyond an `expire` action, events beyond the one pick at registration,
scopes, payloads, the destination's unavailable answer, a second task, wait, action or kill, a restart and
overflow): the finish's own test of unsent operations, a guard of `commit_step` that issue 58 changes; a finish
with an open wait, which `commit_step` admits and a later settlement then settles; a request again on an
`Intended` row, where `request_effect` replaces the payload and puts the task and the operation again; a step of
`commit_step` with `StepEnd::Continue`, which puts the task unchanged under its version; and a renewal of a lease
that has not expired, which the sheet of `model-i6` leaves out. In the model's projection the last three would
only raise a version, so they would add version conflicts that apply nothing: a bare `Continue` step puts the
task unchanged, a request again puts the `Intended` row and the task again, and a live renewal keeps an expiry
flag that is already clear. What the projection drops of them stands outside the check: the payload a request
again replaces, the waits, intents and event marks a `Continue` step carries, and the deadline a renewal moves.
Renewal is a verb of the tasks specification that the base does not hold yet.
