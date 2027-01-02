// Tod's kernel verbs on one task, one wait and one operation, across two workers, a kill and a takeover.
//
// The model follows three core files: the edge functions of crates/tod-core/src/machines.rs (opEdge,
// waitEdge and taskEdge), the operation id of crates/tod-core/src/records/operation.rs (opId and
// destinationKey, which leave the worker out), and the fencing token of crates/tod-core/src/records/values.rs
// (the token and its successor, which a grant or a cancel stores; fencePasses is the record store's equality
// test of a presented token with the stored one). Each action follows one step of a kernel verb of the task,
// lease and ledger modules of the kernel crate, a read or a commit, or one event of its environment (expire,
// kill, send); renew follows the tasks specification's renew, which the kernel does not hold yet. The record
// store's commit check decides the versions and the fence. The fixed lines come word for word from rows
// model-i2, model-i3 and model-i6 of the enrollment's statement ledger and its statement sheets; the actions,
// the start state, the step and the witnesses are written around them, and the decision file records each
// choice.
//
// Assumption: a commit tests its guards and applies its puts as one step. Outside claim and settle, which
// read and then commit, a verb's read and its commit are one step too.
module tod_kernel {

// Row model-i2: the shared state, the fence, the operation id and the destination's key, the operation's
// edges, the outcome's targets, invariant 2 and its ghost observations.
pure val WORKERS = Set("w1", "w2")
pure val LOGICAL_ACTION = "effect"
pure val MAX_TOKEN = 3
type OpId = { act: str, salt: str }
type OpRow = { state: str, version: int }
type TaskRow = { state: str, holder: str, token: int, expired: bool, ver: int }
type PendingRead = { phase: str, taskV: int, waitV: int, baseToken: int, src: str, pick: str, wake: bool }
type Worker = { alive: bool, held: int, flight: str, id: OpId, admitted: int, p: PendingRead }
type History = { admits: Set[str], uncertain: Set[str], first: str, appliedTwice: bool, fenced: Set[(int, int)], grants: Set[(int, int)], killedHolder: int, refused: bool, resettled: bool, late: bool }
pure val initialHistory: History = { admits: Set(), uncertain: Set(), first: "Open", appliedTwice: false, fenced: Set(), grants: Set(), killedHolder: 0, refused: false, resettled: false, late: false }
var task: TaskRow
var wait: str
var waitV: int
var ops: OpId -> OpRow
var writes: Set[OpId]
var wk: str -> Worker
var hist: History
var verdict: str
def me(w: str): Worker = wk.get(w)
def fencePasses(w: str): bool = me(w).held == task.token
def leased(w: str): bool = me(w).alive and me(w).held > 0
def oneVerb(w: str): bool = me(w).flight == "idle" and me(w).p.phase == "idle"
pure def opId(act: str, worker: str): OpId = { act: act, salt: "" }
pure def destinationKey(i: OpId, worker: str): OpId = i
pure def opEdge(src: str, dst: str): bool = or {
  src == "Intended" and dst == "Dispatched",
  src == "Dispatched" and Set("Confirmed", "Failed", "Unknown").contains(dst),
  src == "Unknown" and Set("Confirmed", "Failed").contains(dst),
}
pure def markSource(s: str): bool = Set("Intended", "Dispatched").contains(s)
pure def refusedTarget(firstVersion: int, storedVersion: int): str = if (firstVersion == storedVersion) "Failed" else "Unknown"
pure val uncertainDeliveryTarget = "Unknown"
val oneRow = ops.keys().filter(i => i.act == LOGICAL_ACTION).size() <= 1
val oneWrite = writes.filter(i => i.act == LOGICAL_ACTION).size() <= 1
val noMarkFromUnknown = not(hist.admits.contains("Unknown"))
val unknownIfUnestablished = hist.uncertain.subseteq(Set("Unknown"))
val noFalseFailure = ops.keys().forall(i => ops.get(i).state == "Failed" implies not(writes.contains(i)))
val i2 = and { oneRow, oneWrite, noMarkFromUnknown, unknownIfUnestablished, noFalseFailure }
def markObserved(oldState: str): Set[str] = hist.admits.union(Set(oldState))
def outcomeObserved(w: str, pre: OpRow, post: str): Set[str] =
  if (Set("Dispatched", "Unknown").contains(pre.state) and
      (Set("lost", "dropped").contains(me(w).flight) or
       (me(w).flight == "refused" and me(w).admitted != pre.version)))
    hist.uncertain.union(Set(post)) else hist.uncertain
def receiptObserved(pre: str, post: str): bool = hist.late or
  (task.state == "Cancelled" and Set("Unknown", "Dispatched").contains(pre) and post == "Confirmed")

// Row model-i3: the wait edge, the settlement read and commit, invariant 3 and its ghost observations.
pure def waitEdge(src: str, dst: str): bool = src == "Open" and Set("Completed", "TimedOut", "Cancelled").contains(dst)
pure val idleRead = { phase: "idle", taskV: 0, waitV: 0, baseToken: 0, src: "", pick: "", wake: false }
def canReadSettle(w: str, pick: str): bool = me(w).alive and me(w).p.phase == "idle" and wait != "Absent" and Set("Completed", "TimedOut").contains(pick)
def settleEligible(pick: str): bool = waitEdge(wait, pick)
def readSettle(pick: str): PendingRead = { phase: "settle", taskV: task.ver, waitV: waitV, baseToken: 0, src: wait, pick: pick, wake: task.state == "Waiting" }
def settleWaitVersionOK(w: str): bool = me(w).p.waitV == waitV
def settleCommitOK(w: str): bool = me(w).p.phase == "settle" and me(w).alive and settleWaitVersionOK(w) and me(w).p.taskV == task.ver
def settleReadSlot(pick: str): PendingRead = if (settleEligible(pick)) readSettle(pick) else idleRead
def settlePutState(w: str): str = me(w).p.pick
def waitAfterSettleCommit(w: str): str = if (settleCommitOK(w)) settlePutState(w) else wait
def versionAfterSettleCommit(w: str): int = if (settleCommitOK(w)) waitV + 1 else waitV
def taskAfterSettleCommit(w: str): TaskRow = if (settleCommitOK(w) and me(w).p.wake) { state: "Pending", holder: task.holder, token: task.token, expired: task.expired, ver: newTaskVersion } else task
def firstObserved(dst: str): str = if (hist.first == "Open") dst else hist.first
val twiceObserved = hist.appliedTwice or hist.first != "Open"
def settleRefusalObserved(pick: str): bool = hist.resettled or (wait != "Absent" and not(waitEdge(wait, pick)))
val firstStands = if (hist.first == "Open") Set("Absent", "Open").contains(wait) else wait == hist.first
val i3 = firstStands and not(hist.appliedTwice)

// Row model-i6: the task edge, the version tags, the claim read and commit, invariant 6 and its ghost
// observations. A task's version is an equality tag, as the store's commit check reads it: a put takes the lowest
// of four tags that neither the task nor a pending read holds, and four suffice since the task and the two
// workers' pending reads hold at most three. Wait and operation versions are counters.
pure def taskEdge(src: str, dst: str, opened: bool): bool = or {
  src == "Pending" and Set("Running", "Cancelled").contains(dst),
  src == "Running" and (Set("Running", "Cancelled").contains(dst) or (dst == "Waiting" and opened) or (dst == "Done" and not(opened))),
  src == "Waiting" and Set("Running", "Pending", "Cancelled").contains(dst),
}
val occupiedVersions = Set(task.ver, me("w1").p.taskV, me("w2").p.taskV)
val newTaskVersion = if (not(occupiedVersions.contains(1))) 1 else if (not(occupiedVersions.contains(2))) 2 else if (not(occupiedVersions.contains(3))) 3 else 4
def canReadClaim(w: str): bool = and { me(w).alive, me(w).p.phase == "idle", task.token < MAX_TOKEN, taskEdge(task.state, "Running", false), task.holder == "" or task.holder == w or task.expired }
val readClaim = { phase: "claim", taskV: task.ver, waitV: 0, baseToken: task.token, src: task.state, pick: "Running", wake: false }
def claimVersionOK(w: str): bool = me(w).p.taskV == task.ver
def claimCommitOK(w: str): bool = me(w).p.phase == "claim" and me(w).alive and claimVersionOK(w)
def grantToken(w: str): int = me(w).p.baseToken + 1
pure def tokenDelivered(n: int): int = n
def taskAfterClaimCommit(w: str): TaskRow = if (claimCommitOK(w)) { state: "Running", holder: w, token: grantToken(w), expired: false, ver: newTaskVersion } else task
def heldAfterClaimCommit(w: str): int = if (claimCommitOK(w)) tokenDelivered(taskAfterClaimCommit(w).token) else me(w).held
val distinctGrants = WORKERS.forall(a => WORKERS.forall(b => (a != b and me(a).held > 0) implies me(a).held != me(b).held))
val grantsRise = hist.grants.forall(pair => pair._2 > pair._1)
val fencedPuts = hist.fenced.forall(pair => pair._1 == pair._2)
val i6 = and { distinctGrants, grantsRise, fencedPuts }
def grantObserved(actualNew: int): Set[(int, int)] = hist.grants.union(Set((task.token, actualNew)))
def fenceObserved(w: str): Set[(int, int)] = hist.fenced.union(Set((me(w).held, task.token)))
def killedObserved(w: str): int = if (task.holder == w and me(w).held == task.token) me(w).held else 0
def staleRefusalObserved(w: str): bool = hist.refused or (me(w).held > 0 and me(w).held != task.token)

// The start state: a Pending task with no holder at token 0 and version 1, no wait, no operation and no held
// write; both workers alive, holding no lease, with an idle flight and an idle read.
pure def startWorker(w: str): Worker = { alive: true, held: 0, flight: "idle", id: opId(LOGICAL_ACTION, w), admitted: 0, p: idleRead }
action init = all {
  task' = { state: "Pending", holder: "", token: 0, expired: false, ver: 1 },
  wait' = "Absent", waitV' = 0, ops' = Map(), writes' = Set(),
  wk' = WORKERS.mapBy(w => startWorker(w)), hist' = initialHistory, verdict' = "Init",
}

// The operation row a worker's id names. It is read where the row exists: behind a test of its key, or behind a
// flight other than idle, which only mark starts on an existing row; no action removes a row.
def rowOf(w: str): OpRow = ops.get(me(w).id)

// claim, its read: the task edge into Running, the holder's expiry and the token read, saved in the
// worker's pending read. It puts nothing.
action claimRead(w: str): bool = all {
  oneVerb(w), canReadClaim(w),
  wk' = wk.set(w, { ...me(w), p: readClaim }), verdict' = "Ok",
  task' = task, wait' = wait, waitV' = waitV, ops' = ops, writes' = writes, hist' = hist,
}

// claim, its commit under the version read: the grant of the saved token's successor, or a version
// conflict that applies nothing (the retry loop of the kernel's attempt).
action claimCommit(w: str): bool = all {
  me(w).p.phase == "claim",
  task' = taskAfterClaimCommit(w),
  wk' = wk.set(w, { ...me(w), held: heldAfterClaimCommit(w), p: idleRead }),
  hist' = if (claimCommitOK(w)) { ...hist, grants: grantObserved(taskAfterClaimCommit(w).token) } else hist,
  verdict' = if (claimCommitOK(w)) "Ok" else "ClaimConflict",
  wait' = wait, waitV' = waitV, ops' = ops, writes' = writes,
}

// The store's clock passes the holder's expiry: no put, so the task's version stands.
action expire: bool = all {
  task.holder != "", not(task.expired),
  task' = { ...task, expired: true }, verdict' = "Ok",
  wait' = wait, waitV' = waitV, ops' = ops, writes' = writes, wk' = wk, hist' = hist,
}

// A crash at a commit boundary: the worker stops for good and loses its read and its flight; the store
// keeps what it committed.
action kill(w: str): bool = all {
  WORKERS.forall(v => me(v).alive),
  wk' = wk.set(w, { ...me(w), alive: false, flight: "idle", admitted: 0, p: idleRead }),
  hist' = { ...hist, killedHolder: killedObserved(w) }, verdict' = "Ok",
  task' = task, wait' = wait, waitV' = waitV, ops' = ops, writes' = writes,
}

// renew of the tasks specification's decision 4: a fenced put of a Running task whose lease expired; it
// clears the expiry and keeps the token.
action renew(w: str): bool = all {
  oneVerb(w), leased(w), fencePasses(w), task.state == "Running", task.expired,
  task' = { ...task, expired: false, ver: newTaskVersion },
  hist' = { ...hist, fenced: fenceObserved(w) }, verdict' = "Ok",
  wait' = wait, waitV' = waitV, ops' = ops, writes' = writes, wk' = wk,
}

// A passed holder's fenced verb: the store's fence refuses it and applies nothing, and the worker drops the
// token it can no longer use.
action staleCommit(w: str): bool = all {
  oneVerb(w), leased(w), not(fencePasses(w)),
  wk' = wk.set(w, { ...me(w), held: 0 }),
  hist' = { ...hist, refused: staleRefusalObserved(w) }, verdict' = "Fenced",
  task' = task, wait' = wait, waitV' = waitV, ops' = ops, writes' = writes,
}

// register_wait: a fenced commit that builds the wait Open, or Completed at once where plan_wait finds the
// completion pending (early). The task's version stands.
action registerWait(w: str, early: bool): bool = all {
  oneVerb(w), leased(w), fencePasses(w), task.state == "Running", wait == "Absent",
  early implies waitEdge("Open", "Completed"),
  wait' = if (early) "Completed" else "Open", waitV' = 1,
  hist' = if (early) { ...hist, fenced: fenceObserved(w), first: firstObserved("Completed"), appliedTwice: twiceObserved }
    else { ...hist, fenced: fenceObserved(w) },
  verdict' = "Ok",
  task' = task, ops' = ops, writes' = writes, wk' = wk,
}

// commit_step with StepEnd::Park: a fenced put into Waiting with the open wait the task holds.
action park(w: str): bool = all {
  oneVerb(w), leased(w), fencePasses(w), task.state == "Running", taskEdge("Running", "Waiting", wait == "Open"),
  task' = { ...task, state: "Waiting", ver: newTaskVersion },
  hist' = { ...hist, fenced: fenceObserved(w) }, verdict' = "Ok",
  wait' = wait, waitV' = waitV, ops' = ops, writes' = writes, wk' = wk,
}

// commit_step with StepEnd::Finish: a fenced put into Done, enabled with no open wait.
action finish(w: str): bool = all {
  oneVerb(w), leased(w), fencePasses(w), task.state == "Running", wait != "Open", taskEdge("Running", "Done", false),
  task' = { ...task, state: "Done", ver: newTaskVersion },
  hist' = { ...hist, fenced: fenceObserved(w) }, verdict' = "Ok",
  wait' = wait, waitV' = waitV, ops' = ops, writes' = writes, wk' = wk,
}

// settle_wait, its read: the wait edge from the stored state to the pick, saved with the wait's and the
// task's versions and the wake decision. A refused edge leaves the store and the read slot as they stand.
action settleRead(w: str, pick: str): bool = all {
  oneVerb(w), canReadSettle(w, pick),
  wk' = wk.set(w, { ...me(w), p: settleReadSlot(pick) }),
  hist' = if (settleEligible(pick)) hist else { ...hist, resettled: settleRefusalObserved(pick) },
  verdict' = if (settleEligible(pick)) "Ok" else "Refused",
  task' = task, wait' = wait, waitV' = waitV, ops' = ops, writes' = writes,
}

// settle_wait, its commit of both rows under the versions read: the saved pick, and a waiting task woken
// to Pending; or a version conflict that applies nothing.
action settleCommit(w: str): bool = all {
  me(w).p.phase == "settle",
  wait' = waitAfterSettleCommit(w), waitV' = versionAfterSettleCommit(w), task' = taskAfterSettleCommit(w),
  wk' = wk.set(w, { ...me(w), p: idleRead }),
  hist' = if (settleCommitOK(w)) { ...hist, first: firstObserved(settlePutState(w)), appliedTwice: twiceObserved } else hist,
  verdict' = if (settleCommitOK(w)) "Ok" else "SettleConflict",
  ops' = ops, writes' = writes,
}

// cancel_task, its first commit: the task edge into Cancelled and the token's successor, with no grant; the
// holder and the expiry stand.
action cancelTask: bool = all {
  taskEdge(task.state, "Cancelled", false), task.token < MAX_TOKEN,
  task' = { ...task, state: "Cancelled", token: task.token + 1, ver: newTaskVersion }, verdict' = "Ok",
  wait' = wait, waitV' = waitV, ops' = ops, writes' = writes, wk' = wk, hist' = hist,
}

// cancel_open_waits, the second commit of cancel_task: the open wait of a cancelled task settles Cancelled.
action cancelWaits: bool = all {
  task.state == "Cancelled", waitEdge(wait, "Cancelled"),
  wait' = "Cancelled", waitV' = waitV + 1,
  hist' = { ...hist, first: firstObserved("Cancelled"), appliedTwice: twiceObserved }, verdict' = "Ok",
  task' = task, ops' = ops, writes' = writes, wk' = wk,
}

// request_effect: a fenced commit that puts the task unchanged and the operation Intended at version 1,
// where no row stands under the action's id.
action requestEffect(w: str): bool = all {
  oneVerb(w), leased(w), fencePasses(w), task.state == "Running", not(ops.keys().contains(opId(LOGICAL_ACTION, w))),
  ops' = ops.put(opId(LOGICAL_ACTION, w), { state: "Intended", version: 1 }),
  task' = { ...task, ver: newTaskVersion },
  hist' = { ...hist, fenced: fenceObserved(w) }, verdict' = "Ok",
  wait' = wait, waitV' = waitV, writes' = writes, wk' = wk,
}

// dispatch, the private mark: a fenced commit that admits one send. The row's state picks the path: a first
// send from Intended takes the edge into Dispatched and saves the version it gives; a send again needs an empty
// lookup, keeps the state and saves no version. Both raise the row's version.
pure def raisedRow(r: OpRow, s: str): OpRow = { state: s, version: r.version + 1 }
def firstMark(w: str): bool = rowOf(w).state == "Intended"
def markedRow(w: str): OpRow = raisedRow(rowOf(w), if (firstMark(w)) "Dispatched" else rowOf(w).state)
def admittedAfterMark(w: str): int = if (firstMark(w)) markedRow(w).version else 0
action mark(w: str): bool = all {
  oneVerb(w), leased(w), fencePasses(w), task.state != "Cancelled",
  ops.keys().contains(me(w).id), markSource(rowOf(w).state),
  if (firstMark(w)) opEdge(rowOf(w).state, "Dispatched") else not(writes.contains(destinationKey(me(w).id, w))),
  ops' = ops.set(me(w).id, markedRow(w)),
  wk' = wk.set(w, { ...me(w), flight: "marked", admitted: admittedAfterMark(w) }),
  hist' = { ...hist, admits: markObserved(rowOf(w).state), fenced: fenceObserved(w) }, verdict' = "Ok",
  task' = task, wait' = wait, waitV' = waitV, writes' = writes,
}

// dispatch, the deliver call: the marked send lands (delivered), lands with its answer lost (lost), never
// arrives (dropped), or is refused by a destination that holds no write under its key (refused).
pure val ANSWERS = Set("delivered", "lost", "dropped", "refused")
action send(w: str, got: str): bool = all {
  me(w).alive, me(w).flight == "marked", ANSWERS.contains(got),
  got == "refused" implies not(writes.contains(destinationKey(me(w).id, w))),
  writes' = if (Set("delivered", "lost").contains(got)) writes.union(Set(destinationKey(me(w).id, w))) else writes,
  wk' = wk.set(w, { ...me(w), flight: got }), verdict' = "Ok",
  task' = task, wait' = wait, waitV' = waitV, ops' = ops, hist' = hist,
}

// dispatch, the private store_outcome with the target delivery_outcome reads from the flight: an unfenced
// put under the row's version where the operation's edge accepts the move, else the stored state stands.
// The uncertainty history reads the resulting row, including the unchanged row on a refused edge.
def flightTarget(w: str): str =
  if (me(w).flight == "delivered") "Confirmed"
  else if (me(w).flight == "refused") refusedTarget(me(w).admitted, rowOf(w).version)
  else uncertainDeliveryTarget
def outcomeApplies(w: str): bool = opEdge(rowOf(w).state, flightTarget(w))
action outcome(w: str): bool = all {
  me(w).alive, ANSWERS.contains(me(w).flight),
  {
    val applies = outcomeApplies(w)
    val nextOps = if (applies) ops.set(me(w).id, raisedRow(rowOf(w), flightTarget(w))) else ops
    all {
      ops' = nextOps,
      hist' = { ...hist, uncertain: outcomeObserved(w, rowOf(w), nextOps.get(me(w).id).state) },
      verdict' = if (applies) "Ok" else "Refused",
    }
  },
  wk' = wk.set(w, { ...me(w), flight: "idle", admitted: 0 }),
  task' = task, wait' = wait, waitV' = waitV, writes' = writes,
}

// reconcile and record_receipt: a lookup that finds the held write, or its receipt, confirms a Dispatched or
// Unknown row under its version with no fence; the pick is the row's id. The source states are the sheet's,
// and the edge test is the rule of decision 8 of the first formal enrollment's specification that an edge
// guards every move. The receipt's history reads the resulting row, as the outcome's does.
def confirmable(i: OpId): bool = and {
  ops.keys().contains(i), Set("Dispatched", "Unknown").contains(ops.get(i).state), writes.contains(i),
  opEdge(ops.get(i).state, "Confirmed"),
}
action reconcile(i: OpId): bool = all {
  confirmable(i),
  ops' = ops.set(i, raisedRow(ops.get(i), "Confirmed")), verdict' = "Ok",
  task' = task, wait' = wait, waitV' = waitV, writes' = writes, wk' = wk, hist' = hist,
}
action recordReceipt(i: OpId): bool = all {
  confirmable(i),
  {
    val nextOps = ops.set(i, raisedRow(ops.get(i), "Confirmed"))
    all { ops' = nextOps, hist' = { ...hist, late: receiptObserved(ops.get(i).state, nextOps.get(i).state) } }
  },
  verdict' = "Ok",
  task' = task, wait' = wait, waitV' = waitV, writes' = writes, wk' = wk,
}

// The step: nineteen direct alternatives, each with its own picks. w is a worker, early the pending
// completion at registration, pick a settlement's target, got a send's answer, i an operation row's id,
// drawn from the ids the two workers derive. That set reads no state, so TLC's trace names the action and its
// pick at every step.
pure val actionIds = WORKERS.map(v => opId(LOGICAL_ACTION, v))
action step = any {
  nondet w = WORKERS.oneOf() claimRead(w),
  nondet w = WORKERS.oneOf() claimCommit(w),
  expire,
  nondet w = WORKERS.oneOf() kill(w),
  nondet w = WORKERS.oneOf() renew(w),
  nondet w = WORKERS.oneOf() staleCommit(w),
  nondet w = WORKERS.oneOf() nondet early = Set(false, true).oneOf() registerWait(w, early),
  nondet w = WORKERS.oneOf() park(w),
  nondet w = WORKERS.oneOf() finish(w),
  nondet w = WORKERS.oneOf() nondet pick = Set("Completed", "TimedOut").oneOf() settleRead(w, pick),
  nondet w = WORKERS.oneOf() settleCommit(w),
  cancelTask,
  cancelWaits,
  nondet w = WORKERS.oneOf() requestEffect(w),
  nondet w = WORKERS.oneOf() mark(w),
  nondet w = WORKERS.oneOf() nondet got = ANSWERS.oneOf() send(w, got),
  nondet w = WORKERS.oneOf() outcome(w),
  nondet i = actionIds.oneOf() reconcile(i),
  nondet i = actionIds.oneOf() recordReceipt(i),
}

// Witnesses of the three sheets. Each is false at the start; the checker shows each but wOneRow and
// wOneRowStrict on its negation, and the directed runs of module main show the takeover behind oneRow, the
// settle race, the takeover after a kill and a superseded refusal's outcome.
// model-i2: an Unknown row; a send again after a lookup that misses, beside the first send still in flight; a
// receipt after a cancel; a first
// refusal on its own version; a refusal of a superseded mark before the other delivery lands; a live idle
// holder before an Unknown row with an empty lookup; the takeover behind oneRow.
val wUnknownStored = ops.keys().exists(i => ops.get(i).state == "Unknown")
val wRetryMark = hist.admits.contains("Dispatched") and WORKERS.exists(a => WORKERS.exists(b => me(a).flight == "marked" and me(a).admitted > 0 and me(b).flight == "marked" and me(b).admitted == 0))
val wLateReceipt = hist.late
val wFirstRefusal = ops.keys().exists(i => ops.get(i).state == "Failed") and writes == Set()
val wSupersededRefusal = writes == Set() and WORKERS.exists(w => me(w).flight == "refused" and me(w).admitted > 0 and me(w).admitted != rowOf(w).version)
val wMarkableUnknown = WORKERS.exists(w => leased(w) and oneVerb(w) and fencePasses(w) and task.state != "Cancelled" and ops.keys().contains(me(w).id) and ops.get(me(w).id).state == "Unknown" and not(writes.contains(destinationKey(me(w).id,w))))
val wOneRow = task.holder == "w2" and leased("w2") and oneVerb("w2") and fencePasses("w2") and ops.keys() == Set(opId(LOGICAL_ACTION,"w2"))
val wOneRowStrict = wOneRow and me("w1").held == 1 and hist.grants == Set((0, 1), (1, 2)) and hist.fenced == Set((1, 1))
// model-i3: each first settlement standing; a read again after a settlement, refused; the settle race.
val wFirstCompleted = hist.first == "Completed" and wait == "Completed"
val wFirstTimedOut = hist.first == "TimedOut" and wait == "TimedOut"
val wFirstCancelled = hist.first == "Cancelled" and wait == "Cancelled"
val wResettled = hist.resettled
val wSettleRace = verdict == "SettleConflict" and waitV == 2 and hist.first == wait and wait != "Cancelled" and task.state == "Running" and task.token == 1 and not(task.expired) and ops.keys() == Set()
// model-i6: a takeover after the holder's kill; a stale holder refused; an applied fenced put; the claim
// race; a second grant to the same worker. In wStaleRefused the refused holder is passed by a takeover. In
// wRegrant no holder was refused, so a worker holds a nonzero token only after its own grant (kill keeps the
// token and only staleCommit drops one): the other worker's zero shows one worker took both grants.
val wTakeoverAfterKill = hist.killedHolder > 0 and WORKERS.exists(w => me(w).alive and task.holder == w and me(w).held == task.token and me(w).held > hist.killedHolder)
val wStaleRefused = hist.refused and task.state == "Running" and hist.grants == Set((0, 1), (1, 2))
val wFencedPut = hist.fenced.exists(pair => pair._1 > 0 and pair._1 == pair._2)
val wClaimRace = verdict == "ClaimConflict" and task.state == "Running" and task.token == 1 and not(task.expired) and hist.grants == Set((0, 1)) and hist.fenced == Set() and WORKERS.forall(w => me(w).alive and me(w).p.phase == "idle") and WORKERS.exists(w => me(w).held == 0)
val wRegrant = not(hist.refused) and hist.grants == Set((0, 1), (1, 2)) and WORKERS.exists(w => task.holder == w and me(w).held == 2 and WORKERS.forall(v => v == w or me(v).held == 0))
// The four actions whose loss from step leaves every invariant and every directed run as it was: each
// witness's state is reached through its action alone. wRenewed: a fenced put logged on a Running task with no
// wait and no operation: registerWait leaves a wait for good, requestEffect and mark an operation row, finish
// the end state Done, and park needs an open wait. wParked and wFinished: the one action into Waiting and into
// Done. wReconciled: a confirmation after the holder's stale commit, which follows a cancel since the holder
// still holds the task, with no late receipt logged; no other step with the verdict Ok ends in this state, since
// each conjunct shuts out one (expire, kill, the other worker's send, a receipt after the cancel).
val wRenewed = task.state == "Running" and wait == "Absent" and ops.keys() == Set() and hist.fenced != Set()
val wParked = task.state == "Waiting"
val wFinished = task.state == "Done"
val wReconciled = and {
  verdict == "Ok", task.state == "Cancelled", not(task.expired), wait == "Absent", not(hist.late),
  ops.keys().exists(i => ops.get(i).state == "Confirmed"), WORKERS.forall(v => me(v).alive),
  WORKERS.exists(a => WORKERS.exists(b => task.holder == a and me(a).held == 0 and me(a).flight == "idle" and me(b).flight == "marked")),
}

}

// The checked instance and the directed runs. `quint test` selects the runs whose names end in Test.
module main {
import tod_kernel.*

// The one row id both workers derive, and the stored state a run ends at, read whole: the task row, the wait
// and its version, the operation rows and the held writes.
pure val ROW = opId(LOGICAL_ACTION, "w1")
def stores(t: TaskRow, w: str, v: int, o: OpId -> OpRow, h: Set[OpId]): bool = and {
  task == t, wait == w, waitV == v, ops == o, writes == h,
}

// Directed run 1, the takeover behind oneRow: w1 claims and requests the effect, the lease expires, w2 claims.
// w1's next fenced verb is then refused and changes no row, and w2's first mark logs its fence and its admission.
run takeoverKeepsOneRowTest = init
  .then(claimRead("w1")).then(claimCommit("w1")).then(requestEffect("w1"))
  .then(expire)
  .then(claimRead("w2")).then(claimCommit("w2"))
  .expect(wOneRowStrict)
  .then(staleCommit("w1"))
  .expect(verdict == "Fenced" and hist.refused and me("w1").held == 0)
  .expect(stores({ state: "Running", holder: "w2", token: 2, expired: false, ver: 2 }, "Absent", 0, Map(ROW -> { state: "Intended", version: 1 }), Set()))
  .then(mark("w2"))
  .expect(hist.fenced == Set((1, 1), (2, 2)) and hist.admits == Set("Intended"))
  .expect(stores({ state: "Running", holder: "w2", token: 2, expired: false, ver: 2 }, "Absent", 0, Map(ROW -> { state: "Dispatched", version: 2 }), Set()))

// Directed run 2, the settle race: both workers read the Open wait at one version with different picks, w1
// commits its pick and w2's commit ends in a version conflict that changes neither row. The checker's trace
// for wSettleRace reads one pick for both workers in some of its runs, so this run shows the sheet's schedule.
run settleRaceTest = init
  .then(claimRead("w1")).then(claimCommit("w1")).then(registerWait("w1", false))
  .then(settleRead("w1", "Completed")).then(settleRead("w2", "TimedOut"))
  .expect(me("w1").p.pick == "Completed" and me("w2").p.pick == "TimedOut" and hist.fenced == Set((1, 1)))
  .expect(me("w1").p.waitV == 1 and me("w2").p.waitV == 1 and me("w1").p.taskV == me("w2").p.taskV)
  .then(settleCommit("w1"))
  .expect(verdict == "Ok" and wFirstCompleted)
  .expect(stores({ state: "Running", holder: "w1", token: 1, expired: false, ver: 2 }, "Completed", 2, Map(), Set()))
  .then(settleCommit("w2"))
  .expect(wSettleRace and wFirstCompleted and not(hist.appliedTwice))
  .expect(stores({ state: "Running", holder: "w1", token: 1, expired: false, ver: 2 }, "Completed", 2, Map(), Set()))

// Directed run 3, the claim race, is not written: the checker's trace for wClaimRace is the two readers'
// schedule.

// Directed run 4, the settle race with one pick: both readers read the Open wait at one version, w1 commits
// and w2's commit conflicts, so the wait takes one settlement; w2's read again is refused, twice.
run settleRaceEqualPicksTest = init
  .then(claimRead("w1")).then(claimCommit("w1")).then(registerWait("w1", false))
  .then(settleRead("w1", "Completed")).then(settleRead("w2", "Completed"))
  .then(settleCommit("w1"))
  .expect(verdict == "Ok" and wFirstCompleted)
  .expect(stores({ state: "Running", holder: "w1", token: 1, expired: false, ver: 2 }, "Completed", 2, Map(), Set()))
  .then(settleCommit("w2"))
  .expect(verdict == "SettleConflict" and wFirstCompleted and not(hist.appliedTwice))
  .expect(stores({ state: "Running", holder: "w1", token: 1, expired: false, ver: 2 }, "Completed", 2, Map(), Set()))
  .then(settleRead("w2", "TimedOut"))
  .expect(verdict == "Refused" and wResettled and wFirstCompleted and me("w2").p == idleRead)
  .expect(stores({ state: "Running", holder: "w1", token: 1, expired: false, ver: 2 }, "Completed", 2, Map(), Set()))
  .then(settleRead("w2", "TimedOut"))
  .expect(verdict == "Refused" and wResettled and wFirstCompleted and me("w2").p == idleRead)
  .expect(stores({ state: "Running", holder: "w1", token: 1, expired: false, ver: 2 }, "Completed", 2, Map(), Set()))

// A dropped first send with the other worker dead: the outcome stores Unknown, and the uncertainty history
// holds the stored row's state.
run droppedOutcomeObservationTest = sending.then(kill("w2")).then(send("w1", "dropped")).then(outcome("w1"))
  .expect(hist.uncertain == Set(rowOf("w1").state) and unknownIfUnestablished)
  .expect(stores({ state: "Running", holder: "w1", token: 1, expired: false, ver: 1 }, "Absent", 0, Map(ROW -> { state: "Unknown", version: 3 }), Set()))

// The superseded refusal's outcome: w1's first send is refused after w2's send again raised the row's version,
// and w1's outcome stores Unknown before w2's delivery lands. It continues the checker's trace for
// wSupersededRefusal by the outcome, which that witness's state leaves next.
run supersededRefusalTest = init
  .then(claimRead("w1")).then(claimCommit("w1")).then(expire).then(requestEffect("w1"))
  .then(claimRead("w2")).then(mark("w1")).then(claimCommit("w2")).then(mark("w2")).then(send("w1", "refused"))
  .then(outcome("w1"))
  .expect(me("w2").flight == "marked" and hist.uncertain == Set("Unknown"))
  .expect(stores({ state: "Running", holder: "w2", token: 2, expired: false, ver: 2 }, "Absent", 0, Map(ROW -> { state: "Unknown", version: 4 }), Set()))

// The same refusal with w2's delivery landing before w1's outcome: the row is Unknown beside the held write.
run supersededRefusalAfterDeliveryTest = init
  .then(claimRead("w1")).then(claimCommit("w1")).then(expire).then(requestEffect("w1"))
  .then(claimRead("w2")).then(mark("w1")).then(claimCommit("w2")).then(mark("w2")).then(send("w1", "refused"))
  .then(send("w2", "delivered")).then(outcome("w1"))
  .expect(rowOf("w1") == { state: "Unknown", version: 4 })
  .expect(stores({ state: "Running", holder: "w2", token: 2, expired: false, ver: 2 }, "Absent", 0, Map(ROW -> { state: "Unknown", version: 4 }), Set(ROW)))

// A lost answer keeps the write and a dropped request keeps none, on one takeover schedule: after the lost
// answer w2's send again is disabled while the row is still Dispatched, and after the dropped request it is
// admitted. w2's delivery is then confirmed by reconcile, its own outcome is refused by the edge, and w2 finishes.
run lostKeepsWriteTest = init
  .then(claimRead("w1")).then(claimCommit("w1")).then(requestEffect("w1")).then(mark("w1")).then(send("w1", "lost"))
  .then(expire).then(claimRead("w2")).then(claimCommit("w2"))
  .expect(rowOf("w1") == { state: "Dispatched", version: 2 })
  .expect(stores({ state: "Running", holder: "w2", token: 2, expired: false, ver: 2 }, "Absent", 0, Map(ROW -> { state: "Dispatched", version: 2 }), Set(ROW)))
  .then(mark("w2").fail())
run droppedAdmitsRetryTest = init
  .then(claimRead("w1")).then(claimCommit("w1")).then(requestEffect("w1")).then(mark("w1")).then(send("w1", "dropped"))
  .then(expire).then(claimRead("w2")).then(claimCommit("w2")).then(mark("w2"))
  .expect(writes == Set() and rowOf("w2") == { state: "Dispatched", version: 3 })
  .expect(me("w2").flight == "marked" and me("w2").admitted == 0)
  .then(send("w2", "delivered")).then(reconcile(ROW))
  .expect(rowOf("w2") == { state: "Confirmed", version: 4 })
  .then(outcome("w2"))
  .expect(verdict == "Refused")
  .expect(rowOf("w2") == { state: "Confirmed", version: 4 })
  .expect(stores({ state: "Running", holder: "w2", token: 2, expired: false, ver: 2 }, "Absent", 0, Map(ROW -> { state: "Confirmed", version: 4 }), Set(ROW)))
  .then(finish("w2"))
  .expect(verdict == "Ok")
  .expect(stores({ state: "Done", holder: "w2", token: 2, expired: false, ver: 1 }, "Absent", 0, Map(ROW -> { state: "Confirmed", version: 4 }), Set(ROW)))

// The takeover after a kill in the sheet's order: w1 is killed holding its lease, before the expiry and
// before w2's claim read. w2's clean first send is then delivered and its outcome confirms the row.
run takeoverAfterKillTest = init
  .then(claimRead("w1")).then(claimCommit("w1")).then(kill("w1")).then(expire)
  .then(claimRead("w2")).then(claimCommit("w2"))
  .expect(wTakeoverAfterKill)
  .then(requestEffect("w2")).then(mark("w2")).then(send("w2", "delivered")).then(outcome("w2"))
  .expect(verdict == "Ok" and me("w2").admitted == 0)
  .expect(rowOf("w2") == { state: "Confirmed", version: 3 })
  .expect(stores({ state: "Running", holder: "w2", token: 2, expired: false, ver: 2 }, "Absent", 0, Map(ROW -> { state: "Confirmed", version: 3 }), Set(ROW)))

// Conflicts on the task's version alone: w1's renewal lands between w2's claim read and its commit, and w1's
// park between w2's settle read and its commit; w2's settle read again then wakes the parked task.
run taskVersionConflictsTest = init
  .then(claimRead("w1")).then(claimCommit("w1")).then(expire).then(claimRead("w2")).then(renew("w1")).then(claimCommit("w2"))
  .expect(verdict == "ClaimConflict" and me("w2").held == 0 and hist.fenced == Set((1, 1)))
  .expect(stores({ state: "Running", holder: "w1", token: 1, expired: false, ver: 1 }, "Absent", 0, Map(), Set()))
  .then(registerWait("w1", false)).then(settleRead("w2", "Completed")).then(park("w1")).then(settleCommit("w2"))
  .expect(verdict == "SettleConflict")
  .expect(stores({ state: "Waiting", holder: "w1", token: 1, expired: false, ver: 2 }, "Open", 1, Map(), Set()))
  .then(settleRead("w2", "Completed")).then(settleCommit("w2"))
  .expect(verdict == "Ok" and wFirstCompleted)
  .expect(stores({ state: "Pending", holder: "w1", token: 1, expired: false, ver: 1 }, "Completed", 2, Map(), Set()))

// A cancel raises the token, so the holder's next fenced verb is refused; a receipt after the cancel confirms
// the Unknown row and is observed as late. A receipt before the cancel logs no late receipt.
run cancelThenLateReceiptTest = init
  .then(claimRead("w1")).then(claimCommit("w1")).then(requestEffect("w1")).then(mark("w1")).then(send("w1", "lost"))
  .then(outcome("w1")).then(cancelTask).then(staleCommit("w1"))
  .expect(verdict == "Fenced" and task.token == 2 and task.state == "Cancelled" and rowOf("w1") == { state: "Unknown", version: 3 })
  .then(recordReceipt(ROW))
  .expect(wLateReceipt and verdict == "Ok")
  .expect(rowOf("w1") == { state: "Confirmed", version: 4 })
  .expect(stores({ state: "Cancelled", holder: "w1", token: 2, expired: false, ver: 2 }, "Absent", 0, Map(ROW -> { state: "Confirmed", version: 4 }), Set(ROW)))
run receiptBeforeCancelTest = sending.then(send("w1", "lost")).then(recordReceipt(ROW)).then(cancelTask)
  .expect(not(hist.late))
  .expect(stores({ state: "Cancelled", holder: "w1", token: 2, expired: false, ver: 2 }, "Absent", 0, Map(ROW -> { state: "Confirmed", version: 3 }), Set(ROW)))

// The start state read whole, and cancel_open_waits, which no other run commits: beside an operation row the
// open wait of the cancelled task settles Cancelled at its next version, and the task's row stands.
run startStateTest = init
  .expect(wk == Set("w1", "w2").mapBy(_ => {
    alive: true, held: 0, flight: "idle", id: { act: "effect", salt: "" }, admitted: 0,
    p: { phase: "idle", taskV: 0, waitV: 0, baseToken: 0, src: "", pick: "", wake: false } }))
  .expect(hist == { admits: Set(), uncertain: Set(), first: "Open", appliedTwice: false, fenced: Set(),
    grants: Set(), killedHolder: 0, refused: false, resettled: false, late: false })
  .expect(verdict == "Init")
  .expect(stores({ state: "Pending", holder: "", token: 0, expired: false, ver: 1 }, "Absent", 0, Map(), Set()))
run cancelSettlesOpenWaitTest = held.then(registerWait("w1", false)).then(requestEffect("w1")).then(cancelTask).then(cancelWaits)
  .expect(verdict == "Ok" and wFirstCancelled and not(hist.appliedTwice))
  .expect(stores({ state: "Cancelled", holder: "w1", token: 2, expired: false, ver: 2 }, "Cancelled", 2, Map(ROW -> { state: "Intended", version: 1 }), Set()))

// Steps the sheets disable, each tried where its other guards hold: `.fail()` ends a run, so each has its own,
// named by the step and the guard that stops it. The last two runs read the fence history at a token's first put.
run requestAtLookupHitTest = init.then(claimRead("w1")).then(claimCommit("w1")).then(requestEffect("w1")).then(expire).then(claimRead("w2")).then(claimCommit("w2"))
  .expect(wOneRowStrict)
  .then(requestEffect("w2").fail())
run claimCommitNeedsReadTest = init.then(claimRead("w1")).then(claimCommit("w1")).then(claimCommit("w2").fail())
run settleCommitNeedsReadTest = init.then(claimRead("w1")).then(claimCommit("w1")).then(registerWait("w1", false)).then(settleRead("w1", "Completed")).then(settleCommit("w1")).then(settleCommit("w2").fail())
run secondKillTest = init.then(kill("w1")).then(kill("w2").fail())
run confirmNeedsWriteTest = init.then(claimRead("w1")).then(claimCommit("w1")).then(requestEffect("w1")).then(mark("w1")).then(send("w1", "dropped")).then(reconcile(ROW).fail())
run refusalBesideWriteTest = init.then(claimRead("w1")).then(claimCommit("w1")).then(requestEffect("w1")).then(mark("w1")).then(expire).then(claimRead("w2")).then(claimCommit("w2")).then(mark("w2")).then(send("w1", "delivered")).then(send("w2", "refused").fail())
run earlyRegistrationAndFinishLogFenceTest = init.then(claimRead("w1")).then(claimCommit("w1")).then(registerWait("w1", true))
  .expect(wFirstCompleted and waitV == 1 and hist.fenced == Set((1, 1)))
  .then(expire).then(claimRead("w2")).then(claimCommit("w2")).then(finish("w2"))
  .expect(hist.fenced == Set((1, 1), (2, 2)))
  .expect(stores({ state: "Done", holder: "w2", token: 2, expired: false, ver: 2 }, "Completed", 1, Map(), Set()))
run parkLogsFenceTest = init.then(claimRead("w1")).then(claimCommit("w1")).then(registerWait("w1", false)).then(expire).then(claimRead("w2")).then(claimCommit("w2")).then(park("w2"))
  .expect(hist.fenced == Set((1, 1), (2, 2)))
  .expect(stores({ state: "Waiting", holder: "w2", token: 2, expired: false, ver: 2 }, "Open", 1, Map(), Set()))
// Thirty-three runs, all but two from two starts that `quint test` does not select (held: w1 holds token 1;
// sending: w1's first send is in flight), and those two from init. Twenty-one try a step that one guard more refuses, where the step's other guards
// hold: nine by the start bound while the worker's own send is in flight or its read is pending, five by a task
// that is not Running, and seven by a dead holder, six of them fenced puts whose token still passes the fence
// and a stale commit whose token a takeover passed.
run held = init.then(claimRead("w1")).then(claimCommit("w1"))
run sending = held.then(requestEffect("w1")).then(mark("w1"))
run claimReadWhileSendingTest = sending.then(claimRead("w1").fail())
run renewWhileSendingTest = sending.then(expire).then(renew("w1").fail())
run staleCommitWhileSendingTest = sending.then(expire).then(claimRead("w2")).then(claimCommit("w2")).then(staleCommit("w1").fail())
run registerWaitWhileSendingTest = sending.then(registerWait("w1", false).fail())
run parkWhileSendingTest = held.then(registerWait("w1", false)).then(requestEffect("w1")).then(mark("w1")).then(park("w1").fail())
run finishWhileSendingTest = sending.then(finish("w1").fail())
run settleReadWhileSendingTest = held.then(registerWait("w1", false)).then(requestEffect("w1")).then(mark("w1")).then(settleRead("w1", "Completed").fail())
run requestEffectWhileReadingTest = held.then(registerWait("w1", false)).then(settleRead("w1", "Completed")).then(requestEffect("w1").fail())
run markWhileReadingTest = held.then(requestEffect("w1")).then(registerWait("w1", false)).then(settleRead("w1", "Completed")).then(mark("w1").fail())
run renewOffRunningTest = held.then(registerWait("w1", false)).then(park("w1")).then(expire).then(renew("w1").fail())
run registerWaitOffRunningTest = held.then(finish("w1")).then(registerWait("w1", false).fail())
run parkOffRunningTest = held.then(registerWait("w1", false)).then(park("w1")).then(park("w1").fail())
run finishOffRunningTest = held.then(finish("w1")).then(finish("w1").fail())
run requestEffectOffRunningTest = held.then(finish("w1")).then(requestEffect("w1").fail())
run renewByDeadHolderTest = held.then(kill("w1")).then(expire).then(renew("w1").fail())
run registerWaitByDeadHolderTest = held.then(kill("w1")).then(registerWait("w1", false).fail())
run parkByDeadHolderTest = held.then(registerWait("w1", false)).then(kill("w1")).then(park("w1").fail())
run finishByDeadHolderTest = held.then(kill("w1")).then(finish("w1").fail())
run requestEffectByDeadHolderTest = held.then(kill("w1")).then(requestEffect("w1").fail())
run markByDeadHolderTest = held.then(requestEffect("w1")).then(kill("w1")).then(mark("w1").fail())
run staleCommitByDeadHolderTest = held.then(expire).then(claimRead("w2")).then(claimCommit("w2")).then(kill("w1")).then(staleCommit("w1").fail())
// Nine more refused steps, then three read-backs: what a kill clears and a finish's version raise.
run expireWithNoHolderTest = init.then(expire.fail())
run expireTwiceTest = held.then(expire).then(expire.fail())
run renewBeforeExpiryTest = held.then(renew("w1").fail())
run staleCommitByHolderTest = held.then(staleCommit("w1").fail())
run parkNeedsOpenWaitTest = held.then(park("w1").fail())
run finishBesideOpenWaitTest = held.then(registerWait("w1", false)).then(finish("w1").fail())
run cancelAfterDoneTest = held.then(finish("w1")).then(cancelTask.fail())
run cancelWaitsNeedsCancelTest = held.then(registerWait("w1", false)).then(cancelWaits.fail())
run claimReadUnderLiveLeaseTest = held.then(claimRead("w2").fail())
run killClearsFlightTest = sending.then(kill("w1"))
  .expect(me("w1") == { ...startWorker("w1"), alive: false, held: 1 })
  .expect(stores({ state: "Running", holder: "w1", token: 1, expired: false, ver: 1 }, "Absent", 0, Map(ROW -> { state: "Dispatched", version: 2 }), Set()))
run killClearsReadTest = init.then(claimRead("w1")).then(kill("w1"))
  .expect(me("w1") == { ...startWorker("w1"), alive: false })
run finishRaisesVersionTest = held.then(expire).then(claimRead("w2")).then(finish("w1")).then(claimCommit("w2"))
  .expect(verdict == "ClaimConflict" and me("w2").held == 0)
  .expect(stores({ state: "Done", holder: "w1", token: 1, expired: true, ver: 1 }, "Absent", 0, Map(), Set()))
}
