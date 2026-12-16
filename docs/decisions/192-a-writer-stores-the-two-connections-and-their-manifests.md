# A writer stores the two connections and their manifests
Area: Workspace

`tod::connections::store_admitted(records, blobs, scope, admitted)`, in `crates/tod/src/connections.rs`, stores a
list of admitted connections over the record store and blob store ports, in the pattern of the footprint's take-in
over two ports and of the kernel's trace write: the blob first, then the record that names its hash. The module
names `tod-core` and one constant of the kernel, and builds with both store features off. The function keeps no state
between calls and
answers the count of connection records it committed. `Admitted` is the plain value of an admitted connection: the
id, the connector's name and version and the manifest's text, and no list of credentials; the record's own
`credentials` field stays and is left empty. `INTAKE`, of the connector `intake-spool`, and `TRACKER`, of the
connector `tracker`, are the first deployment's two, each at version `1` with no credential and no definition.
`INTAKE` takes its id from `tod_kernel::INTAKE_CONNECTION`, the text `intake` that the kernel's intake stamps on every
event it creates, in the one line that "Intake stamps the intake connection on every event"
(`206-intake-stamps-the-intake-connection-on-every-event.md`) leaves to the later of that change and this one. Each
manifest is six lines of opaque UTF-8 text, 133 and 105 bytes, that nothing parses; each record holds its manifest's
hash, so a test compares each record whole. The record kind stands in "Connection is the thirteenth record kind, with
the code 13" (`192-connection-is-the-thirteenth-record-kind-with-the-code-13.md`).

## The order of its writes

1. It builds the three labels of every listed value before the first port call, so a value that is no label fails
   with `Error::Label` and no read or write. An empty list answers 0 with no port call.
2. It reads each key in list order, and where no key is absent it answers 0.
3. It puts the absent connections' manifests in list order under `CompartmentId::of(scope)`, which is also the
   records' compartment.
4. It reads the record store's clock once.
5. It commits the absent records in one transaction, each `Admitted` and each under `Expect::Absent`, with no check
   and no fence.

It reads no scope record. The list's precondition, distinct ids and at most `TRANSACTION_BOUND` (64) entries, stands
in the function's rustdoc. A list that breaks it can make the commit answer `Invalid` after the absent manifests are
put. A repeat recomputes its absent batch from fresh reads: where that batch is unchanged it fails the same way, and
where a peer has stored some of its keys meanwhile, or the extra entries are present keys, the call can succeed. The
sentences below on failures and repeats hold for a list that keeps the precondition.

For a key that is present it writes nothing and compares nothing. Each call decides each key from its own read of
that key's presence: it skips every present key, answers 0 where every listed key is present, and otherwise answers
the count of the absent records it committed. A success says that each listed key is present and nothing about what
a stored record holds, except for the records the same call wrote. A stored connection that differs from the listed
value in any field is left as stored, and the call answers as for an equal one. The writer never moves a stored
connection's state, and a release that changes a constant reaches no store that already holds the key. The
comparison of a stored connection with the listed value, and the error it returns, come with the first host binary
that calls the writer on a store it did not create.

## Its errors

Its error, `connections::Error`, names the failing step and carries what the port returned, with no retry:
`Label(TextError)` for a listed text that is no label, `Read(PortError)` for a `get` or the clock, `Blob(PortError)`
for a manifest's put and `Commit(CommitError)` for the commit. It derives `Debug`, `Clone`, `PartialEq` and `Eq`. Its
`Display` names the step and says the step returned an error, and its `source` returns the label's or the port's
error, so a reporter that follows `source` prints the cause once. The enum is closed, so the variant that the
comparison brings fails the build at each match.

After each error, the stores hold from this call alone (a payload of the same hash can stand from an earlier call or a
peer):

- after `Label`, nothing, since no port call ran;
- after `Read` from a `get`, nothing; after `Read` from the clock, the absent manifests;
- after `Blob`, the manifests put before the failed put and no record, since no commit ran; the failed put itself
  stored nothing of this call under `Unavailable` or `Refused`, and its payload may stand under `OutcomeUnknown` or a
  kind the caller does not know, which `crates/tod-core/src/port_error.rs` has a caller read as `OutcomeUnknown`;
- after `Commit(Unavailable)`, the absent manifests and either every record of the call or none;
- after `Commit(Conflict)`, the absent manifests and no record of the call; the named key holds a record that another
  commit stored, which leaves the other listed keys as they were, so a later call reads each key again;
- after `Commit(Invalid)`, the absent manifests and no record.

The commit holds no fence, so it answers no `Fenced`.

The sentences on failures and repeats hold for a pair whose blob store keeps each manifest from its acknowledged put
for as long as a record of the call can name its hash: a record committed, one in doubt after `Commit(Unavailable)`
that can land late, or one a repeat still commits. That holds across retries, reopens and restores of the same
logical pair, on new handles: the two stores of one `stores::create` and their later `stores::open`, or an in-memory
pair within one process. The writer reads no manifest of a present key, so it neither finds nor repairs a record
whose manifest the blob store lost; a pair that loses an acknowledged manifest leaves that record standing, and each
later call skips its key.

Under a process kill, every failure leaves a state from which a repeated call completes, since no error leaves a
record without its manifest: the commit's `Unavailable` is an unknown outcome on a durable store, with every record of
the call stored or none, and a conflict with a peer's commit leaves no record of the call standing. The repeat runs on
new handles: each on-disk adapter quarantines a handle at its first fault, in the sense each crate's docs give the
word (a busy start, a conflict and an invalid transaction quarantine nothing), and refuses every later commit or put
on it, and the in-memory store's kill refuses every later commit of the killed handle. An in-doubt commit can land
late, between a repeated call's read and its commit; that repeat then answers `Commit(Conflict)`, the store holds both
records, and a further call answers 0.

## After a blob error on disk

After an `Error::Blob` from the on-disk pair, the caller reads `FsBlobStore::fault` on the blob store's handle before
it drops the handle. The port's `PortErrorKind` alone names `Unavailable` for a busy start and for a quarantine, the
detail is text for a person to read, and an unset fault classifies nothing by itself. The caller takes one of three
arms from what it observes, and where it cannot tell two arms apart it takes the stricter one.

- The root. A fault at the step "sync the root" binds the caller to the duty that `crates/tod-blob-fs/src/lib.rs`
  states under "Order for callers": it puts nothing more under that root as it stands, through any handle, drops
  every handle and copies the store into a new directory in the order of that file's restore paragraph before it
  commits a record that names a payload put after the failure. A failed sync of the root, a failed open of the root's
  kept handle and the root's identity check of `160-the-blob-store-keeps-the-root-s-handle-and-compares-it-with.md`
  each report that step, so a caller that cannot tell a failed open from a failed sync by what it observes takes the
  duty. A new `open` of the same root, a later sync that passes and a repeat's later `Ok` each leave the duty standing.
  The root's parent is synced by `create` alone, so its failure is a failed `create`, under that file's sentence on a
  failed `create`. An engine error that reports a failed directory sync while a compartment's file is built names the
  build's step, and the caller takes it as a fault of the root.
- A compartment. A fault at "sync the compartment's log" or "sync the compartment's file", or an engine error at
  "commit the payload" answered `OutcomeUnknown`, leaves in doubt the bytes that sync covered, and a reopen, a later
  sync that passes, a read-back or a repeated put's `Ok` shows no sync of them, within the limits that file states for
  its log. The on-disk pair then stops meeting the pairing condition above for that compartment: before a call commits
  a record that names a payload of that compartment, the caller drops every handle and copies the store into a new
  directory in the order of the restore paragraph.
- No fault. A busy probe or `BEGIN` quarantines nothing, and a repeat after the lock clears completes. A failed step
  of the lazy open or of the build that is no failed sync answers `Unavailable` with no fault set, and it fails again
  on every repeat until its cause, such as exhausted space, is gone. A `Refused` put names a payload
  over the engine's length limit, which asks for a corrected input; a compartment's file that the checks refuse, whose
  detail starts "the compartment's file", which fails on every repeat until the file is repaired or the store
  restored; or a stored row under the manifest's hash that the engine cannot load under the connection's length limit,
  since the adapter's probe compares the stored cell before it checks the cell's type or length, which also fails on
  every repeat until the row is repaired.

## Its four states and the cases that reach them

The states are the write prefixes of `INTAKE` and then `TRACKER` on a pair that starts empty and that no other writer
touches: nothing stored; the first manifest; both manifests; both manifests and both records. A call of the two
constants from any of the four leaves the store in the last, and a call from the last applies no commit and changes
no stored byte. In `crates/tod/tests/connections.rs` the first case puts 0, 1 (`intake`'s) or 2 manifests by hand
ahead of one call, over the in-memory pair and over the on-disk pair, which starts the call from each of the first
three states, and its second call starts from the last. Each observation after a success scans every kind and finds
the two connections alone, each equal to a record built from the test's own literals, with its manifest read back by
the record's compartment and hash. In memory the second call runs with the handle's kill armed at its count of
applied commits, so a commit attempt of any outcome would fire the kill, and the case then fires it with a commit of
its own to show the kill was armed. The second case, in memory, reaches "both manifests" by the store's own kill of
the writer's first commit, and a call through a second handle completes from there with one commit.

In memory the writer's blob store is a wrapper of the test's own that passes each call on and logs it. The log of a
first call, of the killed call and of the call that completes it holds the put of `intake`'s manifest and then of
`tracker`'s, and no `get`, whatever was put by hand; the log of a repeat is empty. A third case stores a `Revoked`
`tracker` through a second handle ahead of one call: the call answers 1 in one commit, puts `intake`'s manifest
alone, stores `intake` `Admitted` and leaves the stored row as it stands at version 1, with no manifest of its own.
A fourth case lists, behind `INTAKE`, a value whose id, connector or version is no label: the call answers the label
step's error, its log is empty, it attempts no commit and no record is stored. A fifth case passes an empty list:
the call answers 0, its log is empty and it attempts no commit.

## The limit on disk

On the on-disk pair the cases observe by read-back and by bytes; they make no kill and no refusal. The order "every
manifest, then one commit" is observed in memory by the store's own kill. It holds on disk because the writer is one
code path over the two ports, in a module that names `tod-core` and one constant of the kernel, and because each
adapter's own kill case holds
its half: `a_kill_leaves_a_payload_whole_or_absent` of `crates/tod-blob-fs/tests/acceptance.rs` for a blob put, and
`step_commits_with_resume_state::kills_at_three_sites` of `crates/tod-store-sqlite/tests/acceptance.rs` for a commit.
No case observes a power loss, and no case makes a blob put, a `get` or the clock fail: that no error leaves a record
without its manifest rests, for `Error::Blob`, on the code's order alone. No case drives a commit that answers
`Conflict` or a commit that applies and answers `Unavailable`; those paths rest on the port's all-or-none commit and
`Expect::Absent` rules and on the writer's read of each key. The in-memory store's kill refuses every later commit of
its handle, so no case tells a writer that sends a refused commit a second time from one that returns it. The stored
row of the third case differs from its listed value in its state and its time; no case stores a row that differs in
another field. No case counts the record store's reads of a call, a key read ahead of a label's check and the clock
reads among them. The in-memory
clock stands still through a call; on disk both records of a call hold one time, which shows a read for each record
only where the system clock moves between the two reads, and shows nothing of a read whose result the writer drops.
The SQLite store offers no commit count and the package's stores take the system clock. So on disk, with every handle
dropped at each snapshot, the case asserts the answers 2 and 0; that the record store's directory holds its main file
alone and the blob store's directory its `LAYOUT` and the compartment's file alone, each a regular file; the bytes of
those three files across the repeat; every field of each record but `created_at`; and that both records hold one
`created_at`. The snapshots compare two closed states and show nothing of a write between them that left no trace.

## Who calls it

The module line of `crates/tod/src/lib.rs` says when `connections` builds. The line that would say what it does, that
`connections` stores admitted connections with their manifests over the record and blob store ports, stands here,
since the builders' comment check refused its wordings. The comment check refused each wording tried for these
rustdoc sentences of `crates/tod/src/connections.rs` too, so each stands here alone: the meaning of each variant of
`Error` (a text of an `Admitted` value fails its label check; a `get` or the clock read fails; a manifest's put
fails; the commit fails); the list of what the stores hold after each error, which stands above; a pointer from the
rustdoc's `# Errors` section to this file; and the retention of a manifest from its acknowledged put, which the
rustdoc's pairing sentence states as a record's lifetime and this file states above.

Nothing calls the function yet. Where the host calls the writer, and under which scope, is question Q14 of the
specification, decided with the first deployment's ticket. The footprint's routine makes its stores through the
adapters' `create` and never calls the writer, so the footprint writes no connection.
