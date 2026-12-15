# Connection is the thirteenth record kind, with the code 13
Area: Stored form

`Connection`, in `crates/tod-core/src/records/connection.rs`, describes one installation or account of a connector.
It is the third auxiliary record beside `SourceCursor` and `Note`, and it keeps the plain form of the other records:
field lines alone in the struct body and, at level 1, the four common fields last. Its eleven fields, in order:

- `id: ConnectionId`, the label the host gives, which keys the record; a renamed installation is another connection.
- `connector: ConnectorName` and `connector_version: ConnectorVersion`, the connector's name and version.
- `manifest: ContentHash`, the hash of the admitted manifest's bytes, which the writer of "A writer stores the two
  connections and their manifests" (`192-a-writer-stores-the-two-connections-and-their-manifests.md`) puts in the
  blob store under the record's compartment.
- `definition: Option<ContentHash>`, the hash of what the connector reads from its system and the owner admits. On an
  `Admitted` record, `None` says that the manifest holds every definition.
- `credentials: Vec<CredentialRef>`, the names the host resolves in the record's scope, kept in their order and with
  their repeats. Whoever builds a record puts no secret's bytes there.
- `state: ConnectionState`.
- `scope`, `compartment`, `created_at` and `schema_version`, the common fields; the scope and compartment bindings
  are the record's own.

`ConnectionState` holds `Proposed`, `Admitted`, `Suspended` and `Revoked`, stored as the numbers 0 to 3 in that order;
a reader refuses 4 with `InvalidValue`, and a later state is appended, with no raise until the end event named below and
with a raise of `Connection`'s level after it. It derives `Debug`, `Clone`, `Copy`,
`PartialEq`, `Eq` and `Hash`, as its siblings do, and it stands in a file of its own, so the file of the other state
enums, which a Kani harness's subject list names, keeps every line. No code of this change reads the state, and the
record has no well-formedness check: every state, with or without a definition and credentials, and every move
between states under a version expectation, is storable. The state machine is the connector host's package's. Three
labels join the label types, in the one label form of 1 to 64 bytes of the label alphabet: `ConnectorName`,
`ConnectorVersion` and `CredentialRef`.

`Connection::new(id, connector, connector_version, manifest, scope, compartment, created_at)` gives a `Proposed`
record with no definition and no credential at level 1, and checks nothing, by the rule of "What a record's
constructor takes" (`4-what-a-record-s-constructor-takes.md`): a state starts at its first value, and an option and a
list start empty. Its two goldens are `connection_plain`, the record as `new` builds it, 93 bytes, and
`connection_full`, `Admitted` with a definition and two credentials, 150 bytes; each state has a golden of its own.
The 92 and 138 bytes of the specification's table C3 are a scratch build's readings for its own sample labels.

## The kind and its key

`Key::Connection(ConnectionId)`, `Record::Connection` and `RecordKind::Connection` are each the last variant, behind
`Spend`, so the order of the existing kinds stays as it is, and `RecordKind::ALL` holds thirteen kinds.
`RecordKind::code` gives `Connection` the code 13, the next unused code on this change's base. `Key::Connection` is
`Key`'s thirteenth variant, whose serde variant index is 12 (`0c`). Its key bytes are the label's text, which sorts
bytewise as `Key` sorts, and `Key::from_bytes` refuses with `NotAKey(Connection)` bytes that fail UTF-8 decoding or
`ConnectionId::new`: an empty text, a text of 65 bytes and a byte outside the label alphabet, such as the upper-case
letter of `Intake`. `index_entries` gives a connection no entry in any state, so no indexed read matches it, and the
SQLite store's one table holds the kind under its code with no layout step.

The kind's first shape is its level 1, and it joins with no raise of any level, under clause (c) of the end event in
"Each record kind has its own stored-form level" (`190-each-record-kind-has-its-own-stored-form-level.md`): a new kind
enters at level 1, and the store's form level stays 2. A binary of form level 2 built before the kind opens a store
that holds connection rows and reads no row of the kind, since no kind of that binary has the code 13; a binary of form
level 1 refuses the store by its `meta` row, as it refuses any store at level 2. `Key` is a stored type: a note's
`sources` and a trace entry's `cause` and `inputs` hold keys, so the new variant widens what those fields accept, and a
binary of form level 2 built before the kind reads a note or a trace entry that cites a connection as damage
(`InvalidValue`). No writer of this change puts such a key in a note or a trace entry. A connection starts no causal
path: `starts_a_path` in `crates/tod-core/src/predicates/path.rs`, the rule of
`191-the-walk-of-a-trace-entry-s-causal-path-and-the-failing-case.md` that lists every `RecordKind`, answers `false`
for `Connection` as for `Spend` and the ten other kinds beside `Event`, so `causal_root` answers `NoRootKind` at an
entry whose cause names a stored connection. After the end event, what a new
variant of `Key` costs the kinds that hold keys is the decision panel's answer to the specification's question Q15.
This entry decides that a new state of `ConnectionState` after that event raises `Connection`'s level, since the event
ends clause (c) and a reader would otherwise take the new state's body as damage. This entry records no deployment.

The case `each_label_type_reads_its_39_bytes_and_refuses_every_other_ascii_byte`, which "Each record kind has its own
stored-form level" pins, gains rows for the three new labels alone. No type that a frozen copy of
`crates/tod-core/src/records/form/level_1.rs` names changes, so no frozen copy takes a copy of its own of a type.

The kernel's gate answers for a connection as for a scope: its compartment is its own `compartment` field, and it is
neither untrusted nor flagged. By the gate's standing rule a read of a stored connection is then served to a run
whose scope chain reads its compartment, and a read of the reader's home compartment commits no fact. Whether such a
read marks the reader as exposed waits for the connector host's package. No kernel verb puts a connection.

The gate's answer holds in every state, with or without a definition and credentials, and for a connection of any
scope. The kernel's case of reads that commit nothing serves,
among its home rows, a connection in each of the four states that holds a definition and a credential, and the
case of the private compartments serves a connection of another scope in the reader's home compartment and one in a
compartment two projects read. The case of the kinds a verb puts sweeps the verbs of its list; the kernel's trace
write stands outside that list, so no case holds the trace write to its one put.

The suite's two fixtures and its two left-out states are what store each of the four states and each lossy field
on both adapters, so the suite's own case has a control for each: a store under `Fault::ConnectionLoses` keeps a
connection put as `Revoked` as `Suspended`, as `Suspended` as `Admitted`, as `Admitted` as `Proposed` or as
`Proposed` as `Admitted`, drops its definition, drops a repeated credential, sorts its credentials, or cuts its
connector, its version or a credential to 63 bytes, and the first suite fails on each. A fixture that left one of
these out would pass such a store, and its control then fails.

## Sentences that stand here alone

The builders' comment check refused five wordings of each of these rustdoc sentences, so each stands here alone: that
`Key` has thirteen variants, one for each record kind (`records/key.rs`); that the records module exports the
thirteen record types and `Key`, each with public fields (`records/mod.rs`, whose paragraph that counted twelve is
removed; the rules it named stand on `Scope::is_well_formed`, `Task::is_well_formed` and `Spend`); that
`Key::to_bytes` gives the bytes both stores order a kind's keys by, a minted id's 16 bytes, most significant first,
an operation id's 32 bytes, or the text of a source or a connection, and that within one kind bytewise order equals
the order of `Key`; and that `Key::from_bytes` returns `NotAKey` for a minted id of a length other than 16 bytes, an
operation id of a length other than 32 bytes, source bytes that fail UTF-8 decoding or `SourceId::new`, and
connection bytes that fail UTF-8 decoding or `ConnectionId::new`. The check refused the kind-neutral wordings of the
two methods' docs as well, so neither method carries a doc line, and no rustdoc presents the list of the earlier
kinds as the whole list; the doc of `FormError::NotAKey` says that its `RecordKind` identifies the key format
`Key::from_bytes` expected. The meanings of the record's fields and of its states stand in the list above for the
same reason. `Connection`'s doc line says that a serialized connection identifies credentials solely by reference,
and `ConnectionState`'s that each connection has its own admission state; each type keeps its serde derive on an
attribute line of its own above its doc, by "Constrained types decode through their checks"
(`34-constrained-types-decode-through-their-checks.md`). The doc of `bystanders` in
`crates/tod-kernel/tests/verbs.rs` lists the rows it puts for each `n` and leaves out the three rows it puts once,
the stranger's task, the scope's spend and the connection, since the check refused each wording that names them.
The module line of `crates/tod/src/lib.rs` names when `connections` builds; the line that would name what it does
stands in "A writer stores the two connections and their manifests"
(`192-a-writer-stores-the-two-connections-and-their-manifests.md`).

## The sentences this entry replaces

Each sentence below stands as it reads on this change's base, and the rest of each entry stands.

- "`RecordKind::code` gives the kinds the codes 1 to 11 in the order `Scope`, `Event`, `Task`, `Wait`, `Operation`,
  `TraceEntry`, `Subject`, `Link`, `Claim`, `SourceCursor`, `Note`" (`34-kind-codes-key-bytes-and-delivery-bytes.md`),
  to which "Spend is the twelfth record kind, with the code 12"
  (`79-spend-is-the-twelfth-record-kind-with-the-code-12.md`) added `Spend` with 12: the codes are now 1 to 13, with
  `Spend` at 12 and `Connection` at 13. In the same entry, "`Key::to_bytes` gives the identity's raw bytes, 16 for a
  minted id, most significant byte first, 32 for an operation id and the text's bytes for a source": a connection's
  key bytes are its label's text too.
- "`Key`, in `records/key.rs`, has one variant for each of the eleven records, in the order of the nine and then the
  two" (`4-two-auxiliary-records-and-key.md`): `Key` has one variant for each of the thirteen records, in the order
  of the nine, the two, `Spend` and `Connection`.
- "Each of the eleven records has `new`" and "so that all eleven take their fields the same way"
  (`4-what-a-record-s-constructor-takes.md`): thirteen records, and the table gains the rows `Spend`: `scope`,
  `compartment`, `created_at`; and `Connection`: `id`, `connector`, `connector_version`, `manifest`, `scope`,
  `compartment`, `created_at`.
- "Records cross the port as `Record`, one variant for each of the nine records and the two auxiliary ones, and
  `RecordKind` names the eleven kinds in `Key`'s order"
  (`5-the-record-store-has-four-methods-and-one-batch-commit.md`): one variant for each of the nine records, the
  three auxiliary ones and `Spend`, and `RecordKind` names the thirteen kinds in `Key`'s order.
- "The layout's first step makes one `record` table for all eleven kinds"
  (`36-one-table-for-all-kinds-with-index-columns.md`): the table holds all thirteen kinds, the two later ones with no
  layout step.
- The sentence of "A stored body is a tag and the record's struct"
  (`34-a-stored-body-is-a-tag-and-the-record-s-struct.md`) that the level "serves all eleven kinds" was replaced by
  `190-each-record-kind-has-its-own-stored-form-level.md`. In that entry, "The lossy writer's cases hold seven lists
  of the eleven kinds, `inputs` among them" now reads nine lists of the thirteen kinds: `Spend`'s `holds` and
  `Connection`'s `credentials` join them. Its sentence "The count of kinds on this change's base is eleven" states its
  own base and stands.
- "`Key::Spend`, `Record::Spend` and `RecordKind::Spend` are each the last variant" and "`RecordKind::ALL` holds
  twelve kinds" (`79-spend-is-the-twelfth-record-kind-with-the-code-12.md`): `Connection` stands behind `Spend`, and
  `ALL` holds thirteen kinds. The golden table now holds 25 bodies: the 23 of its base and the two of `Connection`.
- "Nine records, one of each kind that an id keys, share their id bits and land one by one, in key order and in
  reverse, each key read as empty until its own put" (`5-the-suite-s-fixtures-hold-what-a-lossy-store-would-change.md`),
  whose count stood at ten in the suite on this change's base: ten records, one of each kind a minted id keys, share
  their id bits, and a source cursor and a connection share one key text. All twelve land one by one, in key order
  and in reverse, each key read as empty until its own put, and each row reads back through `get` and its kind's
  scan at version 1. Then, in each order, the first of the two text rows takes a versioned put: it reads back at
  version 2, the other reads back at version 1, a check of each at its own version lands, and a check and a put at
  the other's version conflict. A fresh source cursor and connection of one text also land in one commit, and a
  check on a stored cursor lands beside the put of the connection of its text.
- "The five kind labels (`EventKind`, `TraceKind`, `SubjectKind`, `LinkKind`, `EffectKind`) are open sets behind one
  definition" (`3-labels-are-short-lowercase-names-text-types-are-opaque-bound.md`), to which
  `136-scope-gains-four-fields-in-its-level-1-shape.md` added `ScopeName` as a sixth label and
  `190-what-the-level-2-fields-of-event-and-traceentry-mean.md` four more: thirteen labels now stand behind the one
  definition, `ConnectorName`, `ConnectorVersion` and `CredentialRef` the last three.

One more sentence of the base counts the records, "a hand-written encoder for eleven records"
(`34-serde-and-postcard-join-blake3-in-the-core.md`). It gives the reason of its own time for a derived encoding, and
it stands.
