# A writer stores the two connections and their manifests
Area: Workspace

`tod::connections::store_admitted(records, blobs, scope, admitted)`, in `crates/tod/src/connections.rs`, stores a
list of admitted connections over the record store and blob store ports, in the pattern of the footprint's take-in
over two ports and of the kernel's trace write: the blob first, then the record that names its hash. The module
names `tod-core` alone and builds with both store features off. The function keeps no state between calls and
answers the count of connection records it committed. `Admitted` is the plain value of an admitted connection: the
id, the connector's name and version and the manifest's text, and no list of credentials; the record's own
`credentials` field stays and is left empty. `INTAKE`, of the connector `intake-spool`, and `TRACKER`, of the
connector `tracker`, are the first deployment's two, each at version `1` with no credential and no definition. Each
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
put, and the same list then fails the same way on every repeat; where its extra entries are present keys, the call can
succeed. The sentences below on failures and repeats hold for a list that keeps the precondition.

For a key that is present it writes nothing and compares nothing. The writer reads a listed key for presence alone,
so a success says that each listed key is present and nothing about what a stored record holds, except for the
records the same call wrote. A stored connection that differs from the listed value in any field is left as stored,
and the call answers as for an equal one. The writer never moves a stored connection's state, and a release that
changes a constant reaches no store that already holds the key. The comparison of a stored connection with the
listed value, and the error it returns, come with the first host binary that calls the writer on a store it did not
create.

Its error, `connections::Error`, names the failing step and carries what the port returned, with no retry:
`Label(TextError)` for a listed text that is no label, `Read(PortError)` for a `get` or the clock, `Blob(PortError)`
for a manifest's put and `Commit(CommitError)` for the commit. It derives `Debug`, `Clone`, `PartialEq` and `Eq`.
Under a process kill, every failure leaves a state from which a repeated call completes, since no error leaves a
record without its manifest: the commit's `Unavailable` is an unknown outcome on a durable store, with every record of
the call stored or none, and a conflict with a peer's commit leaves no record of the call standing. The repeat runs on
new handles: each on-disk adapter quarantines a handle at its first fault, in the sense each crate's docs give the
word (a busy start, a conflict and an invalid transaction quarantine nothing), and refuses every later commit or put
on it, and the in-memory store's kill refuses every later commit of the killed handle. After an `Error::Blob` from the
on-disk pair, the caller first meets the duty that `crates/tod-blob-fs/src/lib.rs` states
after a failed sync: it puts nothing more under that root as it stands and copies the store before it commits a
record that names a payload put after the failure, since a repeat's later `Ok` shows no sync of a manifest that a
failed sync left in doubt. An in-doubt commit can land late, between a repeated call's read and its commit; that
repeat then answers `Commit(Conflict)`, the store holds both records, and a further call answers 0.

## Its four states and the cases that reach them

The states are: nothing stored; the first manifest; both manifests; both manifests and both records. A call from any
of the four leaves the store in the last, and a call from the last applies no commit and changes no stored byte. In
`crates/tod/tests/connections.rs` the first case puts 0, 1 (`intake`'s) or 2 manifests by hand ahead of one call,
over the in-memory pair and over the on-disk pair, which starts the call from each of the first three states, and
its second call starts from the last. The second case, in memory, reaches "both manifests" by the store's own kill of
the writer's first commit, and a call through a second handle completes from there with one commit.

## The limit on disk

On the on-disk pair the cases observe by read-back and by bytes; they make no kill and no refusal. The order "every
manifest, then one commit" is observed in memory by the store's own kill. It holds on disk because the writer is one
code path over the two ports, in a module that names `tod-core` alone, and because each adapter's own kill case holds
its half: `a_kill_leaves_a_payload_whole_or_absent` of `crates/tod-blob-fs/tests/acceptance.rs` for a blob put, and
`step_commits_with_resume_state::kills_at_three_sites` of `crates/tod-store-sqlite/tests/acceptance.rs` for a commit.
No case observes a power loss, and no case makes a blob put, a `get` or the clock fail: that no error leaves a record
without its manifest rests, for `Error::Blob`, on the code's order alone. The in-memory clock stands still through a
call, so the one clock read of a call is observed on disk alone, where both records of a call hold one time, and only
where the system clock moves between two reads. The SQLite store offers no commit count and the package's stores
take the system clock, so on disk the case asserts the answers 2 and 0, the names and bytes of the store files across
the repeat, each field of each record but `created_at`, and that both records hold one `created_at`.

## Who calls it

The module line of `crates/tod/src/lib.rs` says when `connections` builds. The line that would say what it does, that
`connections` stores admitted connections with their manifests over the record and blob store ports, stands here,
since the builders' comment check refused its wordings.

Nothing calls the function yet. Where the host calls the writer, and under which scope, is question Q14 of the
specification, decided with the first deployment's ticket. The footprint's routine makes its stores through the
adapters' `create` and never calls the writer, so the footprint writes no connection.
