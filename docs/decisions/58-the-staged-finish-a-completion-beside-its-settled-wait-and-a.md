# The staged finish, a completion beside its settled wait, and a handled mark that names its continuation
Area: Tasks, ledger and gate

Decisions 6, 7 and 8 of the tasks, ledger and gate specification change three rules of the kernel. This entry
extends the task bullet of decision 9 of the contract (#1), "a step parks into `Waiting` only with an open wait",
with its mirror: the edge from `Running` to `Done` in `machines::task` is legal only with no open wait, and no
other edge changes; that changes the task bullet of "The state machines' edges are pure functions of the core".
It replaces the sentences on `commit_step`, `register_wait` and `settle_wait` in "The
reference kernel's verb bodies" where they differ from what follows, and it closes the two questions that
"`commit_step` refuses two steps, by the decision panel's ruling" left open for the tasks, leases and waits
package. It also changes three more entries. In "`propose_change`: a run's one path to a change of a scope or a
judge record", the stage table's `Evidence` row gains the stored operation of each effect the step names, and its
`ProtectedCheck` row gains the rules below: a chain that cannot be resolved fails the stage, also where the
finding has no owner `judges` link, and a counted link fails where its evidence holds other than one blob or a
`Disputed` claim holds its blob. In "Judges, results, accounts and the finish", a `Disputed` result on a link's
copy fails the link whatever stands beside it. In "How the cases of I3, I4 and I5 build their fixtures", the OQ2
question it left open is answered by decision 7 below.

**The order of `commit_step`.** The fence first (`NotFound`, `NotLeased`, `LeaseLost`), then a task that is not
`Running` (`IllegalTransition`). The step's waits are read: a stored correlation id keeps its stored wait, with
the wait's task, and a new wait is planned `Open`, or `Completed` beside its pending completion. Each handled
event in list order: `NotFound`, `WrongTask`, then the completion rule. Then the continuation rule, once. Then a
park's witness as before, or a finish's wait check, `Unproven(Evidence)` and `Unproven(ProtectedCheck)`. Within one
plan, every refusal the kernel judges stands before the first blob put. A refused call can still leave a payload
blob that no record names where an earlier plan stored it before its commit met a conflict, a fence or a port
failure, or where `TooLarge` comes from the store's answer to the commit, which comes last. A refusal is answered
while the task row still holds the version the fence read; where that row moved, the step plans again, so a step
refused under a lease lost since that read gets `LeaseLost`, as "The reference kernel's verb bodies" records for
an answer of `register_wait`. A `TooLarge` answer of `commit_step` or `register_wait` stands after the fence
accepts the lease once more, so a call whose lease was lost meanwhile gets `LeaseLost`. A finishing step plans no
effect: each effect it names has passed `Evidence` as `Confirmed`.

**A staged finish (decision 6).** A finishing step names the first check it fails and commits nothing, so the task
stays `Running` and a later finish is judged afresh.

- The wait check: no wait of the task is `Open`, the step's own waits counted. A finishing step whose new wait is
  born `Completed` passes; one whose new wait is planned `Open` is refused with `IllegalTransition`.
- `Evidence`: every operation of the task, read through `OperationTask`, and the stored operation of each effect
  the step names, by its derived id, is `Confirmed`. A finish that names a confirmed action again commits; one that
  carries a new intent is refused. The named ids are loaded by key because a new intent is absent from the store
  and an operation that serves the task's finding can belong to another task of that finding, outside the task's
  `OperationTask` page. The refusal keeps the task `Running`. An operation that is `Intended`, `Dispatched` or
  `Unknown` can still reach `Confirmed` through the ledger's verbs (an `Unknown` one by a lookup or a receipt,
  never by a second send), and a later finish is judged afresh; a task whose operation is `Failed`, which has no
  edge out, ends by `cancel_task`, which leaves that outcome as stored. This closes the finish over an `Unknown`
  operation with no write held, which the reference kernel admitted.
- `ProtectedCheck`: a task that serves the goal passes. For a task that serves a finding the scope chain is read
  first, and a chain that cannot be resolved fails the stage. A link counts where it stands under `OwnerLinkTo` of
  the finding, its origin is `Owner`, its kind text is `judges` and every scope of the chain can read its
  compartment. A counted link whose evidence holds other than one blob fails before the claims are read. The claims
  are read under `ResultOf` of the finding, only where a link counts. A claim is a result of a link only where the
  first entry of its evidence is the link's blob, for `Verified` and `Disputed` alike; a claim with no evidence, or
  whose first entry is another blob or no blob, is a result of no link. A counted link fails where a `Disputed`
  result is its own, or where no `Verified` result is; the claim it
  counts is the first `Verified` one in key order. No rule reads a claim's flag, run, scope or compartment. An owner
  link outside the read set does not block; it belongs to the stage `UnseenRun`, which waits. The first-entry rule,
  passed by the decision panel for this ticket, narrows decision 5 of the integrity specification (#23) and decision 6
  of the tasks, ledger and gate specification, whose words let a result count for any link whose blob its evidence
  holds: a builder chooses its payload, so a payload equal to one judge's protected copy turned another judge's
  result into that judge's. A verifier or an auditor writes the checked copy first, and no type enforces that duty;
  the rustdoc of `Claim.evidence` in the sealed record file states it at the contract's next freeze.
- The finish reads through indexed entries with the host's own reach, never through `read`. Its commit puts the
  task under the version read first, which guards the set of the task's operations, and checks each scope of the
  chain and each counted link with its counted claim. A moved guard starts a fresh judgment, so a counted result that
  turns `Disputed` under the finish gives `Unproven(ProtectedCheck)`. Before a passing verdict stands, and before a
  refusal over the results stands, the finish walks `OwnerLinkTo` again where a link counts or where the links
  filled a page or more, and `ResultOf` again where the results filled a page or more; where either walk returns
  other ids or versions, the step plans again, within the bound on attempts that every plan has; a state that
  fails in both readings is still refused. Each refusal of the stage, over an unresolved chain, a malformed counted
  link, a `Disputed` result or a link with no `Verified` one, first reads again each scope row the chain read,
  absent keys included, and the step plans again where one moved. A finishing commit past the transaction bound
  reads those scope rows again in the same way before it goes to the store. So a peer commit confined to scope
  rows, such as a grant swapped between a child and its parent, refuses no finish that each committed state passes,
  with `Unproven(ProtectedCheck)` or with `TooLarge`. A counted link whose evidence holds other than one blob is
  refused from the page that holds it. A walk shorter than one page is one read. The second walk compares (id, store
  version) pairs as each page is read and keeps no second copy of the records. As "What waits" below says, the
  second walks make the step plan again on a change, made before the second walk read its page, to a row the first
  walk returned, and on a row that entered the entry in that span and that the second walk returns; a change to a
  row the commit does not check after that row's last read, a row that enters and leaves between the walks, a
  judging row that enters behind both walks' cursors and stays through the commit, and the other rows that
  paragraph names escape them, and only a revision of the finding that every link and result writer advances
  closes those cases. A verdict over more links than the transaction bound holds, about thirty under a chain of
  two, is refused `TooLarge` where the chain's scope rows still hold the versions the finish read.

This answers, for this package, the sentence of the integrity specification (#23) that left several results on
one judge link to the checker's package: a `Disputed` result on a link's copy fails the link whatever stands beside
it, and a link whose evidence holds other than one blob fails. The checker's package widens the second rule when a
link of several blobs has a reader.

**A completion leaves `Pending` only beside its settled wait (decision 7).** This answers the contract's OQ2 and
the simulation rig's OQ1. At every commit boundary each `Handled` event that carries a correlation id has the wait
of that id stored in a state other than `Open`.

- A step that lists a pending completion as handled is refused with `IllegalTransition` where its wait is absent,
  stored `Open` or planned `Open` by the step, and admitted where the wait is stored settled or born `Completed` in
  the step. The reference kernel skipped the check for a wait the step named, and for one stored `Open`. The
  rule reads the wait of the event's correlation id whatever task that wait serves, so an event bound to the
  step's task beside another task's settled wait is admitted; the invariant asks only that the wait be settled.
- `settle_wait` with a completion answers in one order: `NotRegistered`, `NotFound` for an absent event,
  `NotCorrelated`, `WrongTask`, then the wait's state. A completion offered to a settled wait ends `Handled` and
  bound to the wait's task in a commit of the event alone, and the call returns `AlreadySettled(state)` with the
  wait's row and version unchanged; an event already `Handled`, bound or not, is left as stored. That branch can now
  return `Contended` or `Unavailable`. A timeout offered to a settled wait answers `AlreadySettled(state)` at any
  store time.
- A `register_wait` or a step whose own commit stored a wait `Open` reads that id's pending events once more, to
  the end, and settles the wait with the completion the matching helper returns, as `settle_wait` does.
  `register_wait` then returns `Completed`, or the state `settle_wait` reports; a parking step returns `Ok` with its
  task `Pending`. Where that read or that second commit fails, `register_wait` returns `Open`, the state its first
  commit stored, and a step returns `Ok`; a second commit that answered `Unavailable` may still have applied, and
  the host's poll settles a wait still stored `Open`. This is the one failure of a phased verb that the verb does
  not return. A registration that finds the wait stored takes no second look. In the completion rule, a stored
  wait that the step read `Open` is read again, so a settlement that landed since the first read admits the mark.
- `register_wait` refuses a repeat of a stored correlation id by a task other than the stored wait's task with
  `WrongTask`, and a repeat by the wait's own task keeps answering the stored state and writes nothing. This narrows
  the sentence of decision 8 of the contract, "Registering an existing correlation id changes nothing. It returns
  the stored state.", which the reference kernel followed for any caller, by the lead's ruling for this ticket
  that the decision panel confirmed; it replaces, for another task's wait, the sentence of "The reference kernel's
  verb bodies" that `register_wait` answers a registered correlation id under any current lease. The reason: a
  standalone registration answers about the caller's own wait, and another task's correlation id names no wait of
  the caller, so the call refuses it where answering would hand the caller that task's state as its own. Both
  answers read the task row again first, so an answer under a lease lost since the fence read plans again. A
  registration of an absent correlation id on a task that is not `Running` is refused before the clock or the
  pending completions are read. A step that names
  another task's stored wait is not refused at its wait read: it puts nothing for that id, and that wait counts
  for no continuation (decision 8).

**A handled mark names its continuation (decision 8).** A `Continue` step that marks an event handled commits only
where a wait the step names is stored, or put by its commit, with the lease's task as its task, or the step names
an effect, stored ahead or put by its commit. The named wait's state is not read, so a run that called
`register_wait` or `request_effect` first names that request again, also after the wait settled. Another task's
wait does not count, which the reference kernel admitted. Both refusals are `IllegalTransition`. A park still needs
an open wait of the task after its commit, and a finishing step with a bare mark stays legal.

What waits: a registration that overlaps a finish under one lease is not seen by that finish, since a
registration puts no task row. The finish's reads span two entries and their pages with no shared snapshot. Its
commit checks each scope of the chain, each counted link and its counted claim, so a change to one of those rows
stops that attempt. The second walks make the step plan again where the second walk returns other ids or versions
than the first: on a change, made before the second walk read its page, to a row the first walk returned, and on a
row that entered the entry in that span and that the second walk returns. A change to a row the commit does not
check, made after that row's last read, escapes these walks: a second result on a counted link's copy that turns
`Disputed` after a single-read walk of results, a `cites` link retyped to `judges` after a single-read walk of
links of which none counts, and a change made during a second walk of several pages to a row whose page that walk
has read. A row that enters and leaves between the walks, a link first committed after a single-read walk of links
of which none counts, and a result first committed after a single-read walk of results escape as well. Two walks
can also return equal sequences of a paged entry while its rows moved between their pages: a judging row that
enters behind both walks' cursors and stays through the commit escapes the two equal walks, so `Done` can commit
where no committed state passed `ProtectedCheck`. The closure is a revision for each finding that every link and
result writer advances in its own commit, read ahead of both walks and guarded by the finishing commit. The kernel
has no writer of links or results yet, and the first ticket that adds one owes that revision.

**What the mutation runs added.** cargo-mutants over `tod-kernel` and `crates/tod-core/src/machines.rs` left ten
mutants alive. Five get rows in the three graded cases of `crates/tod-kernel/tests/acceptance_p3_finish.rs`.

- `is_refusal` read as `true`, in its body and in the guard of `plan_step`: a step whose read of a named wait
  fails answers `Unavailable` after one read of the task row, also where a peer cancels the task during that
  read. `is_refusal` lists the answers that are judged again under the task's version, and a port failure
  stands outside the list, so the step returns it at once.
- `||` read as `&&` in the completion rule: the rule takes the state of a wait the step plans, or read settled,
  from the plan, and loads again only a stored wait the step read `Open`. The rows count one read of the wait's
  key for a planned wait and for a wait read `Completed`.
- An emptied `Display for KernelError`: the text of `IllegalTransition` and of each `Unproven` refusal, which
  names its stage.
- `!=` read as `==` in `plan_effect`: a marking step that names an effect stored ahead replaces the payload
  while the operation is `Intended`, and leaves the row of a sent operation and the blob store as they were.

One mutant is equivalent on this base: the arm `CommitError::Conflict(_)` deleted in `commit_error`. `attempt`
takes every `Conflict` before it calls `commit_error`, and `fenced`, the one other caller, commits a transaction
that holds a fence alone; the record store's contract gives `Conflict` to a check or a put. The four others
stand in `trace/mod.rs`, which this change leaves as it was, and went to the lead. The runs take
`--test-tool=nextest` on the command line, because this branch holds no cargo-mutants configuration file and the
baseline under `cargo test` is red in `tod-core`'s sealed binary.
