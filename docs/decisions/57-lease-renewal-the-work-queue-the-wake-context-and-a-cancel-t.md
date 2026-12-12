# Lease renewal, the work queue, the wake context and a cancel that reaches the task tree
Area: Tasks, ledger and gate

The kernel gains three verbs and widens a fourth. This entry extends "Fifteen verbs on one handle, split between
the run and the host" by three rows and "The verbs' types are plain values in `tod_core::verbs`" by three types:

| Module | Verb | Takes | Returns |
|---|---|---|---|
| `leases/` | `renew` | `&Lease` | `Lease` |
| `queue/` | `next_work` | `limit: PageLimit` | `Work` |
| `tasks/` (in `wake.rs`) | `wake_context` | `TaskId` | `WakeContext` |

| Type | Fields |
|---|---|
| `Work` | `claimable: Vec<TaskId>`, `due: Vec<DueWait>` |
| `DueWait` | `correlation_id: CorrelationId`, `offer: Settlement` |
| `WakeContext` | `task: Task`, `goal_versions: Vec<GoalVersion>`, `operations: Vec<Operation>`, `waits: Vec<Wait>`, `pending_events: Vec<EventId>` |

The three types stand beside `Lease`, with its derives, public fields, a `#[must_use] pub fn new` over every field
in field order, and no `#[non_exhaustive]`. `next_work` and `wake_context` are host verbs that take no lease and
commit nothing; `renew` takes the lease, and its commit carries the token. The provisional `WorkQueue` port stays
as it is and is wired to nothing: the first work queue is a kernel verb over the record store.

**The instant of expiry.** #1's decision 10 left open which side of the expiry a lease stands on. A lease is live
for another worker while the store's `now` is at or before the stored `lease_expires_at`, so another worker's
`claim` answers `LeaseHeld` at the expiry and is granted one millisecond past it, and `ClaimableFrom`, which holds
the expiry plus one millisecond, lists the task from that same instant. A worker's clock judges nothing.

**Renewal keeps the grant.** `renew(&lease)` reads the task, then the store's `now`, and commits one fenced put of
the task with the expiry at `now` plus `LEASE_TERM_MS`, under the version the call read; the transaction holds no
check on the task's key beside the put, since the store refuses a check on a key the transaction puts. The token
and the holder field stay as stored, also for a renewal through another worker's handle, so a call in flight
under the lease stays valid, and the call returns the lease with the same task and token and the new expiry. It
refuses in this order: an absent task `NotFound`; a `Cancelled` task `TaskCancelled`, whatever the token; an
unequal token `LeaseLost`, through the store's fence as every fenced verb has it; an equal token with no holder
`NotLeased`; a state other than `Running` `IllegalTransition`; an expiry at or past the largest time
`OutOfRange`. A refused renewal changes nothing. A renewal at an unchanged `now` still commits. A renewal sets the
expiry from a reading of the store's `now` taken after it read the task, and commits under that read's version;
the store's port has every reading of `now` that starts after a commit applied return at least every reading the
committing handle took before that commit, so a renewal never lowers an expiry that `claim` or `renew` wrote. The
verb takes no maximum with the stored expiry, so a row that another writer stored with a later expiry gets the
computed one. These two points qualify decision 4 of the specification, which says a renewal never lowers an
expiry and that a racing claim and renewal commit exactly one of the two: the first holds for expiries the kernel
wrote, and the second holds for each task version, as the next sentences state. A renewal succeeds past the expiry
while the token is current: the fence compares the token alone, and expiry by itself revokes nothing. A claim that
commits between a renewal's reads and its commit raises the token, so the renewal's commit fails the store's
fence, which the store judges before the put, and returns `LeaseLost`, unless a cancel committed after that claim
and the renewal's reread finds the task `Cancelled`. Only one put against one task version commits: where the
renewal commits first, another worker's claim retries and answers `LeaseHeld` while the renewed term is live and
may be granted once it passes, and the holder's own claim is eligible again on its retry under `claim`'s ordinary
rules. A cancel that commits between a renewal's reads and its commit also fails the renewal's fence; the
renewal then reads the task once more and answers `TaskCancelled` where it reads `Cancelled`, so a cancel wins the
answer as it wins the refusal order, and a failed reread keeps the first answer. `dispatch` keeps `LeaseLost` for
a token that was already stale at its task read, since the fence would have refused it at that instant. A
renewal moves the task's store version, so another verb under the same lease whose later check or commit still
guards the earlier version plans again from fresh reads, repeating its reads and any destination lookup, and can
end `Contended` after its attempts; a receipt that `dispatch`'s lookup found is recorded without a check of the
task version. The token the replanned verb holds stays valid. A run issues its verbs under one lease one at a
time, and `renew` alone may overlap another call under that lease, as the specification's decision 4 has it; the
host keeps that order, and the kernel does not enforce it. A renewal that raised the token, the alternative
weighed, would make every call in flight under the lease fail.

**A token-mismatch probe never applies.** Where a lease's token differs from the stored one, the fenced verbs
commit a probe to let the store's fence judge the lease. The probe now carries, after the fence, a check of the
task version that showed the mismatch, so a token that is still unequal answers `LeaseLost` from the fence, and a
token that a racing claim or cancel installed answers `Contended` with no commit applied; `renew` then reads the
task once more and answers `TaskCancelled` where it reads `Cancelled`. This amends the leases bullet of "The
reference kernel's verb bodies", which says such a verb commits the bare fence.

**The work queue is a hint.** `next_work(limit)` reads the store's `now` once and passes it to `records_due` for
both lists, each read with no cursor and bounded by `limit` (1 to 64). `claimable` holds the ids of the tasks of
`DueIndex::ClaimableFrom`, ascending by that time and then by id: a `Pending` or `Running` task with no stored
expiry from its `created_at`, one with a stored expiry from one millisecond past it, so a task woken inside its
last holder's term is listed once that term ends, a `Running` task whose lease expired whatever its waits, and a
`Waiting` task never. `due` holds the `Open` waits of
`DueIndex::OpenWaitDeadline`, ascending by deadline and then by correlation id, each with the settlement to offer
first: `Settlement::Completion` of the pending event that the matching helper finds in one page of `PageLimit::MAX`
of the correlation id's events, whatever `limit` the caller passed, else `Settlement::Timeout`. An eligible
completion behind 64 ineligible events is not listed, and the host then offers the timeout; that is a stated cost
and no safety rule, since `settle_wait` judges each offer. The verb commits nothing and grants nothing: only
`claim` grants a lease and only a settlement or a registration settles a wait.

**The wake context is a projection of the task record.** `wake_context(task)` makes one pass of reads with no
attempt loop and never calls `read`. On the path that serves a context, after its three list reads and directly
ahead of that return, it checks once, through `unchanged`, that every scope of the chain still holds the store
version it read, and answers `Contended` with nothing served where one moved; the task's rows and the lists get no
recheck. So the read sets that admit a served call held together at one instant during it, and a grant moved
between two scope loads cannot admit a read that no single instant allowed. The three `Denied(Read)` answers below
and a port error of a load or a list read return ahead of the check.
This amends decision 3 of the specification and the ticket's "One pass" line, which said the verb makes no second
check of versions, by the lead's ruling after the decision panel's vote. It returns the task; the goal version of
each scope from the task's scope to the root, through `scope_chain`; every operation of the task through
`IndexEntry::OperationTask`, ordered `Unknown`, `Dispatched`, `Intended`, `Failed`, `Confirmed` and by id inside a
state, a rank written out in `tasks/wake.rs` since `OperationState` has no order of its own; every wait through
`IndexEntry::WaitTask`, the `Open` ones first and by correlation id inside each group; and the ids of its pending
events through `IndexEntry::PendingEventTask`, ascending. Each list is paged to the end. The verb answers
`Denied(Read)` for an absent task, a scope chain that cannot be resolved, and a chain with a scope whose read set
lacks the task's compartment. The value equals a filter over the store where no commit to the task's records
completes during the call; a kernel handle keeps no context between calls.

**One cancel reaches the task tree.** `cancel_task` keeps its signature and walks the subtree top down through
`IndexEntry::ChildOf`. For one node the order stays: the task's cancel commit with its token raised, then its open
waits in batches of at most `TRANSACTION_BOUND`, each batch read with no cursor. A node read `Cancelled` gets no
second task write and its waits are swept again; a node read `Done` below the root keeps its state and its waits
and the walk descends through it. A node's children are read after that node's cancel commit applied or after it
was read `Cancelled` or `Done`, so a child that finishes between the walk's read and its cancel commit stays
`Done` and the walk descends. A wait that a timeout or a completion settled before the sweep keeps its settlement,
and no operation changes. Every commit is idempotent: an error keeps the commits made, and a caller that met an
interrupted walk (`Unavailable` or `Contended`) repeats the call on a usable handle, replacing a killed one, until
it returns `Ok`, under the bound on automatic repeats stated below, when every task of the subtree is `Cancelled`
or `Done` and no wait of a cancelled task is `Open`.
That guarantee holds while every writer of a parent link attaches a child under a check of a `Running` parent's
version in the same commit and no writer moves a parent link; a direct store write that attaches or moves a child
during a walk stands outside it. An absent root (`NotFound`) and a `Done` root (`IllegalTransition`, as before)
are refused before any commit, and a repeat answers them the same way. A live node whose token already stands at
the largest value answers `OutOfRange`: that node is left unchanged, the walk stops there, the commits already
made stand, and a repeat gives the same answer until the row is repaired. A row the walk must put whose store
version has no successor in the adapter (`u64::MAX` in memory, `i64::MAX` in SQLite) cannot take its put, and
every repeat answers `Contended` until the row is repaired: a live task row that takes the cancel's put, and each
`Open` wait row of a node the walk reaches, including a node read `Cancelled`, which takes no task put while its
`Open` waits still take theirs. The token reservation keeps a token free and keeps no store version free, and a
fresh handle frees none either. `Contended` names both causes, since `attempt` treats the `Conflict` of a put at
the last version as it treats a peer's commit. So a host bounds its automatic repeats of `Contended`, keeps the root ID, and leaves
the command unacknowledged until `cancel_task` returns `Ok`; `Unavailable`, and a `Contended` that a peer's commit
caused, stay retryable on a usable handle. No verb can
make a parent cycle, so the walk keeps no visited set; the verb that creates a child task brings one, and it
creates the child under a check of a `Running` parent's version in the same commit, since the walk writes no task
row at a node it reads `Cancelled` or `Done`, so that node's version does not move, and reads each node's children
once. The order among siblings is free. This
replaces, in "The reference kernel's verb bodies", the sentence that `cancel_task` commits the task and then its
waits: it does so for each node of the tree.

**A claim leaves the last fencing token to a cancel.** `claim` refuses with `OutOfRange` a grant whose raised token
would be the largest value, so a cancel can always raise the token of a task it cancels. No kernel-created task
reaches that ceiling; the refusal closes the case where a stored token stands one below it. This extends the
paragraph on the variants `KernelError` gains in "The reference kernel's verb bodies", which lists a fencing token
at its largest value among the causes of `OutOfRange`: a claim whose raised token would be the largest value is
one more cause, and a cancel of a live task whose token already stands at the largest value is refused with
`OutOfRange` and writes nothing to that node. `IllegalTransition` also
answers a renewal of a task that is not `Running`. The sentence of that entry's cancel bullet on a `Done` task
now holds for the root alone: a `Done` descendant is passed through unchanged.

**What earlier entries now read.** The kernel holds nineteen verbs, sixteen of them with bodies (`run_tool`,
`ask_person` and `propose_change` stay `NotBuilt`), and the host's side gains `renew`, `next_work` and
`wake_context`. Counting `propose_change`, the verbs stand in seven directory modules, `queue/`
among them, and `wake_context` stands in `tasks/wake.rs`, a file of `tasks/`. `next_work` and `wake_context` are
host verbs; `renew` is a worker verb that takes the lease, so `dispatch` is no longer the only verb of the host's
side of the table that names a lease. "Six asserted refusals and `NotBuilt`" gains `renew`'s `TaskCancelled`,
checked before the fence and again by the reread after a fenced commit, and `LeaseLost`, through the fence, and
`wake_context`'s `Denied(Read)`. `LEASE_TERM_MS` bounds a renewal's term as it bounds a claim's. The sentence of
the leases bullet that bounds a rival's wait after a wake by `LEASE_TERM_MS` after the last claim now reads by the
latest stored expiry: a rival's claim answers `LeaseHeld` at that expiry and is granted one millisecond past it,
and that expiry comes from the last claim or the last renewal before the park, while the holder's own claim is
granted at once.

**The kernel forbids unsafe code.** `crates/tod-kernel/src/lib.rs` carries `#![forbid(unsafe_code)]`, as "The
core forbids unsafe code" promised with the kernel's first code.

**What the probe of the graded cases added.** Planted defects that the five cases let pass led to these choices.
The tree case gives its `Done` node an `Open` wait through a registration under the finishing lease that a hook
places inside the finish's commit, the overlap that the specification's decision 6 names as unseen by a finish, so
no finish is planned over an `Open` wait and the case shows that the walk leaves that wait as it is. Every seed's
tree gives the node that a killed cancel left `Cancelled` two live children, one `Pending` and one parked in seeded
order, and the hooked walk reaches a node three levels down through the child that finishes inside it. The due case
reaches the matching read's one page, which the ticket listed as not reached: with 63 events of another task ahead
of it the eligible completion is offered, and with 64 the timeout. The wake case narrows each scope of the chain in
turn, and moves each scope's row once after both scope loads, which answers `Contended`. The kernel's verb test of
a cancel at the last token adds a live child at that token under a live root: the call answers `OutOfRange` with
the root's commit kept and the child and its own child unchanged. A further verb test fails each indexed read of
`next_work`, `wake_context` and the tree cancel in turn: the call answers `Unavailable`, the two polls leave the
store equal, and the repeat answers `Ok`. The cases place no failed point read and no failed read of the store's
clock inside these verbs, since the shared support holds a fault for indexed reads alone.

**What the mutation runs added.** cargo-mutants over `tod-kernel` whole left four mutants alive, none on a line
of this change: an emptied `Display for KernelError`, the arm `CommitError::Invalid` deleted in `commit_error`,
`!=` read as `==` in `plan_effect`, and the version guard of a repeated `register_wait` read as `true`. Four verb
tests in `crates/tod-kernel/tests/verbs.rs` hold them. One pins the text of each `KernelError`. One parks with
more new waits than the transaction bound holds: the step answers `TooLarge` and writes nothing. One rewords an
operation through `request_effect` and through a step: the later wording replaces the payload while the
operation is `Intended`, and an operation past its dispatch mark keeps its row and its version, with no payload
put for the dropped wording. One repeats a registration inside which a peer's cancel or claim raises the token:
the call checks its lease again and answers `LeaseLost`, as every fenced verb other than `renew` and `dispatch`
answers a cancel that overtook it. The runs take `--test-tool=nextest` on the command line, because this branch
holds no cargo-mutants configuration file and the baseline under `cargo test` is red in `tod-core`'s sealed
binary.
