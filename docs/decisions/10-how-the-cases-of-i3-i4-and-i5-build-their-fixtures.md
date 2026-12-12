# How the cases of I3, I4 and I5 build their fixtures
Area: Invariant tests

The ten cases of part two reuse part one's helpers and add builders for scope chains, facts, notes and delegated
tasks; each record a builder makes is one store commit through the setup handle. Each choice below reads a rule of
decision 8 or a fixture condition of the ticket, so none asks more of a kernel than the specification does.

- **I3.** "Readable before registration" means two reads: the observer reads the completion `Pending` and
  unbound, and the task's own `read` of it is admitted. Every `bind` of a correlated completion starts no task:
  before registration it returns none and leaves every task as it was, and a completion of another correlation id
  binds to nothing while a wait is open; after registration the matching completion binds to the wait's task and
  stays `Pending` until its settlement. In the "before" variants two completions of other correlation ids stand
  beside the matching one, with the host's clock moved a millisecond between the three intakes, and in the
  "after" variant one stands before the registration; each registration leaves them as they were. On a drawn half
  of the seeds a "before" registration is a `commit_step` that carries the wait and ends `Continue`, since a park
  needs an open wait, and the task stays `Running`; the "after" variant registers through `register_wait` on
  every seed, and on a drawn half of the seeds a `Continue` step then opens a second wait on a fresh correlation
  id while the other completion is pending: the new wait reads `Open`, the task stays `Running` and the other
  completion keeps its record and store version across the step. Every check of a wait also compares its deadline with the one the fixture requested. OQ2 leaves
  open what happens to a completion that a racing registration left pending, and in which status a completion
  ends that settles no wait; no case asserts either. In the "settled before registration" variant the
  completion's `settle_wait` returns `NotRegistered` and settles no wait, the case reads it `Pending` before
  registration as decision 11's row requires, and the completion settles the wait at registration, where the case
  asserts `Handled`. `first_settlement_wins` holds its six orders in one table with the state the first settlement
  stores, puts the store's clock exactly at the deadline or past it, and compares the wait's record and store
  version after each later attempt; its task parks on the open wait first, so a first completion or timeout also
  wakes it to `Pending`, and a winning completion reads `Handled` right after its settlement, before any later
  attempt. Decision 8 makes a matching registration and a settlement each one commit, so the matching
  registration of the "before" variants, the settlement of the "after" variant, whose task is `Running`, and a
  first completion or timeout of `first_settlement_wins`, whose task is `Waiting`, use the shared kill sweep.
  Its clean run counts the worker's commits; each cut replays the same schedule on fresh ports. An interrupted
  call must preserve the observer's pre-call records and their versions. A successor recovers from the stored
  records, so a partial commit cannot disappear behind a successful retry. A losing settlement after cancellation
  must also leave the task cancelled. A cancel commits the task before its waits, so no cut sweep judges it.
  A second running task holds an open wait whose correlation id can sort before or after the settled wait's.
  Its task and wait keep their records and store versions across every attempt. In `takeover_settles_same_wait_once` the successor finds the wait by a scan of its own store
  handle, which must match the observer's, reads it through its own kernel and settles it. Where it claims first,
  the open wait's record and store version hold across the claim and across a `register_wait` that returns
  `Open`; where it settles first, the settled wait's record and store version hold across the claim. It then
  settles again with the same completion and registers again through `register_wait`, with the requested deadline
  or a later one, and each of those calls leaves every record and store version as it was. On a drawn half of the
  seeds it also registers again through a `Continue` step, which leaves every record but the task's as it was.
- **I4.** The fixture's root scope is granted the case's full authority by a commit that raises its goal version.
  A delegated scope stands in the fixture's compartment. The revoked fact and the control fact each stand in a
  compartment bounded by a root scope of its own; every other cited record stands in the fixture's compartment.
  Every narrowed authority is built from `Authority::empty()`. The direct case's actor sits three delegations
  below the root, and its three bystanders stand in scopes under levels 0 to 2, beside the next level down; a
  table in the file gives which of them reads after each level's narrowing. In the delegated case every task of
  the chain reads the fact, and every task at or below the narrowed scope is denied. Two ancestors then hold
  overlapping read sets: the leaf reads their shared compartment and is denied each compartment granted by
  just one of them. Each note in a chain has one to four citations. The next note, where present, occupies one
  of those slots. When another slot is available, some schedules also cite a side note containing a claim in
  the reader's compartment. After revocation, the first read targets the outermost note, before a direct read
  can reveal the fact's denial. The note that cites the fact and every note above it are denied; the notes
  below it and the control chain of the same shape remain readable. A nested chain of three notes, with its own
  control chain, stands on every seed: its middle note cites a readable side note and the last note, which cites
  the fact, and a draw places the side note before or after the last note among the citations and mints it
  before or after the last note, so it sorts before or after it by key. After revocation all three notes of the
  nested chain are denied. A denied publish leaves the operation's record and
  its store version as they were, since decision 8 checks the publish set before the dispatch mark. Where the
  actor's own scope is narrowed, the second task is the actor's delegator in the parent scope, which serves the
  same finding in the same compartment; its request moves the intended operation to its own task, scope and bytes
  and sends nothing, and its dispatch delivers those bytes.
- **I5.** An `intake_health` answer is judged by its six fields and the whole stored failure beside its time, and
  the call applies no commit on the polling handle and leaves the observer's snapshot as it was. The burst's first
  intake call takes at most half of the bundles, so at least two calls store events at two store times; a wave
  ends only at its last push. Each call's stored and duplicate counts must account for the push prefix it
  consumed, so a later empty poll cannot make up an earlier duplicate count. Around every successful intake call
  of the three cases, and of the completions of I3, the observer's event rows show each earlier event at its
  store version and one new event for each key the consumed deliveries hold for the first time, from the source,
  at the store's time, under exactly the ids the call returned; a failed read leaves every event row as it was.
  Each distinct bundle has an
  event from the registered source, with the pushed bytes in the blob store and the store time of its intake
  call. The worker handles all but the last event and the host reads `Busy` with one pending. Binding that
  event preserves its pending count and oldest time until the handling step. The quiet case registers a
  second source with one pending event of its own. It reads the fixture's source at the staleness bound
  from the cursor's creation and one millisecond past it, then resumes good checks. A failed empty read
  shows `Unreadable` with zero pending; a successful empty read clears the failure. In the unreadable case
  the second source holds the oldest pending event. The fixture's source takes in a first batch on a good
  check. Each failed read leaves the stored events and their versions as
  they were, and the good read keeps them and adds the held-back ones. With a failure stored on the second source
  only, both sources are polled at the same store time: the peer reads `Unreadable` with its own evidence,
  and the fixture's source reads `Busy` with no failure. The interval accounts for the peer's earlier good
  check, so every failed read falls within its own source's staleness bound. The fixture's source then reads
  `Stale` one millisecond past the bound from its good read, with the same backlog.
- **Later rules.** The integrity specification (#23) adds invariant 7 and asks the sealed cases to meet three
  conditions. A task is exposed (its decision 2) once it took in an untrusted item: an event bound to it, a
  completion that settled its wait and that `read` served it, or a note over an event that `read` served it;
  whether exposure passes to a child task is open (its OQ3). `dispatch` refuses a send by an exposed task that
  `read` served a private compartment's record (its decision 2), and `read` refuses to a task of a sibling project
  a `Claimed` claim with `untrusted_origin` true and a note whose citations reach it (its decision 4). The file
  meets the three conditions: every claim it builds has `untrusted_origin` false; no task that reads a record of
  another compartment dispatches to `Confirmed`; and no assertion compares a commit count, a record count or the
  records of a kind across a `read`. How the host records what a task took in and read belongs to the gate's
  package (its OQ3), and a `read` may commit such a record. Across reads the cases compare only named records with
  their store versions, among them the delegated task's own scope, so a `read` that commits records no case names
  leaves every case's result as it is.
