# The publisher's rules: one write across holders, `Unknown` as a state, and `reconcile_task`
Area: Tasks, ledger and gate

This entry extends three earlier ones. "The destination is keyed by the operation id" ran its suite's calls in
sequence; the key rule now binds overlapping calls through two handles, and a second suite function tests that.
"Three behaviors of the reference kernel's own choice" left the first return of `dispatch` and its order of
refusals to this package; both are fixed below. "A goal-serving task's operation id takes the task's id" set the
id's five inputs; the rule below holds them at every commit. It also adds the host verb `reconcile_task` to the
verbs of "Fifteen verbs on one handle, split between the run and the host": it stands in `ledger/`, takes a
`TaskId`, returns `()`, takes no lease and reads no task row. With it the kernel holds twenty verbs, seventeen of
them with bodies, which amends the count of "Lease renewal, the work queue, the wake context and a cancel that
reaches the task tree". It settles the sentence of "The reference kernel's
verb bodies" that left an `Unknown` operation's settlement to package 4.

**The destination enforces the operation id as its key.** Within one destination store, for as long as it holds
the write, every `deliver` under one id leaves that one held write, and every successful `deliver` under the id
returns its receipt, across callers, handles and overlapping calls. A `deliver` under a held id with another
task or other valid payload bytes keeps the held write and, on success, returns its receipt; that difference
alone is no ground to refuse the call, and a port error can still keep the receipt from the caller. No input of
the id names a holder, so a holder that pauses between its dispatch mark and its send, and the successor that
takes the task over, both send under one id, and the key absorbs the later send. `dispatch` keeps its order of
mark, send and outcome, and gains no commit. The port's doc text states the scope and the window of the key,
and that a store releases no write. A store with a retention period is outside the port's contract until the
port states a retention window, which takes a ruling on the port's text with the declared window and a case
that the kernel does not send again for a row older than it.
Weighed against: a fence judged at the destination's acceptance. The token in `deliver` changes the port's
signature, and once the key holds, the token rejects nothing more.

- The fence orders commits on the record store by grant. It protects nothing at the destination. A holder whose
  token a later grant passed can still cause one `deliver` for each mark it committed, the outcome commit of
  that send, and a confirmation through the lookup of a send again; the gate's unit adds the fact commit of a
  `read`. The outcome commit of a send whose mark committed carries no fence,
  as a receipt carries none, so a lost lease does not stop it; where it finds a stored `Confirmed` or `Failed`,
  the state machine refuses the move and the stored row and its version stand.
- `conformance_shared(destination, other, to, payloads, observe, run)` beside `conformance`: in sequence, a
  write delivered through one handle is absent before, found and kept through the other, and a write that only
  `other` makes under a further id is absent before and found after through `destination`, so a handle whose
  `lookup` answers from its own deliveries alone fails in either place. Round 0 then has eight workers, four on
  each handle, retry the first id with different bytes from the original. Its known payload and receipt must
  survive every retry. Rounds 1 to 32 (`OVERLAPPED_IDS`, public beside `THREADS_PER_HANDLE`) each take a fresh
  id, which must hold no write before its race, so a second run whose race ids ignore `run` fails there. Eight
  threads, four on each handle, start behind one barrier and deliver under the id. Each handle's four threads
  use one payload. The two handles swap payloads from one id to the next. All eight get one receipt while the
  destination holds one write of one payload. One round's launch is the private function `race`, which takes a
  hook run before each spawn. A worker waits for its permit until all eight are spawned, so a failed spawn ends
  the round with no delivery and no worker left at the barrier; a unit test fails the fifth spawn and requires
  the round to end within 60 seconds with no `deliver` call, beside a control round of eight deliveries. Past the
  barrier each worker counts itself and yields until all eight have left it. A barrier releases its waiters
  one after another, so a worker released first can finish a short delivery before its peers return from the
  barrier; the count holds every worker until all have returned, which raises the rate at which the two
  handles' deliveries overlap. The scheduler still decides whether calls overlap inside the adapter, and no
  deterministic test holds the count: its effect is a rate. The ids differ
  by subject, since a finding's id leaves the task out, and the two handles deliver records of two tasks that
  serve one finding. The threads run inside the function through `std::thread::scope`, so every adapter's suite
  runs them; they are the first threads in the core's `src/`. The core's case passes the one in-memory value
  twice, since in-memory workers share one destination. `conformance` keeps its parameters and its rules. An
  adapter that checks the key and stores the write with no exclusion between the two turns the overlapping
  rule red only by chance; the pull request states the rate a scratch run saw, for a fault inside one handle
  and for a fault that only two handles show. On one CPU two deliveries overlap only where the scheduler
  preempts one inside its window, so the overlapping rule has its power on two CPUs or more.
- Both suite functions have cases of their own under `conformance::destination` in the core. A control
  destination keeps the key rule and carries one fault at a time. `conformance` passes it with no fault and
  stops at each of two faults: a `lookup` that finds no write, and a second write stored under a held id.
  `conformance_shared` passes it with no fault and stops at five faults, each keyed on the delivering thread so
  that it turns its own assertion red on every schedule and on one CPU: a retry from another thread that
  replaces the held payload, a retry that returns another receipt, a second write stored during a race, a
  receipt of its own returned during a race, and a `lookup` that misses a write a worker made. It also stops at
  two independent stores, at the peer lookup, and at a first handle whose `lookup` sees only its own
  deliveries, at the reverse lookup. A recording pair of handles over one in-memory
  store lists the `deliver` calls of `conformance_shared`: one on each handle in sequence, one on `other` for
  the reverse id, eight retries, then eight for each of 32 further ids. Each handle uses one payload per id and
  swaps payloads with its peer
  at the next id. Each record names its handle's task and the hash of its payload. The in-memory case runs both
  suites a second time over one destination id, each under a run of its own, which holds the ids of two runs
  apart. The start barrier and the count behind it change how often two deliveries overlap and leave the calls
  as they are, so their effect is a rate, measured in a scratch run and stated in the pull request.

**`Unknown` is a state, and a successor reconciles first.** `dispatch` returns the state its outcome commit left
stored: `Unknown` for the call that first meets an outcome it cannot establish, and `Confirmed` where a receipt
landed during the send. An attempt of `dispatch` that reads the operation `Unknown` makes no further destination
call and returns `OutcomeUnknown`; an earlier attempt of the same call can already have looked up a `Dispatched`
operation before its mark lost a conflict to a peer that stored `Unknown`. A `Dispatched` operation with no
write is sent again only after a lookup that finds none, under
a current lease and where the publish check admits it. `Failed` is stored only for a definite refusal of a first
send whose mark's version still stands, and has no edge out. "Never sent again" is a rule over calls: a
`deliver` whose mark committed while the operation was `Dispatched` can still arrive after another handle stored
`Unknown` or `Confirmed`, and the key absorbs it. A state-only answer, `OutcomeUnknown` included, needs no version budget and holds at the largest version.
Nothing but evidence ends an `Unknown` operation: the task
continues other work, parks behind a wait due at its next reconcile, and ends by `cancel_task`; a late write
confirms on the next reconcile. The reason is the sealed case `i2::kill_around_accept_never_duplicates`, which
forbids any send from `Unknown`. This is the working answer to OQ3 of the specification of tasks, ledger and
gate, which stays open with the lead for the first real destination.

`dispatch` keeps its body and answers in this order: `NotFound` for an absent task; `TaskCancelled`; the fence
(`NotLeased`, `LeaseLost`); `NotFound` for an absent operation; `WrongTask`; the state-only answer, which holds
only while the task's version stands, where `Unknown` gives `OutcomeUnknown` and `Confirmed` and `Failed` return
the state; `Denied(Publish)` from the publish check, where a denial and the lookup of a send again rest on rows
whose versions held when read again, and a granted first send rests its grant on the mark's version checks of the
task, each scope of the chain and the operation; for a send again, the lookup, where a held write's confirmation
takes one store version and answers `OutOfRange` at the largest; `OutOfRange` for a send with fewer than three
store versions left; `PayloadMissing`; the mark, the send and the outcome commit. A send again's lookup thus comes before its mark, a held write found by that lookup
is confirmed with no mark and no send, and every `deliver` follows a committed fenced mark of its own call. The
rustdoc of `dispatch` and the crate's summary of the verbs state the mark before "the destination call"; that
call is `deliver`. When `deliver` returns `Unavailable`, `dispatch` returns that error without an
outcome commit. The mark stays `Dispatched` unless another writer changed it. A peer's confirmation stands.
`delivery_outcome` classifies the destination's answer: `Unavailable` becomes the call's error with no outcome
commit, `Refused` is a definite refusal of this delivery, and every other kind, one the core adds later
included, leaves this delivery's outcome unknown.

`reconcile_task(task)` pages `records_with` over `OperationTask` of the task to the end, retaining only the ids
it reads as `Dispatched` or `Unknown`. This bounds temporary storage to one page plus the open ids even when a
task has a long history of settled operations. In ascending id order it calls `reconcile`: one lookup, and a held write
confirms the operation with its receipt; `reconcile` reads the row again, so a row settled since the index read
takes no lookup. It never sends, takes no lease, reads no task row and returns
`Ok` for a task that holds no operation or is absent. A failed index read, row read, lookup or outcome commit
ends the call with `Unavailable`, and the confirmations stored before it stand; after `Unavailable` from an
outcome commit, that row's confirmation may or may not be stored, since a commit that reports `Unavailable` may
have applied. An outcome commit that conflicts through every attempt ends it with `Contended`; a row that
another handle settled first, before or during the walk's own commit, keeps its stored state and is no error.
Each index page is a read of its own, so `Ok` means the pass over the rows those pages held is complete, and a
row whose lookup found no write stays open. `reconcile_task` joins `intake`, `cancel_task` and `dispatch` in
the list of "The reference kernel's verb bodies" of verbs that commit in phases: each confirmation is a commit
of its own, and an error keeps the confirmations before it. The host calls it after `claim` and before it
hands the run its context; no verb checks that order, and a
host that skips it shows its run `Unknown` where `Confirmed` was knowable. It calls no `scan`.

Two limits stand. An operation of one finding that another task holds is not listed by the requester's
`reconcile_task` and answers `WrongTask` at the requester's `dispatch`, so no write is doubled. `record_receipt`
stores the receipt its caller passes, with no lookup, when it confirms a `Dispatched` or `Unknown` operation; on
a `Confirmed` one it returns `Confirmed` and keeps the stored receipt and version. The host passes only a receipt
the destination issued for that operation id: `Confirmed` has no edge out, so a wrong receipt stays.

**One operation id at every commit.** An operation's id never changes between two states. It has the five inputs
of the earlier entry: two effect kinds at one task and destination are two ids, and two tasks of one compartment
that serve one finding share one operation for a kind and a destination. No verb changes a task's scope,
compartment or `serves`. The kernel's cases check the rule on every stored operation after each commit of every
handle they build, with each expected id derived in the test from the fixture's own values. A refusal inside
`plan_effect` was weighed and left out: both of its callers load the row by the id they derive, so no other id
reaches it.
