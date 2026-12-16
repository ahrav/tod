# The verbs write a task's first trace entry and an outcome's entries
Area: Kernel verbs

Two commits of the verbs put the trace entries of the causal path, so following `cause` from a receipt's or an
error's entry ends at the event from which `bind` made its task. `begin_run`, `model_call` and the two host calls
of the kernel's trace module (`record_trace`, `record_model_request`) put the entries of a run, as the entries of
ticket 80 state, and keep them as they were; the crate summary points to this entry for the entries of the causal
path. This is unit U3 of specification #196, PR1; its ids (decisions 1 to 10, F2
to F8, W8 to W16) are the specification's. The ids, the run and the payload of these entries stand in "The ids,
the run and the payload of an entry a verb writes" (`205-the-ids-the-run-and-the-payload-of-an-entry-a-verb-writes.md`),
and the class and code of each error in "Each error a verb records on an operation has a class and a code"
(`205-each-error-a-verb-records-on-an-operation-has-a-class-and-a.md`).

## What each commit puts

- **`bind`, where it makes a task.** Its one commit puts the task, the task's first entry and the event, in that
  order, with one reading of the store's clock for the task's and the entry's `created_at`. The first entry holds
  the kind label `bind`, `cause` the event's key, no `inputs` and `outcome` `Completed`. A `bind` that makes no
  task (a completion bound to its wait's task, an event already bound, a paused chain) puts no entry. The take-in
  of the worker loop makes a task through the same function, so its tasks have a first entry too.
- **An outcome's commit.** `dispatch`, `reconcile`, `reconcile_task` and `record_receipt` store an outcome through
  one private function of the ledger, `store_outcome`. Each planning pass reads the operation with its version
  and decides from the outcome asked, the row read and whether the call's own first mark still holds that version
  the state to store and the entries, by decision 4's table. Where the table names no row (every pair the state
  machine refuses, and a refusal or an unknown answer over an `Unknown` row), the call answers the stored state
  with no commit, no entry and no clock reading. Otherwise the pass reads the store's clock once and commits the
  operation under its version, then the entry of an attempt left open where it applies, then the receipt's entry
  (kind label `receipt`, `outcome` `Completed`) or the failed entry (kind label `send`, `outcome` `Failed` with
  the class and code of its row). Each entry holds the operation's task, scope and compartment, names the
  operation's key as its one input and cites the first entry of the operation's task. The commit reads no other
  record. A conflict plans again from a fresh read and derives every value again. The ledger's private function
  `settle` holds the decision: it picks the state and the reply from the outcome asked and whether the call's own
  first mark holds the version read, and the core's state machine judges the move from the row read, so a pair
  the machine refuses answers the stored state. Only a refusal over a `Dispatched` row under the call's own first
  mark stores `Failed`, since the machine also admits `Unknown` to `Failed`. The unit case
  `ledger::tests::an_outcome_stores_only_the_rows_of_its_table` checks every outcome asked, row read and value of
  the first mark against the table below.
- **The functions.** The kernel's private module `entries` holds the builder: `put_first`, which `bind` calls,
  and `put_outcome`, which `store_outcome` calls with a `Reply` (a receipt or one of the three errors of an
  answer), both over the private `put`, which takes one closed value for each fact (a first entry with its event,
  a receipt, an error with its row) and derives the entry's role, input, cause and outcome from it. `put_outcome` builds the entry of an attempt left open from the reply: a
  receipt and an answer with no valid outcome carry whether the row read `Dispatched` without the call's own
  first mark, a refusal stored `Unknown` always holds that entry and a refusal stored `Failed` never does. These
  names are the kernel's own and add no public name.

| The outcome asked | The row read | The call's own first mark holds the version | Stored | Entries |
|---|---|---|---|---|
| `Confirmed` | `Dispatched` | yes | `Confirmed` | the receipt's |
| `Confirmed` | `Dispatched` | no | `Confirmed` | the receipt's and `mark-without-outcome` |
| `Confirmed` | `Unknown` | either | `Confirmed` | the receipt's |
| `Failed` | `Dispatched` | yes | `Failed` | `destination-refused` |
| `Failed` | `Dispatched` | no | `Unknown` | `destination-refused-not-final` and `mark-without-outcome` |
| `Unknown` | `Dispatched` | yes | `Unknown` | `destination-no-valid-answer` |
| `Unknown` | `Dispatched` | no | `Unknown` | `destination-no-valid-answer` and `mark-without-outcome` |

No other verb writes an entry of the causal path: `claim`, `intake`, a step, `request_effect`, the dispatch mark, a registration, a
settlement and a cancel put none, and a call that commits nothing writes none. No verb gains a commit, an entropy
draw, a read of a worker's clock, a store read, a scan or a blob put, and no port gains a method, with one
exception for reads, which "The exception to R12 for a store read" below states by its cap: a planning pass of
`bind` that finds a chain of 61 scopes over the transaction bound reads its 63 rows once more. Beside those
reads, the one port call a verb gains is the store's clock reading in each planning pass of an outcome's commit
that stores a row of the table.

**The failure a caller sees.** A clock reading that fails in an outcome's pass ends the call `Unavailable` before
the commit, and that call commits no outcome. An outcome commit that answers `Unavailable` leaves open whether it
applied; the operation and its entries share that commit, so they stand or fall together. The call that settles
the operation later writes the entry of the attempt left open where it reads the row `Dispatched` and holds no
first mark of its own at the version read. Behind a first
send's refusal a failed clock reading loses the refusal: the row stays `Dispatched`, and a later `dispatch` that
passes its admission, its lookup and the three-version budget of "A send mark takes three store versions of its
operation" (`11-a-send-mark-takes-three-store-versions-of-its-operation.md`) sends again; a second refusal is
stored `Unknown`.

## The bound of `bind`

A transaction holds at most 64 guards and puts. A creating `bind` checks one row for each scope of the event's
chain and the store's scope, and puts three records, so it counts three puts against `TRANSACTION_BOUND` before
it mints: it takes a chain of 60 scopes and refuses one of 61, where it took 61 and refused 62. The refusal still
comes before the mint and the store's clock and writes nothing. The dispatch mark refuses a chain deeper than 60,
as before, so both verbs now stop at the same depth. An outcome's commit holds at most three puts and no guard.
The refusal of a 61-scope chain takes the existing path of an oversized plan, which reads the rows it read again
before it answers `TooLarge`, as the refusal of a deeper chain did before; on a chain of 61 scopes that path
replaces the mint, the clock reading and the commit the base spent, and the reads it adds there are the
exception that "The exception to R12 for a store read" states. The take-in of the worker loop leaves an
event of such a chain `Pending` and tries its bind again whenever a later page of its source lists it, as it did
for an event of a deeper chain, until an ancestor is shortened.

This replaces two sentences of earlier entries. In "bind and the dispatch mark honor the store's pause"
(`70-bind-and-the-dispatch-mark-honor-the-store-s-pause.md`), "its one commit holds the two puts" now reads three
puts (the task, its first entry and the event), and "`bind` one deeper than 61" now reads one deeper than 60. In
"The role steps share one set of rules and the pump is the first" (`27-the-role-steps-share-one-set-of-rules-and-the-pump-is-the-fi.md`),
"The dispatch puts the operation alone" now reads that the dispatch puts the operation and its failed entry; the
task still keeps its version, so the claim's first commit applies as that entry states, and the rig's unit case
`a_claim_commits_over_a_nested_dispatch_that_blocked_its_task` finds the entry by its task, its inputs and its
failed outcome.

## The exception to R12 for a store read

R12 of specification #196 reads: "No verb gains a commit, an entropy draw, a read of a worker's clock, a store
read, a scan or a blob put, and no port gains a method." `bind` holds the one exception to its words on a store
read. The decision panel ruled it (`ask:t205-refusal-path-reread`, 15 December 2026) and stated it by its cap.

A planning pass of `bind` that finds the event's chain over the transaction bound (61 scopes with the three puts
of a creating `bind`) reads the rows it judged once more by key, at most 63 added point reads for that pass (the
event, the store's scope and the chain), and refuses only where each row reads at the version it had. Where one
differs the verb plans again, so a pause, a peer's bind of the event or a changed scope decides the answer as it
does where a commit checks the rows. Every other pass of every verb keeps R12's read budget, and the record
store's port gains no method.

The ground is the panel's ruling. The second read gives a refusal the check that a commit gives a `bind` that
fits: store versions only rise, so equal versions show that the judged rows held their values together at one
instant, and the record store's port checks a set of versions together inside a commit alone. The cap counts by
the pass and names no kind of call, since the verb's loop can read again and plan again into a later commit: a
call that ends in a commit can hold such a pass.

The cost is at most 63 added point reads of the record store in a pass that commits nothing, since that pass ends
in `TooLarge`, in `Unavailable` where one of those reads fails, or in a new plan. A call over a stable, unpaused
chain of 61 scopes makes 126 point reads, where the
base made 63 and committed, and the take-in of the worker loop makes them at each retry of such an event. The
cost falls on no serving path: a pass of `bind` that commits reads each of its rows once, as on the base, and
the refusal of a chain of 62 scopes or more read its rows twice on the base as well. The case
`acceptance::p8::chain_depth_limits_hold` pins both counts through the keys its store logs for each `get`: 126
point reads where `bind` refuses 61 unpaused scopes, the 63 rows and the same 63 once more, and 62 where it
commits 60 scopes.

## The conventions W8 to W16

Each convention binds the writer named with it.

- **W8** (`bind`, the outcome's commit). An entry is put once, inside the commit that stores the transition it
  records, beside that commit's versioned put (the event's in `bind`, the operation's in an outcome's commit) and
  under the expectation that its key is absent. The versioned put orders two handles that store one fact. The
  absent-key expectation guards a key that another writer filled: a pass that proposes that key conflicts, and a
  call whose every pass proposes it (an outcome's commit, whose keys derive from the operation's fixed ids) ends
  `Contended` when its passes run out, while a creating `bind` proposes a new key on its next pass, since it mints
  a new task id on each pass. So an outcome over a row that a put outside the verbs moved back to `Dispatched`
  after its outcome was stored ends `Contended` wherever an entry it would put already stands. The row then stays
  `Dispatched`, and each `dispatch` over it can mark it and send again, where without the entries the first such
  call would have stored the outcome and ended the sends. Where the destination holds the write, a `dispatch`
  over such a row that passes its admission and has one version left for the confirmation ends `Contended` after
  its lookup with no mark and no send, and answers `OutOfRange` with none left; `reconcile` and `reconcile_task`
  end `Contended` at that row, and a wake of the task runs `reconcile_task` after its claim, so each wake of that
  task whose walk reaches the row ends there until a put outside the verbs restores the stored outcome. A lookup
  of `reconcile` that finds no write leaves the row as stored, and a `dispatch` whose lookup finds none goes on to
  its send again where its version budget allows. Confirmations committed for earlier rows stand. No verb writes
  such a put.
- **W9** (the entry builder). An absent value says that this entry records none, and nothing about whether a step
  is still open. Every entry of this increment holds `Completed` or `Failed` in `outcome`.
- **W10** (the entry builder). A logical trace is the work that follows from one root record: here one task's work
  from its initiating event. `trace`, where set, holds the id of that task's first entry. No writer of this
  increment sets it, since the value is a function of the entry's own task; the verb that first makes a child task
  sets it.
- **W11** (the mapping, the outcome's commit). An error's class on an operation follows the stored transition:
  "invalid input" only where the commit stores `Failed`, and "unknown outcome" where it stores `Unknown` and on
  the entry of an attempt left open. The code names what the storing call found. An entry records a past move
  and authorizes nothing: the operation's stored state decides what a successor may do, a `Confirmed` operation
  can hold a failed entry, and writes left unknown are counted by stored state or by code, never by class alone.
- **W12** (the id function, the outcome's commit). A verb computes the key of the entry it cites from ids it
  already holds and never scans.
- **W13** (every verb). A verb puts an entry only as one more put of a commit it already makes. `claim` writes
  none. A later writer of an entry at a registration or a settlement puts it inside that verb's one commit.
- **W14** (intake and the footprint's mix, PR2 of #196). Intake stamps the connection on every event it creates;
  a put of an event that a verb read keeps the stored value; no verb creates an event with `Unrecorded`.
  `Internal` has no writer until a verb stores an event that no source's read delivered.
- **W15** (`bind`, and every later verb that makes a task). The commit that makes a task puts the task's first
  entry, whose cause is the record the task was made from. So the entry a later commit cites is stored for every
  task a verb made, and W3 holds for it with no read. For a task that no verb made (one a fixture, a host or an
  earlier build put), the outcome's entries cite a key that is not stored, and the walk answers a dangling cause.
  An entry that a put outside the verbs stores at that key, or one that shares it through a collision of the 80
  digest bits an id keeps, takes the first entry's place in the walk and proves no provenance.
- **W16** (the outcome's commit). An outcome's commit changes the operation and puts new entries that hold the
  operation's task and name the operation among their `inputs`, and changes no other record. No such entry is put
  in a transaction that lacks the operation's versioned put. This is the rule the oracle's widened delivery
  exemption of ticket 193 admits.

## The pins that changed

- The table by verb of `crates/tod-kernel/tests/acceptance_p6.rs` (`VERB_PUTS`) gains a `TraceEntry` row for each
  of `bind`, `dispatch`, `reconcile`, `reconcile_task` and `record_receipt`, beside the rows of `begin_run` and
  `model_call`. A commit of `bind` holds exactly one `TraceEntry` where it puts a `Task` and none where it puts
  none; a commit of an outcome verb holds at most two, and where it holds any it also puts an `Operation`. The
  rule asserts no order of a commit's puts. In the clean sweep each of the five verbs applies a commit that puts a
  `TraceEntry`, and each commit of `bind` that puts a `Task` holds the task, the first entry and the event in that
  order. This replaces two sentences of "What a verb puts gains the trace entries of the model path"
  (`80-what-a-verb-puts-gains-the-trace-entries-of-the-model-path.md`), which extends
  `79-what-a-verb-puts-notes-trace-entries-and-the-spend-row-and-n.md`: "a commit may put one row of each kind
  the table gives its verb" now holds for every row but the `TraceEntry` rows of these five verbs, whose bounds
  stand above, and "the table holds the two kinds for this ticket's two verbs alone" now reads that the table
  holds `TraceEntry` for `begin_run`, `model_call` and these five verbs. The rows of `begin_run` and `model_call`
  and the one-row rule for their kinds stay as that entry states them.
- "What the level 2 fields of Event and TraceEntry mean"
  (`190-what-the-level-2-fields-of-event-and-traceentry-mean.md`) says that the kernel's verbs store each trace
  entry with its level 2 fields as `TraceEntry::new` sets them, `Cause::Unrecorded`, empty `inputs` and no
  `outcome` among them. That sentence now holds for the entries of a run; the entries of the causal path that
  `bind` and an outcome's commit write set `cause`, `inputs` and `outcome` as "What each commit puts" states.
- The chain depth case `acceptance::p8::chain_depth_limits_hold` pins 60 and 61 scopes for `bind`, and the point
  reads of its two legs: 62 where `bind` commits 60 scopes and 126 where it refuses 61.
- The rig's unit case of a claim over a nested dispatch lists three keys: the task, the operation and the
  operation's failed entry.
- "A run that plans a task adds its intake cost to the liveness bound"
  (`28-a-run-that-plans-a-task-adds-its-intake-cost-to-the-liveness.md`) states the figures of its two cases in
  `engine/tests/waves.rs`: 29 port calls of the worker and 86 in all where eight deliveries of one planned key
  pass, and 121 where five further deliveries pass. The worker's dispatch reads the store's clock once in the pass
  that commits its outcome, one port call more, so those figures now read 30, 87 and 122. The pump's 57 calls, the
  planned figure of 56, the intake cost of 70, the bound of 126 and the sixth delivery's failure at 126 calls
  stay as that entry states them.
- The line of `.config/nextest.toml` that skipped the main case of the test of invariant 11 is removed, as "The
  walk of a trace entry's causal path and the failing case of invariant 11"
  (`191-the-walk-of-a-trace-entry-s-causal-path-and-the-failing-case.md`) announced under "The filter line and its
  end"; the default test run now runs the file's three cases. `.config/nextest.toml` now holds the line
  `nextest-version = "0.9.77"` alone, which replaces that entry's sentence that the file holds the version line
  and, under `[profile.default]`, the filter line.
