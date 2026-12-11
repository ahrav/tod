# Decisions

Each design decision of Tod's workspace stands here with its reason, under the area it belongs to, and enters in
the commit that makes it. A later change to a recorded decision adds a new entry that names the one it replaces
and says why.

## Workspace

### The toolchain is pinned to stable 1.100.1

`rust-toolchain.toml` pins the channel `1.100.1` with `clippy` and `rustfmt`. It is the stable release that the
aarch64 build host's toolchain image carries, as `rustc -vV` reports it (release 1.100.1, host
`aarch64-unknown-linux-gnu`), and it builds edition 2024 with resolver 3. A pinned release gives every gate run,
grader run and bench run the same compiler and the same lints; a move to a newer release is a new entry here.

### Four crates, each with its layer

The root is a virtual workspace with `members = ["crates/*"]`, resolver 3 and edition 2024, which each crate
takes from `[workspace.package]`, and `Cargo.lock` is committed. It holds four crates and no more, each with
`publish = false` and its layer as `layer` under `[package.metadata.tod]`:

| Crate | Layer | Role, filled by later tickets |
|---|---|---|
| `crates/tod-core` | `core` | record types, supporting types, port traits with their in-memory adapters and conformance suites, the invariants as pure functions |
| `crates/tod-kernel` | `core` | the kernel verbs over the core's ports |
| `crates/tod-sim` | `tool` | the deterministic simulation rig |
| `crates/tod` | `bin` | the `tod` binary and the bench targets of the six measures |

The grader and the measures find each role by its directory name, so exactly one directory name contains `core`,
one `kernel` and one `sim`. The kernel sits in the `core` layer because it does no I/O of its own: it reaches
time, randomness and storage through the core's ports, and the `core` layer is a peer layer, so the kernel may
depend on the core. A real adapter gets a crate of its own in the `adapter` layer when it is built. The three
libraries start empty and with no dependency, since `cargo machete` fails a declared dependency that no source
file uses.

### No license yet (OQ1)

The repository carries no license file and no `license` field, and every crate sets `publish = false`. This is
the working assumption held for the repository's owner, who chooses the license before a crate is published or
an outside contribution is accepted. `publish = false` also keeps the workspace's own crates out of the
dependency policy's license check, because that policy sets its private-crate setting to ignore unpublished
crates.

## Records

### `blake3` is the core's one dependency

`blake3` 1.8 (resolved 1.8.9) enters the core's `[dependencies]` with its default features off, to give the
content hash and the operation id one published, fast and well-tested digest; writing BLAKE3 in the workspace would
take far more than a hundred lines. `cargo tree -p tod-core -e normal,build` counts 7 crates under it on the aarch64
host (`arrayvec`, `cfg-if`, `constant_time_eq`, and the build dependencies `cc`, `find-msvc-tools`, `shlex`,
`rustversion`), and 8 on the x86 and x86_64 targets, where `cpufeatures` joins. The lock graph across every target
counts 9: it also holds `libc`, which no target selects on this path. Each is licensed
MIT, Apache-2.0 or CC0-1.0 among its choices (`blake3` itself is CC0-1.0 OR Apache-2.0 OR Apache-2.0 WITH
LLVM-exception), and `cargo deny check` under the campaign's policy reports advisories, bans, licenses and
sources ok. With default features off the crate builds without `std`; on aarch64 its build script compiles
NEON C code, so the build host needs a C compiler, which the first green gate run on the host shows (OQ4).

### Ids are 48 bits of time and 80 random bits, minted by a pure function

The eleven minted ids (`ScopeId`, `EventId`, `TaskId`, `RunId`, `TraceId`, `SubjectId`, `LinkId`, `ClaimId`,
`CorrelationId`, `WorkerId`, `NoteId`) are distinct types written once, by one `macro_rules!` definition in
`crates/tod-core/src/records/ids.rs`, since a record field's type text is a bare type name and an alias would not
keep them apart. Each holds a `u128`: milliseconds since the Unix epoch in the top 48 bits, then the low 80 bits
of a random draw. `Id::mint(at, draw)` takes the time reading and the draw as values, so the `Clock` and `Entropy`
ports feed it and the core reads neither itself. Ids of different milliseconds sort by time, since the time is
the more significant part; inside one millisecond the order is the draw's. The time is the minting caller's
reading, so id order is the order of those readings; a record's stored times, such as `created_at`, come from
the store's clock. The original range rule clamped a time past the 48-bit range to the largest prefix to avoid
wrapping. `to_bytes` gives the 16 bytes most significant first, so byte order equals id order.
`CompartmentId` holds the id of the scope that bounds it.

### Minting refuses a time outside the 48-bit range

This replaces the clamp in "Ids are 48 bits of time and 80 random bits, minted by a pure function". With the
same draw, the last representable millisecond and the next millisecond minted identical ids. `mint` returns
`None` for a time of 2^48 milliseconds or later, so ids minted at different milliseconds sort by time.

### Small values: time, money, counters and positions

The small value types hold a private number and are ordered where a later ticket compares them: `Timestamp`
(milliseconds since the epoch), `Cost` (billionths of a dollar), `Budget` (a cap in `Cost`), the three counters
`FencingToken` (from 0), `GoalVersion` (from 1) and `SchemaVersion` (from 1), and
`Position` (opaque to the kernel). The counters share one definition: `INITIAL` is the first value, `new`
refuses a value below it, and `successor` returns `None` at the largest value instead of wrapping, so a
successor is always greater. `FencingToken::new` therefore accepts every value; the shared `Option` keeps one
definition for the three. The type keeps no history: a stored counter rises because the writers that the
specification names (claim and cancel for the token, revocation for the goal version) store the successor
under the version they read. The original position rule used 0 for `Position::START` and let the adapter
construct a delivery position from any `u64`, including 0.

### Position zero is reserved for the start cursor

This replaces the position rule in "Small values: time, money, counters and positions". A first delivery at 0
compares equal to `START`, so a read after `START` skips it. `Position::new(0)` returns `None`. Adapters number
deliveries from 1 and decode a stored cursor of 0 as `START`.

### Labels are short lowercase names; text types are opaque bounded text

The five kind labels (`EventKind`, `TraceKind`, `SubjectKind`, `LinkKind`, `EffectKind`) are open sets behind one
definition in `crates/tod-core/src/records/text.rs`. `Kind::new(text)` accepts 1 to 64 bytes, each a lowercase
ASCII letter, a digit, `_`, `-` or `.`, and refuses anything else with `TextError::Empty`, `TooLong` or
`BadLabelByte`. Keeping labels to ASCII makes the lowercase rule exact, with no case or Unicode variants of one
label. Labels compare byte for byte, so `add-comment` and `add_comment` are two labels with two operation ids.
64 bytes holds a dotted name such as `ci.build_failed` with room to spare. A source's native kind that fails the
label rule is the source adapter's to map to a label; the adapter never drops the delivery for it.

The bounded text types stand behind a second definition. Each is opaque UTF-8 text of 1 to `MAX_LEN` bytes,
compared byte for byte with no normalization; `new` refuses empty text and text over the bound. A
`DestinationId` or a `SourceId` is therefore matched by its exact bytes: `tracker` and `Tracker` are two
destinations with two operation ids, and an adapter resolves the exact text it is given. Empty text is
refused because every one of them names or states something, and an empty name is a defect upstream. The
bounds, in bytes: 256 for the names and versions (`SourceId`, `DeliveryKey`, `DestinationId`, `ModelVersion`,
`InstructionVersion`, `CommitId`, `Alias`), which holds a commit hash, a model name or a short key; 1,024 for a
`Receipt`, a destination's own reference; 2,048 for a `Locator`, the address of bytes that can be fetched again,
which holds a long URL; 4,096 for a `Statement`, a claim's text. A longer value is refused. An adapter whose
native value is refused by a constructor, whether over its bound, empty or outside the label alphabet, maps it
to a valid value. A delivery that arrives without a key of its own has no native key to map: the intake
adapter takes its key from a value the source gives that one delivery on every read, or fails the read and
leaves the position and the acknowledgement where they stand, so two keyless deliveries never share a
`DeliveryId`. A key that the intake adapter takes for a delivery that carries none stands in the subset of valid
keys that "Adapter mappings reserve a separate namespace" reserves for mappings, and it never equals a literal key,
a mapped key or another delivery's taken key of its source, so `DeliveryId` dedupe never drops a distinct
delivery; the first intake adapter's ticket shows this by a test. The mapping keeps distinct native values of one
source distinct, a mapped value never equals a literal value or another mapped one, and the same native value
gives the same value on every read, after a restart and on every worker, so a repeated delivery reproduces its
`DeliveryId`. A destination adapter uses the same mapping for delivery and lookup. The adapter never truncates,
since a cut would merge distinct deliveries under `DeliveryId` dedupe. An intake adapter that cannot represent a
delivery fails the read: it never skips the delivery or reports a position past it. The mapping itself is the
adapter ticket's to choose. Two types join the ticket's list: `DeliveryKey`, the source's own key that `DeliveryId`
pairs with its `SourceId`, and `Locator`, the pointer half of `PayloadRef`.

### Adapter mappings reserve a separate namespace

This qualifies the mapping rule in "Labels are short lowercase names; text types are opaque bounded text".
An adapter that maps native values reserves a subset of valid outputs for mappings. It encodes literals in
that subset too, so a native delivery key equal to the mapped form of a longer key still gets a distinct
`DeliveryId`. A key that an intake adapter takes for a delivery that carries none stands in that subset as well,
and it never equals a literal key, a mapped key or another delivery's taken key of its source, so dedupe can never
drop a distinct delivery. The first intake adapter's ticket shows this by a test. The mapping must be stable
across workers and restarts and one-to-one over the supported native values. If the adapter cannot meet those
conditions within the bound, it fails the read without advancing or acknowledging the cursor.

### The state enums stay closed

The closed enums `WaitState`, `OperationState`, `ClaimState`, `TaskState`, `EventStatus` and `Origin`, and the
one-variant `Trigger` (`CompletionEvent`) and `CancelRule` (`WithTask`), stay exhaustive, so a new state fails
every match that does not handle it. `OperationState::Failed` stands for a definitive refusal of the write with
no effect; a decline on a condition that can pass is `Unavailable` and stays out of it, and an outcome that is
not established is `Unknown`. A `TaskState::Running` task's lease ends at `lease_expires_at`, judged by the
record store's clock, and a claim can take the task again after that.

### The operation id hashes four inputs and nothing else

`OperationId::derive(compartment, serves, kind, destination)` in `crates/tod-core/src/records/operation.rs` is the
BLAKE3 digest of an encoding that starts with a version byte (1) and then holds each of the four inputs as its
length in 8 little-endian bytes followed by its bytes: the compartment as its scope id's 16 bytes, the task's
`serves` value as a tag byte (0 for `Goal`, 1 for `Finding`, followed by the subject id's 16 bytes), the effect
kind's text and the destination's text. The length prefixes keep the inputs apart, so `("ab", "c")` and
`("a", "bc")` give different ids, and the version byte lets a later encoding take new ids without colliding with
these. The payload, the worker, the run, the attempt, the clock and every random draw are never inputs, so one
logical action keeps one id across attempts, replacement workers and new wordings (I2).

Requests with equal inputs are one operation for as long as its record stands: a second request returns the
existing id, and while the operation is `Intended` a later request replaces its task, its scope and its payload in
one put under the version it read; from the dispatch mark on the three are fixed. A caller that means a second action
on the same destination names it with a distinct `EffectKind`. `Serves::Goal` carries no scope, as the
specification fixes it, so the tasks of every scope inside one compartment that serve the goal share one id for
each kind and destination; a child scope inside its parent's compartment shares one operation record and one
destination key with its parent, and dispatch still checks the authority of the task that the operation names.
`digest_follows_the_recorded_encoding` pins the derivation half of that rule: the `Goal` field is the tag byte 0 alone, and no
scope id enters the digest beside the compartment's. Whether goal actions should be
apart per scope is a question for the lead, since it needs a fifth input. A later encoding version lands only
with a cutover that keeps one id for each logical action: every existing operation keeps its stored id for
dispatch, lookup and delivery, and writers of the old version are drained or fenced before a writer of the new
one admits a new id, so neither concurrent first requests nor a rollback give one action two ids. A new version
gives every action a new id, and a resend under it would bypass the destination's dedupe.

### Admission reuses stored operation ids across encoding versions

One logical action keeps one stored operation id across every encoding version of the id, on both paths that
create an operation, a request and a delegated task, and in both directions of a version change, an upgrade and a
rollback. Admission under any encoding version first looks for a stored operation of the same action under every
retained encoding version and reuses its id where it finds one, a confirmed operation included; only an action
with no stored operation takes an id in the admitting version. Two stored ids for one action must be impossible by
the store's own records, since a repeat under a second id would pass the destination's dedupe. The ticket that
builds a second encoding states how: what excludes overlapping admissions of one action under two versions, what a
writer fence is beyond the lease of one task, and which id an admission takes should two stored ids of one action
ever be found. Until that ticket, the workspace holds one encoding version, version 1, and nothing here builds a
second. An earlier form of this entry held a cutover procedure, a guard set of versions with a writer fence and a
drain, and review withdrew it for three gaps: a commit prepared before a version joined its writer's guard set
landed unguarded, the store's fence holds one task's lease and never a writer, and nothing said which id the next
request takes where two stored ids of one action are found.

### A goal-serving task's operation id takes the task's id

This replaces the shared goal rule of "The operation id hashes four inputs and nothing else" (commit `43ccd6e`):
the sentences there that the tasks of one compartment that serve the goal share one id for each kind and
destination, and that `digest_follows_the_recorded_encoding` pins the `Goal` field as the tag byte 0 alone. The
campaign's decision panel ruled it, 3 of 3, on review finding C30.

`OperationId::derive(compartment, task, serves, kind, destination)` takes five inputs: the compartment, the task's
id, the task's `serves` value, the effect kind and the destination. Where `serves` is `Goal`, the encoded field is
the goal tag byte (0) followed by the task id's 16 bytes. Where `serves` is `Finding(subject)`, the encoded field is
the finding tag byte (1) followed by the subject id's 16 bytes, as before, and the task's id stays out of the
digest, so two tasks that serve one finding keep one id for one kind and destination. `Serves::Goal` stays a unit
variant and `Task.serves: Serves` keeps its type. The payload, the worker, the run, the attempt, the time and every
random draw stay out, as before. The encoding's version stays 1, since no id of the earlier form was ever stored.
The rest of the earlier entry stands, and "Admission reuses stored operation ids across encoding versions" applies
to the five inputs.

The reason: the kernel gives each event with no correlation id and no subject a new task that serves its scope's
goal. Under the shared rule the tasks of unrelated events would share one operation for a kind and a destination,
and every write after the first would never be sent. A variant that names the scope leaves that collision inside
one scope. The task is the durable thing that tells such actions apart, and a takeover keeps the task, so the id
holds across attempts, replacement workers and new wording.

### What the other supporting values hold

`Serves` is `Goal` or `Finding(SubjectId)`. `EvidenceRef` is an `Event`, a `Trace` entry or a `Blob` by hash.
`PayloadRef` is `Stored(ContentHash)`, a blob of the blob store, or `Fetchable { locator, hash }`, bytes held
elsewhere with the hash that a fetch is checked against. `Authority` holds a read set of compartments and a
publish set of destinations as ordered sets, built from `Authority::empty()` by `with_read` and `with_publish`
and read by `can_read` and `can_publish`. Ordered sets make equality independent of the order and repetition of
grants, and their sorted order lets `Authority` derive `Hash`. A task's effective authority is the intersection
of these values from its scope to the root, which the kernel's read and dispatch compute (decision 8).
`IntakeFailure` holds the store's time of a failed read and the whole `PortError` the read returned, as the
ticket states, so the stored failure keeps its kind and its bounded detail. The stored code of each kind, and a
reader's handling of a code it does not know, belong to the first adapter that writes bytes.

### One port error, in its own module

`PortError` stands in `crates/tod-core/src/port_error.rs`, beside `records`. Every fallible port method returns it
except the record store's commit, which returns its `CommitError`; the record store's reads return it, so it
precedes every port. `Clock::now` and `Entropy::next_u128` return their value alone. It holds a `PortErrorKind`
and a detail for a person to read. Each kind is defined by what the adapter knows of the call's effect:
`Unavailable`, the adapter knows the call took no effect, because the port was not reached or declined it on a
condition that can pass, such as a rate limit; `Refused`, the adapter knows the call took no effect, because the
port rejected it definitively; `OutcomeUnknown`, the request may have left and no valid answer came back, as after
a lost response, a dropped request, a timeout or reset after sending, or a response that fails validation. On a
read, `OutcomeUnknown` is a failed read. The kind is `#[non_exhaustive]`, so the core can add a kind without
breaking a match in another crate. A caller outside the core that acts on a failed call treats a kind it does not
know as `OutcomeUnknown` on a call that writes, which keeps an unknown kind out of `Failed` (I2), and as a failed
read on a read; a test that expects one exact kind may still fail on any other.

`PortError::new` keeps a detail of up to 1,024 bytes whole and cuts a longer one at a character boundary,
ending it with `\u{2026}` within the bound, so the failure an intake cursor stores stays bounded, a reader sees
the cut, and the constructor never fails. The mark is a hint for a person: a complete detail can end with the
same character, and the two forms are not told apart. `Display` writes the kind as a phrase (`unavailable`,
`refused`, `outcome unknown`), then `": "` and the detail where the detail is not empty, with control
characters, the backslash, the Unicode line and paragraph separators and the bidirectional formatting
characters written as escapes, so a line feed and a literal backslash and `n` display apart; `detail()`
returns the detail as kept, unescaped. The escaping covers `Display` alone and can make its output longer than
1,024 bytes.

### The core forbids unsafe code

`crates/tod-core/src/lib.rs` carries `#![forbid(unsafe_code)]`. The core holds pure value types and functions,
so no part of it needs `unsafe`, and the attribute keeps it that way. It covers the code compiled as part of
`tod-core` alone: `blake3` and its native build keep their own `unsafe` code and checks. `tod-kernel`, the other
crate of the core layer, takes the same attribute with its first code.

### The nine records keep one plain form, frozen at the seal

`Scope`, `Event`, `Task`, `Wait`, `Operation`, `TraceEntry`, `Subject`, `Link` and `Claim` stand once each, in
`crates/tod-core/src/records/day_one.rs`, in one plain form: `pub struct Name {` on one line with no generic
parameter and no where clause, each field as `pub name: Type,` on a line of its own, nothing else inside the body,
and the derives (`Debug`, `Clone`, `PartialEq`, `Eq`) above the struct line. A field's type text is a bare type
name of the workspace, with `bool`, `Option<..>` and `Vec<..>` as the only std types, and no comma, module path or
alias. The campaign's grader reads the structs by text pattern and seals the name and the type text of every
field; after the seal a field changes only by a decision panel's ruling, and a record may gain a field only with
a default that every existing constructor assigns. Because a body holds no comment, the words on a record's fields
stand in the doc above its derive line, beside this file and the specification's decision 2. Every record holds the
four common fields `scope`, `compartment`, `created_at` and `schema_version` as its own fields, the `Scope` record
included. In each struct the record's own fields come first, in the specification's order, and the four common
fields last. No second `pub struct` of one of the nine names stands anywhere in the core's `src/`, comments
included, so a text search finds each record once.

### Four fields beyond the build plan's table

Four fields stand beyond the build plan's table, each read from the record by a verb or an invariant, so that a
successor works from the record alone: `Task.lease_expires_at`, the store's time after which another worker may
claim (I6); `Event.task`, the binding of an event to its task (I1); `Event.correlation_id`, by which a wait finds
a completion that arrived before it registered (I3); and `Operation.destination`, from which a successor
reconciles an operation without the request that made it (I2, I4). No other field is added.

### Two auxiliary records and `Key`

Two records stand beside the nine, in `crates/tod-core/src/records/auxiliary.rs`, in the same struct layout and
with the four common fields; `SourceCursor.stale_after_ms` is a `u64`, the one std number the specification gives
them. `SourceCursor` (`source`, `position`, `checked_at`, `last_failure`,
`stale_after_ms`) is one record for each source: it registers the source, gives the source's events their scope
and compartment, and carries the evidence of intake health, the store's time of the last good read, the last
failed read and the staleness bound in milliseconds. `Note` (`id`, `subjects`, `sources`, `body`) is a derived,
rebuildable record that lists the records it cites by key and holds the hash of its text; it authorizes nothing
by itself, and a read of it is checked against every record it cites and, through each cited note, every record
that note cites, to the note chain depth; an unresolved source or a chain past the depth denies the read. The grader does not seal them; the sealed
test file freezes what it uses of them.

`Key`, in `records/key.rs`, has one variant for each of the eleven records, in the order of the nine and then
the two, and each variant holds the record's identity: its id, a `Wait`'s correlation id, and a
`SourceCursor`'s source, since a source has one cursor. `Key` derives `Ord`, so keys order by record kind in the
order of the variants and then by identity, a total order the store's scans follow. It carries no
`#[non_exhaustive]`. When a new record kind is added, the compiler flags each match on `Key` that lists the
variants and has no catch-all arm; a match with a catch-all arm takes the new kind silently, so the core's own
matches on `Key` list the variants and use no catch-all arm. A new record kind takes a new variant at the end,
so the order of the existing kinds stays as it is. It stands here because `Note.sources` names it; `Record` and
`RecordKind` come with the record store.

### What a record's constructor takes

Each of the eleven records has `new`, which sets `schema_version` to `SchemaVersion::INITIAL` itself and takes
every other field except these: a field of type `Option<..>` or `Vec<..>` starts empty; a state or status field
starts at its first value (`TaskState::Pending`, `WaitState::Open`, `OperationState::Intended`,
`ClaimState::Claimed`, `EventStatus::Pending`); `fencing_token` starts at `FencingToken::INITIAL` and
`goal_version` at `GoalVersion::INITIAL`; a scope's own `scope` is its `id`; and a source cursor's `position` is
`Position::START`. A caller sets those fields through the public fields. Decision 3 of the specification says a
constructor takes the record's required fields; this rule makes "required" exact, because the seal freezes the
parameter lists that the sealed test file calls (`Scope`, `SourceCursor`, `Subject`, `Claim`, `Note` and `Task`)
and later tickets build against them. The parameters follow the struct's field order, so the record's own fields
come first and `scope`, `compartment` and `created_at` last:

| Record | `new` takes |
|---|---|
| `Scope` | `id`, `authority`, `budget`, `compartment`, `created_at` |
| `Event` | `id`, `delivery_id`, `kind`, `payload_hash`, `scope`, `compartment`, `created_at` |
| `Task` | `id`, `serves`, `scope`, `compartment`, `created_at` |
| `Wait` | `correlation_id`, `task`, `trigger`, `deadline`, `cancel_rule`, `scope`, `compartment`, `created_at` |
| `Operation` | `id`, `task`, `payload_hash`, `destination`, `scope`, `compartment`, `created_at` |
| `TraceEntry` | `id`, `task`, `run`, `kind`, `payload_ref`, `cost`, `scope`, `compartment`, `created_at` |
| `Subject` | `id`, `kind`, `scope`, `compartment`, `created_at` |
| `Link` | `id`, `from`, `to`, `kind`, `origin`, `scope`, `compartment`, `created_at` |
| `Claim` | `id`, `subject`, `statement`, `origin_run`, `untrusted_origin`, `scope`, `compartment`, `created_at` |
| `SourceCursor` | `source`, `stale_after_ms`, `scope`, `compartment`, `created_at` |
| `Note` | `id`, `body`, `scope`, `compartment`, `created_at` |

The four constructors over clippy's limit of seven arguments (`Wait`, `TraceEntry`, `Link`, `Claim`) carry
`#[allow(clippy::too_many_arguments)]`, as the ticket asks, so that all eleven take their fields the same way.
Of the four, the sealed file calls `Claim::new` alone, and a parameter struct for it would add a type the seal
would also freeze. A field added later gets a default that every existing constructor assigns, so no
parameter list changes. The constructors are plain functions, not `const fn`, so such a default may be a value that only a
runtime call builds, such as a checked label. `Scope::new` builds a root scope; a delegated scope is built by
the same call and then given its `parent`, the delegator's scope, through the public field. `Claim::new` takes
`untrusted_origin` as the `bool` the field holds, `true` for a claim drawn from untrusted input. A `Link` reads
"`from` `kind` `to`": a `caused_by` link from a failure to a change says the failure was caused by the change, and
`Link::new` takes `from` before `to`.

The two cross-field rules are pure methods, since the fields are public and a caller can break either:
`Scope::is_well_formed` holds when `scope` equals `id`, and `Task::is_well_formed` when `lease_holder` and
`lease_expires_at` are both set or both empty. A constructor's output passes both.

## Ports

### The record store has four methods and one batch commit

`RecordStore`, in `crates/tod-core/src/ports/record_store.rs`, has four methods: `now`, `get(key)`, `scan(kind)`
and `commit(transaction)`. `now` reads the store's own clock, which never goes back, and every time the kernel
stores comes from it. `get` returns the record under a key with its store version, or none; `scan` returns the
records of one kind in key order. The three reads return their value or a `PortError`, since a real store's read
can fail; `commit` returns its own result, `CommitError`, with `Conflict(key)`, `Fenced(task)`, `Invalid` and
`Unavailable`, marked `#[non_exhaustive]`. Records cross the port as `Record`, one variant for each of the nine
records and the two auxiliary ones, and `RecordKind` names the eleven kinds in `Key`'s order, listed in
`RecordKind::ALL`; both stay exhaustive. The store version rides in `Versioned`, read by `record()` and `version()`, so the sealed structs
carry no store field.

A `Transaction` is built from `Transaction::new()` by `check(key, expect)`, `fence(task, token)` and
`put(record, expect)`, and read by `guards()` and `puts()`, so no caller writes a struct literal. A put derives
its key from its record. One commit judges every guard and put against the state before it: an invalid
transaction is `Invalid`; then the guards in list order, then each put's expectation in list order; the first
failure is the result and nothing applies. `Expect::Absent` holds for an empty key and `Expect::Version(n)` for a
key at version `n`; a `Fence` holds when the task exists and its `fencing_token` equals the token. A put under
`Absent` stores version 1 and under `Version(n)` version `n + 1`; `Expect::next` gives that version, and a put
under `Version(u64::MAX)` conflicts, so a version always rises. `Transaction::is_valid` refuses more than
`TRANSACTION_BOUND` (64) guards and puts together, two puts on one key and a check on a key the same transaction
puts, and an adapter calls it rather than restating the rule. Validity is judged first because an invalid
transaction has no meaning to judge, which makes the result of every transaction one value.

One batch commit, with no separate write method, is the reason the kernel can mark an event handled in the same
commit as the wait or the operation that continues it (I1), and fence every write of a step with one token (I6).
The in-memory adapter, `InMemoryRecordStore`, keeps its rows in a `BTreeMap` and its clock in the same lock, so a
scan iterates in key order and a commit sees one state. Its clock changes only by `advance(millis)` and
`set(at)`, and `set` to an earlier time changes nothing, so a test moves the store's clock apart from any
worker's and the clock still never goes back.

### The kill is a crash at a commit boundary

The in-memory store's fault control models a process crash at a commit boundary, the point the invariant cases
of I1, I2 and I6 sweep. `worker()` hands out a further handle over the same rows and clock, with its own commit
counter. `kill_after(n)` lets that handle's first `n` applied commits land and refuses every later commit as
`Unavailable`, applying nothing, for good; `kill_after(0)` refuses the first. A killed handle still answers
`now`, `get` and `scan`, and every other handle commits as before, because a successor and an observer must read
what the crashed worker left. `commits()` counts only the commits the handle applied, so a conflicting, fenced,
invalid or refused commit does not move it, and a clean run's count is the set of kill points a sweep walks.
`killed()` turns true once the kill has refused a commit, so a case can tell a run the kill reached from one that
ended first. Once killed, a handle refuses every commit, also after a later `kill_after` with a higher limit,
because a crashed process does not come back. The kill is judged before the transaction, as a crash before the commit is sent. The handles'
counters stand in the same lock as the rows, so a commit and its count change together. What the control leaves
out: a torn write, a commit that applies and reports `Unavailable`, and a failed read.

### A port's suite asserts what the port's own methods can set up

The record store's suite is the public function `conformance(store, other, run)` in
`crates/tod-core/src/ports/record_store.rs`. It takes the adapter as `&dyn RecordStore`, a second handle over the
same records as `other`, and a `run` value (`u64`) from which, with the store's clock, it mints every key it writes:
each id's 80 random bits hold `run` and a 16-bit counter, so two calls with different `run` values never share a
key, and the suite reads a store that holds other records. It asserts the twelve rules of the port
that its own methods can set up: empty reads; a put under `Absent`; a put under `Version`; a check guards a key
it does not write; a failed guard applies nothing; mixed kinds land together; the fence passes the current token
only; an unfenced put ignores the token; a scan returns one kind in key order; two handles share records; an
invalid transaction is refused; `now` never goes back. The two kill rules need the in-memory kill control, which
a real adapter does not have, so the core's case `conformance::record_store::in_memory` asserts them on
`InMemoryRecordStore` beside its call of the suite, with the clock controls. All fourteen rules of decision 6 of
the specification are asserted in one of the two places. A later adapter crate runs the same function from its own
tests, with a fresh `run` value each call. The later port tickets follow the same split.

The suite panics at the first broken rule, with a message that names it, because it runs inside a test. It reads
every value through the port and compares it with a value it wrote, and it asserts no detail of one adapter: a
scan's other rows are held only to their kind and their key order. It writes one record of every kind, built by
an exhaustive match on `RecordKind`, so a new kind fails to build until the suite has an arm for it; adding the
kind to `RecordKind::ALL` and to the core's own list of kinds is a manual step.

### The two list files keep one form

`crates/tod-core/src/ports/mod.rs` holds one line `pub mod <port_key>;` for each port and nothing else: no item
and no re-export. A port's items are named by their module path, as in
`tod_core::ports::record_store::RecordStore`, so the sealed test file's imports fix the paths at the seal and no
re-export list drifts from the modules. The lines stand in alphabetical order by module name, which is also the
order rustfmt keeps for adjacent `mod` lines, so the wiring's module takes its alphabetical place among the port
lines when it comes.

`crates/tod-core/tests/conformance.rs` holds one module `conformance`, which holds one module for each port, named
by its port key, in alphabetical order, each with the one case `in_memory`. It holds no shared helper, so each
port's case reads alone and the case's full name is `conformance::<port_key>::in_memory`, the prefix the grader
filters on. A later port ticket adds one line to the first file and one module to the second.

### The record store's contract after review

This entry adds to "The record store has four methods and one batch commit", "The kill is a crash at a commit
boundary" and "A port's suite asserts what the port's own methods can set up". It narrows the first entry's
failure guarantee, states when a fired kill stays fired, and widens what the suite asserts.

The failure guarantee. `Conflict`, `Fenced` and `Invalid` mean the transaction applied none of its puts.
`Unavailable` says the store could not take the commit, or lost the answer to a commit that may have applied, so
its outcome can be unknown; it covers what `PortErrorKind` splits into `Unavailable` and `OutcomeUnknown`. It
takes precedence over every judged result; a commit the store judges keeps the order validity, then guards, then
puts. The in-memory store returns it from its kill alone, before judging, and applies nothing. A read after an
`Unavailable` that shows the puts proves they applied; a read that lacks them does not prove they never will,
so a caller reconciles through the adapter's own guarantees and through stable ids and guards. This replaces the
earlier rustdoc sentence that every failed commit leaves the store unchanged, which a networked adapter cannot
keep. A put under `Version(u64::MAX)` conflicts even when its key holds that version, so a retry cannot land.

Isolation, the shared view and durability. A commit judges and applies in one atomic step against every other
commit, so a guard on an absent key or on a task's token still holds when the puts land. A commit that returns
`Ok(())` on one handle is visible to every later read and commit on every handle of the store. One scan reads one
committed state, so it holds all or none of an overlapping commit's puts of its kind; separate reads share no
snapshot. Readings of `now` that do not overlap never decrease, across handles too. A read changes nothing, and
an `Err` from a read says nothing about the key. A store that outlives its process returns `Ok(())` only once the
whole commit survives a restart of that store; the in-memory store's rows live as long as the store value, and
its kill models a worker's crash, not the store's. The suite runs on one thread, so it checks neither isolation
nor durability: the ticket of the first persistent adapter adds a test that races two handles on its engine,
one that overlaps a scan with a multi-row commit, and one that reopens the store after an abrupt stop.

What a caller of the suite provides. The suite leaves its rows in the store. A fresh `run` keeps two calls
apart; it reserves nothing against other writers, so every key the suite mints, probed keys included, is unused
when the call starts: a caller runs the suite on a store of its own or keeps other writers clear of those keys.
`other` comes from the adapter's own way of opening a handle. The fence case gives its task a lease whose
deadline is 0, which lies in the past on a store whose clock reads above 0 and equals the reading at 0; a store
whose clock reads 0 still conforms. `Versioned::new` takes any version, 0 included, so a test can build the row it
expects; a store returns only versions its puts stored, each 1 or more.

What the suite asserts beyond the twelve rules' first form: every scan returns its kind only and each key once,
in key order, with cursor keys that differ by case sorted by their bytes; for every kind one record as its
constructor builds it and one with its optional fields, lists and states set, landed by two commits and found by
one scan, then changed under `Version(1)` and refused under a stale `Version(1)` and under `Absent`; a task and a
subject minted with the same id bits keep their own rows; versions past 2; checks against a row that moved on;
empty, guard-only and fence-only transactions; a passing guard before a failing one; failures listed against key
order; a passing update that a later failure rolls back, read back through get and scan; a fence on a lapsed and
on a live lease, on a retired token, on a token the same commit puts, on a task the same commit inserts, after an
unfenced put that lowers or raises the token, and through a second handle that passed the old token; stale puts
and checks from a handle that read the old version; a cached miss and updates in both directions across handles;
oversized transactions of puts alone, of guards alone, with a fence and with a failing guard; versioned puts that
collide; the clock read before the first commit. `RecordKind::ALL` is written by hand beside the enum, and the
build forces only a fixture arm for a new kind. The core's case compares `ALL` with a list of its own and pins the
bound at 64, so a kind added to one list and not the other, a repeated kind or a wrong order fails the case;
adding a new kind to both lists is a manual step.

The in-memory kill has three states: unarmed, armed with a limit, and fired. `kill_after` leaves a fired kill
unchanged, so a crashed handle stays refused. Before the kill fires, a later `kill_after` replaces the limit,
which counts the handle's applied commits since it was made; an empty or guard-only commit counts as one.

### The suite's fixtures hold what a lossy store would change

This entry adds to "The record store's contract after review". A planted-defect probe of the suite found that a
store could pass it while it changed a stored value the fixtures never held: a number above `i64::MAX` or above 32
bits, a list entry past the first, the order of a list, an entry that stands twice, a text with upper case or a
character outside ASCII, a text at its length bound, an enum variant neither fixture used, a schema version other
than the initial one. A persistent adapter stores numbers in signed columns, lists in child rows or sets, texts in
bounded columns and enums as codes, so each of these is a defect it can have, and the suite is what such an adapter
proves itself with. The fixture with its fields set now holds `u64::MAX` in each counter, cost, position and
deadline, and in a cursor's check time, which also exposes a time kept in whole seconds; lists that repeat an entry
out of sorted order; every text and label at its length bound, the 256-byte ones in ASCII so that they hold 256
characters, the longer ones and a short alias with upper case and `É`, each free text with a space at both ends and
a line break; all three evidence variants; a fetchable payload; one note source of every key kind; a scope of its
own and a compartment of a third scope. After the changed puts under `Version(1)`, which now also raise the schema
version, each task, wait, operation, claim and link is put once more in every state or origin that its two fixtures
leave out, and read back through get and scan, and a stale put conflicts in each; in each task state a fence on the
task's token passes and one on the token beside it is refused. The statement also holds a NUL character. By the
lead's ruling an adapter keeps a record's bytes whole: the bounded text types accept a NUL, so a record with one is
a valid record, and an adapter over a store that refuses NUL in a text column stores the text as bytes. The two
fixtures of a kind set its optional fields together, so a store that changes a field only in a combination they
leave out passes the suite.

The suite asserts every rule twice in one call, the second time with `store` and `other` exchanged, so a rule
that holds through one handle and fails through the other fails the suite; a caller's two handles need no
order. Each pass stores more than 1,000 subjects and reads them through one scan, so a scan that
stops at a page of 1,000 rows or fewer fails it. The count is a choice: it covers pages of 100 and of 1,000
rows, sizes that paged store interfaces often default to. A store with a larger page passes this check, and its
adapter's ticket raises the count. For every kind, on the row at version 2: a failing put and a failing check under `Version` 0, 1, 3 and
`u64::MAX` and under `Absent`, a passing check, two puts on the key and a check beside a put on it, each refused
as the rule says. A failing fence, a failing check and an invalid shape each stop a commit that puts a new record
of every kind. Two events of one delivery id keep their own rows: the store holds no uniqueness beyond the key. Nine records, one of each kind that an id keys, share their id
bits and land one by one, in key order and in reverse, each key read as empty until its own put. Further cases the
probe added: a failing check in a transaction of guards alone; a failing check, fence and put as the last entry of a
transaction at the bound; a put and a check under `Version(u64::MAX)` on an absent key; a failing put behind a passing check and a
passing fence; a wrong token refused on the first task a call stores; two checks on one key, and two fences on one task,
that disagree, in both orders; a failing guard or put of one form of expectation ahead of a failing one of the
other form; versions and tokens that differ only above 32 bits; a put of the record the key
already holds, which stores the next version; two puts on one key that are not adjacent; a check on a put key
ahead of another guard; a subject key read as empty beside a task of the same id bits, a subject put beside a
check on that task, and such a pair landed in one commit; cursor keys of different lengths and one that ends in
a space, and a key that opens the stored keys read as empty; an unfenced put that replaces the token, the
holder and the deadline of a live and of a lapsed lease; a fence and a check that commit without a put; exactly
the bound of guards alone. The suite's versions stay below 8, so it does not
show how wide a store keeps a version. The core's case adds: a handle made from an armed or a
killed handle starts unarmed at zero commits and takes a kill of its own; `advance` by 0 and `set` to the current
reading change nothing; the suite runs at a clock reading above 32 bits, so a store that keeps a time in 32 bits
fails; a failing check on a handle's first commit; reads past the limit kill nothing; a kill on the store's first
handle fires there and leaves its workers alone; a limit of seven, and limits past 32 bits; one row put 301 times reads version 301; `advance` on a worker handle, through a
killed handle and past 32 bits moves the one clock; a transaction
of one guard is not empty; a transaction's accessors keep list order for puts in descending key order and for
a fence between two checks; `Versioned::new` keeps version 0; the text of each commit error and of a handle's
`Debug`; a third call of the suite whose `run` differs from the first in a low bit.

### The record store's contract after the delta round

This entry replaces two sentences of "The record store's contract after review" and adds to the suite's
entries, because the delta review of the record store found the first overstated what a read proves and the
second let a persistent store expose a commit before it was durable.

It replaces "A read after an `Unavailable` that shows the puts proves they applied". A read after an
`Unavailable` shows the current state and not which attempt wrote it: another handle can write the same rows,
and separate reads share no snapshot. A read that lacks the puts still does not prove they never land. A caller
that needs to know whether its own attempt applied relies on an adapter's guarantee or on a record unique to the
attempt that the same commit writes, and otherwise reconciles through stable ids and guards.

It replaces "A store that outlives its process returns `Ok(())` only once the whole commit survives a restart of
that store". Such a store makes a commit visible to any read or later commit judgment, and returns `Ok(())` for
it, only once the whole commit, its records and their versions, survives a restart of that store. A reply lost
after that point leaves the commit durable and the caller with `Unavailable`. The ticket of the first persistent
adapter adds one more test to the three the earlier entry names: it drops the writer's reply, lets a peer read the
batch, stops the store abruptly and reopens it from its persistent state alone to find the whole batch at its
versions. The suite still checks no durability.

The suite compares each reading of `now` it takes, the one its keys are minted from included, with the reading
before it, across both passes, so a clock that goes back between the mint and the first pass or between the two
passes fails it. It runs on every store clock: on a store whose clock reads past 2^48 - 1 ms, the last
millisecond an id holds, its ids carry that millisecond and its records keep the store's reading. The core's unit
cases run the suite at 2^48 - 1 ms, 2^48 ms and `u64::MAX`, and on a scripted clock that goes back once at the
mint's reading and once at the second pass's opening.

### Port traits are synchronous and object-safe

Every port is `pub trait <Name>: Send + Sync` with `&self` methods, no generic parameter and no associated
type, so `Arc<dyn <Name>>` holds any adapter and one wiring struct can hold a field for each port. A method
reads, writes or submits, then returns: work that outlasts a call is submitted under a correlation id, and its
completion arrives later as an intake event (C9). The core holds no async runtime, so the kernel's verbs stay
plain functions over plain calls; a real adapter that does I/O blocks the calling thread, or drives its own
runtime inside the call, behind the same trait. A method returns its value or a `PortError`, the record store's
commit its `CommitError`; `Clock::now` and `Entropy::next_u128` return their value alone, since a clock reading
and a random draw have no failure the kernel could act on. No adapter type crosses a port. Each in-memory
adapter keeps its state behind one `Mutex` of its own and reads through a poisoned lock, starts no thread, holds
no process-wide state, and iterates a `BTreeMap` or a `Vec` only, so every run of a seed sees one order (C10).
An in-memory adapter states an internal invariant, such as a generated receipt within its bound or a delivery's
ordinal of at least 1, with `expect`, so a broken invariant stops the test at its cause and no adapter reports a
failure kind it does not model.

### A blob is keyed by its compartment and its hash

`BlobStore`, in `crates/tod-core/src/ports/blob_store.rs`, has `put(compartment, bytes)`, which returns
`ContentHash::of(bytes)`, and `get(compartment, hash)`, which returns the bytes or `None`. A blob belongs to the
compartment it was put in: the same bytes put in two compartments are two blobs, and a hash put in one
compartment reads as absent from every other, so a read of a payload is bounded by the compartment that the
read authority checks. A second put of the same bytes in one compartment keeps one blob and returns the same
hash, so a retried put is harmless. `InMemoryBlobStore` keeps a `BTreeMap` keyed by compartment and hash and
has no control. Its suite, `conformance(store, run)`, mints two fresh compartments from `run` and asserts the two
rules of the port with the ways around them: an absent hash before the first put, empty bytes as a blob, a second
blob that leaves the first, a blob of the second compartment that the first lacks, and the same bytes put in both
compartments, read back from each.

### A worker's clock and its entropy are counters the test drives

`Clock` (`crates/tod-core/src/ports/clock.rs`) has `now() -> Timestamp` and `Entropy`
(`crates/tod-core/src/ports/entropy.rs`) has `next_u128() -> u128`; together they give a minted id its time
prefix and its draw. `InMemoryClock::new(start)` holds one reading that changes only by `advance(millis)`, which
saturates at the largest timestamp, and by `set(at)`, which moves the reading only forward: a value earlier than
the current reading changes nothing. The suite's rule that two readings do not go back binds the in-memory clock
too, so a test that wants a worker's clock behind the store's sets the store's clock forward instead.

`InMemoryEntropy::new(seed)` is SplitMix64 written in the core: about ten lines, with published outputs to pin
it, and a stream fixed by its 64-bit seed, so a seed replays every id a run mints. A draw is two outputs, the
first as the high 64 bits. It serves tests and the simulation and is not a cryptographic generator. The entropy
suite, `conformance(entropy, same_seed)`, by the lead's ruling of 2026-12-09 on decision 5, takes the adapter
under test and, as an option, a second adapter built from the same seed. "One seed gives one sequence" is a rule
of a seeded adapter: with the second adapter the suite asserts that both give one sequence of 64 draws, and with
`None` it leaves that rule out, so an adapter that draws from the operating system runs the same suite. The rule
that 64 draws of one stream are pairwise distinct holds for every adapter. The core's case passes the second
adapter for seeds 0, 1, 63 and `u64::MAX` and runs each once with `None`; it also pins the published outputs
for seed 0, shows two seeds giving two sequences, and shows seeds that differ only in bit 32, 48 or 63 giving
different sequences.

### The intake is a pull port with a position and an acknowledgement

`Intake`, in `crates/tod-core/src/ports/intake.rs`, has `read(source, after, max)` and `ack(source, through)`.
The kernel pulls: it reads a source's deliveries after the position its `SourceCursor` stores, commits the new
events with the cursor in one store commit, and then acknowledges through the position that commit reached. The
source keeps every delivery until it is acknowledged, so a crash between the read and the commit loses nothing,
and a crash between the commit and the acknowledgement only repeats deliveries that the kernel dedupes by
`DeliveryId` (I1). A source never waits on the kernel and needs no worker to keep its deliveries, which is what
lets a burst arrive while the service is stopped (I5). How a pushed source hands its bundles to such a log is
left to a later package (OQ3), and this port adds nothing for it.

`read` returns up to `max` deliveries after the greater of `after` and the acknowledged position, in push order,
and consumes nothing, so a repeated read returns the same batch. A batch may hold fewer than `max` deliveries, as a
source that pages its answers does, but it holds at least one when `max` is above zero and a delivery stands past
that start, so only an empty batch shows the source drained and the kernel reads until one comes back empty. A
`Batch` holds the read's `Arrival` values in push order and the position the read reached: the last arrival's, or
the position the read started after when it returned none, so an empty read keeps the position. The kernel
acknowledges through that one position, so a batch carries no position for each arrival. An adapter crate builds
its batch with `Batch::new(start, entries)`, from the read's effective start and the arrivals it returns, each
with its position, and a reader takes `arrivals()` and `position()`. `Batch::new` derives the batch's position
from the last entry, or keeps `start` for none, and returns `None` unless the positions rise strictly from
`start`, gaps allowed, so a batch never ends at a position unrelated to its arrivals. It cannot check that the
adapter passed the source's true positions, the true effective start or every eligible delivery; the public
suite checks those. This checked form replaces the first draft's `Batch::new(arrivals, position)`, which took
the position as given and let a batch end at a position unrelated to its arrivals. `ack` is idempotent and moves the acknowledged position only forward. The
caller reads after `Position::START` or a position that a read of the same source returned, and acknowledges only
such a position, after it has committed the deliveries through it: a `Position` names no source, so the port
cannot check where a position came from. A read after a position past every position the source has reached
may be refused as `Refused`. An `Arrival`
carries the source's delivery key, a kind, subjects, the raw
payload bytes and, where the source knows them, a correlation id and a task; it is built by `Arrival::new(key,
kind, subjects, payload)` with `with_correlation_id` and `with_task`, and read through accessors, so the sealed
test file builds one without a struct literal. The kernel stores the payload by its hash and never parses it.
`COMMIT_BOUND` (30) is the most events one intake commit holds; it is its own constant, apart from the store's
transaction bound, because a chunk takes one put for each event and one for the cursor, and 30 keeps a chunk
under half of 64.

`InMemoryIntake` keeps a log for each source. A source needs no registration at the adapter: one with no push
and no ack reads from the start as an empty log at `Position::START`, and `acked` returns the start for it, since the kernel registers a
source by a store commit of its cursor. `push(source, arrival)` appends a delivery and returns its position,
numbered from 1; a repeat is a second push under the same key and a second delivery. `fail_next_reads(source,
n)` makes the next `n` reads of that source fail as `Unavailable` and change nothing; each call sets the count,
replacing one still armed, and `n` of 0 disarms the source. `read` refuses, as `Refused` and
changing nothing, an `after` past both the source's last delivery and its acknowledged position, an unregistered
source's included, and an armed failure answers before that check. `acked(source)` gives the
highest acknowledged position and `delivered_through(source, position)` the delivery keys at or before a
position, in push order. The adapter models no failed acknowledgement. It keeps an ack past a source's last
delivery as given, so `acked` reports it and the pushes it reaches are never read: a kernel that acknowledges a
position no read returned then fails the I1 cases, which read `acked` and `delivered_through`, where a clamp would
hide it. The suite, `conformance(intake, push, run)`, pushes five arrivals, whose keys run out of push order, and
a sixth with a fresh key through the caller's `push` into a source it names from `run`, and one arrival under the
first arrival's key into a second source. It learns each position by a read of one delivery, so it fixes no
numbering of positions, and collects longer reads by reading until an empty batch. It asserts three of the four
rules of the port: reads after a position in order, an empty read that keeps the position, an acknowledged
delivery that is not returned again, and, with the ways around them, the bound `max`, a read that consumes
nothing, an earlier ack that moves nothing back, bounded reads after a position and below the acknowledgement that
leave deliveries unread, and a second source whose deliveries and acknowledgement stay its own. The fourth rule,
a failed read that changes nothing, needs the in-memory control, so the core's case asserts it, with the three
controls, an unregistered source, reads refused past the last delivery, an ack past the last delivery, a re-armed failure count, and a key pushed again
while pending and after its acknowledgement.

### The destination is keyed by the operation id

`Destination`, in `crates/tod-core/src/ports/destination.rs`, has `deliver(&Operation, payload)`, which returns
the write's `Receipt`, and `lookup(&Operation)`, which returns the receipt of the write held under the
operation's id or `None`. Both key on `Operation.id`, the digest of what the action is and where it goes, so a
resend after a crash, a lost response or a takeover lands on the same key as the first send: a destination holds
at most one write for each id, and a second delivery returns the first write's receipt (I2). `lookup` lets a
successor learn whether a write landed before it sends again, from the operation record alone. `deliver`
receives the whole record so that an adapter reads the destination's name and the id together. The caller
supplies an `operation.id` that `OperationId::derive` built for `operation.destination`, and the `payload` that
`operation.payload_hash` names; `Operation::new` takes the id and the destination apart and checks neither
pairing, and the in-memory adapter reads no hash. The in-memory adapter holds one write for an id across all
destinations and panics at a `deliver` or `lookup` whose record names another destination than the one that holds
the id's write, so a broken pairing stops the test at its cause and never returns another destination's receipt;
it cannot check the derivation of an id it holds no write for. The one-write rule binds `deliver` calls for one id that
overlap, too. A `deliver` that returns `OutcomeUnknown` may or may not have left a write; `lookup` tells which,
and an operation stored `Unknown` takes no further send (decision 8 of the specification).

`InMemoryDestination` serves every `DestinationId`: it keeps the first write for each id with its payload bytes
and its receipt, and names the `n`-th write it holds `receipt-<n>`, so a receipt depends only on the writes held,
and never on a clock or on entropy. `lose_next_response()` and `drop_next_request()` each arm one shot that the
next `deliver` call consumes, both together when both are armed. A lost response keeps the write; a dropped
request keeps nothing and wins over a lost response armed beside it. Both return the same error, kind
`OutcomeUnknown` with one detail, so the kernel cannot tell them apart, and `lookup` is never affected.
`sends(destination)` lists the operation id of every `deliver` call to that destination in call order, lost and
dropped ones included, and no `lookup`; `writes(destination)` lists the `Write` values it holds, one for each id,
in the order they landed, each read through `operation_id()`, `payload()` and `receipt()`. The adapter models no
failed lookup, definite refusal or double delivery. The suite, `conformance(destination, to, payloads, observe,
run)`, delivers the caller's two distinct payloads to the caller's destination `to`, valid there, under ids it
derives from `run`: three ids of one task that differ by effect kind, each operation in state `Dispatched` and
carrying the hash of the bytes it delivers, and a retry of the first id under another task and the second
payload. `observe` reads the payloads the destination itself holds for an id, outside the trait, so the suite
sees a second write that a receipt alone would hide. It asserts the port's rules: one key delivered twice holds
one write, the first payload, and one receipt; lookup finds it, from any record with its id, before the retry
and in state `Unknown`; an unsent key is absent, another key of the same task included; and a second key holds
its own write and leaves the first. Two writes may carry equal receipts, so the suite compares no receipts across
ids. It runs its calls in sequence and proves nothing about overlapping ones. A lost response needs the in-memory
control, so the core's case asserts that it still holds the write, with the dropped request, both shots at once,
a shot on an id that already holds a write, a redelivery with other bytes, `lookup` with a shot armed, the held
writes right after each faulted call, the numbered receipts, and the two lists.

### Six ports are called at M0 and thirteen are provisional

The core's ports number nineteen at M0, each in its own file of `crates/tod-core/src/ports/` named by its port
key, with an in-memory adapter, a public suite and one case `conformance::<port_key>::in_memory`: the six called
ports stand now, and the thirteen provisional ones come with their own ticket. Six are called at M0,
because a kernel verb or a sealed invariant case calls them, and the sealed cases fix their contract:

| Port | Key | Methods |
|---|---|---|
| `RecordStore` | `record_store` | `now`, `get`, `scan`, `commit` |
| `BlobStore` | `blob_store` | `put`, `get` |
| `Clock` | `clock` | `now` |
| `Entropy` | `entropy` | `next_u128` |
| `Intake` | `intake` | `read`, `ack` |
| `Destination` | `destination` | `deliver`, `lookup` |

Thirteen are provisional until their first real adapter. Each gets one or two methods, an in-memory adapter, a
suite and one case; adding a method later is free, and removing or redefining one takes a new entry here:

| Port | Key | Methods |
|---|---|---|
| `Router` | `router` | `route(&Event) -> Route`, with `Route::Task(id)` or `Route::New` |
| `WorkQueue` | `work_queue` | `next() -> Option<TaskId>`, a hint only |
| `TaskEngine` | `task_engine` | `claim(task, worker) -> Option<FencingToken>` |
| `Runner` | `runner` | one submit method keyed by the wake's correlation id, returning `Submitted::{New, Duplicate}` |
| `ModelAccess` | `model_access` | the same |
| `Sandbox` | `sandbox` | the same |
| `Compute` | `compute` | `provision(owner, until)`, `release(instance)` |
| `Secrets` | `secrets` | `get(scope, name) -> Option<Secret>` |
| `Search` | `search` | `index(compartment, key, text)`, `query(compartment, text, limit)` |
| `Memory` | `memory` | `remember(&Claim)`, `recall(compartment, subject)` |
| `Tracker` | `tracker` | one keyed read of an item |
| `VersionControl` | `version_control` | one keyed read of a change under review |
| `FailureBundles` | `failure_bundles` | one keyed read of a failure bundle |

The first router, work queue and task engine are the kernel's own verbs over the record store, so those three
traits stay provisional: a second port in the step's path would split the one commit that marks an event handled
with its continuation (I1). The provisional ports speak of items, comments, labels and states; of repositories,
commits, changes under review and reviews; of build, seed, invariant and artifact locations, and name no vendor.
A provisional port joins the wiring when a verb first calls it. This entry names all nineteen, so the ticket that
adds the thirteen adds their files and cases and no entry.

## Kernel verbs

## Invariant tests

## Local blob store

### A payload is a row of its compartment's file

`crates/tod-blob-fs` keeps every payload as one row of a SQLite file of its compartment, under a root directory
the adapter owns. The row holds the payload's BLAKE3 hash and its bytes, so one engine commit writes the payload
and its index entry together, the engine's `synchronous=FULL` syncs the log before the commit becomes visible, and a
process kill leaves the row whole or absent. The layout of a compartment's file, verbatim:

```sql
CREATE TABLE blob (id INTEGER PRIMARY KEY, hash BLOB NOT NULL UNIQUE CHECK (length(hash) = 32), data BLOB NOT NULL) STRICT;
CREATE TABLE meta (id INTEGER PRIMARY KEY CHECK (id = 1), compartment BLOB NOT NULL CHECK (length(compartment) = 16)) STRICT;
```

The page size is 1,024 bytes, the journal mode the write-ahead log, the application id `0x546F6442` (1416586306)
and `user_version` 1, the layout number. A compartment's file name is the 32 lowercase hex digits of the
compartment's 16 bytes (the bytes of the id of the scope that bounds it, most significant byte first), then
`.db`; the hex is formatted in the crate, so the name depends on no text form of the core.

Weighed against it was the source brief's form, one file for each payload, written under a temporary name and
renamed into place. That form costs each new payload a file, a directory entry, a sync of the file and a sync
of the directory, and the filesystem rounds each file up to its block size, so a payload of a few hundred bytes
allocates 4 KiB. By a model over the package 1 specification's mix (100,000 events, 75,000 distinct payloads of
mean 4,096 bytes, on 4 KiB blocks that store bytes as written), the payloads take 3,072 bytes for each event, and
the `bytes_per_event` budget of 4,096 leaves 1,024 bytes for each event, which both stores share; one file for
each payload rounds up by about 2,003 bytes for each event, about twice that room. The figure is a model, and
unit PR7 measures both stores. A row shares pages with its neighbours, and a compartment's file is one file whatever its
count of payloads. A compartment's own file keeps the compartment in the key by construction: a get opens only
the named compartment's file, so another compartment never answers for a hash it does not hold. No acceptance
line pins the page size; it is the first lever where a reading of a later unit passes its budget.

The adapter runs no statement that rewrites or compacts a store (`ANALYZE`, `PRAGMA optimize`, `VACUUM`), and
it keeps no bound on the compartments a handle holds open, no checked close, no put of several payloads, no
sweep of leftover private files, no compression and no erasure; each waits for evidence that asks for it.

### The marker

`create(root, durability)` accepts an absent path or an empty directory. It makes the root with mode 0700, or
sets that mode on the empty directory it was given, syncs the root's parent, creates the marker new under the
private name `.new-LAYOUT` with mode 0600, writes it whole and syncs it, publishes the marker by a hard link to
`LAYOUT`, removes the private name and syncs the root. The review panel's second round moved the parent sync
ahead of the private marker, so a create that fails there leaves an empty root that a retry uses. This replaces the order "creates the marker `LAYOUT`,
syncs it, then syncs the root and, where it made the root, the root's parent", for two reasons the review panel's
first round found. In that order `open` accepted a root whose create failed at a later sync, and of two creates
that overlap on one path the one that won the marker could be the one that did not make the directory and so
skipped the parent sync. Now a root that holds `LAYOUT` has the marker's bytes and the root's own entry behind
completed syncs, whichever caller made the directory; the entry `LAYOUT` itself rests on the root sync of
`create` and, for an opener that reads it first, on the root sync before each handle's first put into a
compartment. The parent is synced on every call, so `create` on an empty directory under a parent the caller
cannot open fails at "sync the root's parent". A create killed or failed between the private marker and the
link leaves the private name: `open` refuses that root with `NoMarker` and `create` with `PathExists`, and the
root is cleared by hand once no creator uses it; after the link, `open` accepts the root. A create that loses
the race for the marker, at the private name or at the link, returns `PathExists` and removes the private name
it made, if any; every other failed call leaves what it wrote. The marker is four
lines, each ended by a newline: `tod-blob-fs`, `layout 1`, `hash blake3` and `durability full` or
`durability nosync`. `open(root)` never creates: it refuses, with one `OpenError` variant each and in this
order, a root that is absent or no directory (`NotDirectory`), a group or other mode bit on the root
(`ModeBits`), no marker (`NoMarker`), a group or other mode bit on the marker (`ModeBits`), and then, after it
checks that the descriptor it opened names the entry it checked (`Marker` otherwise), reading at
most 64 bytes of the marker, a marker it cannot parse, a cut one included (`Marker`), a layout other than 1
(`MarkerLayout`, read from the second line before the rest, so a later layout is named as such), and a hash
other than `blake3` (`HashName`). `open` reads the marker alone, so its work does not grow with history, and a
compartment's file is checked when a call first names the compartment. Both calls strip a trailing slash from
the root's path before any check, so a symbolic link at the root is refused with or without one. `create` refuses a path that holds
anything other than an empty directory with `PathExists`. Each variant's `Display` is its name and fields, so a
reason reads the same in every text that carries it, and a failed filesystem or engine step is `Failed` with
its step, class and code.

### Building a compartment's file: its sync points and the hard link

A compartment's file opens at the first `put` or `get` that names it, and a `get` on a compartment with no file
returns none and creates nothing. The first `put` into a compartment with no file builds the file, in this
order:

1. It creates a new private name `.new-<pid>-<counter>.db` in the root with mode 0600, the counter counting
   from 0 in each process. A private name that exists is never opened or reused: the builder takes the next
   counter, so a leftover of a killed building stays as it was. A name whose log, index or journal name holds
   any entry counts as taken too: the builder removes the name it just made and takes the next counter, since
   the engine would delete or truncate those files beside an empty database.
2. Through the engine, opened without its create flag, it sets the page size to 1,024 and then the
   write-ahead log (the reverse order gives 4,096-byte pages), stepping that statement to its end so an
   error from writing the database header the switch commits reaches the building, then runs one transaction that sets the
   application id, makes both tables, inserts the `meta` row with the compartment's 16 bytes and sets
   `user_version` 1. It runs a full checkpoint and requires it to copy every frame, so a failed sync inside
   the checkpoint reaches the building with its extended code, and closes the connection.
3. It checks that no log file remains beside the private name, so the private file holds the whole layout;
   only an absent entry passes, and any other result of the lookup fails the building.
4. It syncs the private file.
5. It publishes the file by a hard link to its final name. A link never replaces a name: where the final
   name exists, another builder won, and this one opens the winner's file.
6. It removes the private name.
7. It opens the final name with the checks of `adopt`.
8. It syncs the root before this handle's first put into the compartment returns. The loser of a race, and
   a handle that finds the file already there for its first put, sync the root the same way.

The root sync follows the open of step 7 because that open creates the compartment's log file, whose directory
entry the engine syncs with its result unchecked; the adapter's own sync of the root is checked. A builder
killed between steps 5 and 6 leaves a private name that is a second hard link to the published file. The
engine derives the log and shared-memory names from the path it opens, so a private name is never opened with
the engine, and a later sweep of leftovers only unlinks them. The building writes no payload; the first put
then runs as any other. A final name therefore names a complete
file, and of two processes that build one compartment at once each writes into the one file the link
published. A rename would replace a name: the second builder's rename would unlink the file the first builder
already writes into, and the first builder's rows would be lost, which the acceptance case of two processes
shows. A filesystem or engine error while building that is no failed sync returns `Unavailable`, removes the
private file where it can and leaves the handle usable. A failed building also removes the log, the index and
the journal beside its private name where it can: under a file size limit the engine left the log and the
index when the layout's write failed, and each further attempt left two more entries in the root, which
nothing sweeps in this increment. The names are the builder's own, since it made the private name new and
found no engine file beside it. A failed sync of the file or of the root, and a sync
failure the engine reports while it writes the private file (its extended codes for a failed file or directory
sync), return `Unavailable` and quarantine the handle.

### A compartment's file is checked as the record store's file is

`adopt(compartment, connection)` is the public seam that runs the checks on a connection the caller opened and
installs it as the compartment's connection; the lazy open is an engine open without the create flag, with a
busy timeout of 5 seconds, followed by the same checks. The checks follow decision 3 of the package 1 specification (see "`create` apart from `open`; the check order;
one reason for a damaged file"), in its order, with a `meta` row that names this compartment as the last: before the engine opens the file, by the lazy
open, engine files beside no file (`Unsupported`, for `put` and `get` alike, after a second look at the file's
name so a builder that published it meanwhile is found), a path or an engine file beside it (the log, its
shared-memory index, a rollback journal) that holds no regular file (`NotRegularFile`), a group or other mode
bit on any of them (`ModeBits`), a file of 0 or 1 bytes (`ApplicationId { found: 0 }`), a file longer than
2^41 - 512 bytes (`Length`, below), a rollback journal, a
file or engine file without its owner's write bit, and a log or index with a second hard link (each
`Unsupported`), as the record store's `open` checks its engine files; the compartment's file may have a second
link, which a builder killed between steps 5 and 6 leaves. Then a file the engine reads as damaged or as no database (`Damaged`), a foreign or absent application
id, no layout (`user_version` 0 or negative), a layout above 1, a journal mode other than the write-ahead log,
a schema that differs from the layout's, and a `meta` row that is missing or names another compartment
(`Meta`), so a file copied under another compartment's name is refused. The first check reads the schema table
in `(type, name)` order, which reads every row, so damage anywhere in it is `Damaged` before any other reason;
it keeps at most one row more than a scratch build of the layout holds, and a cell longer than 1,024 bytes
counts as a mismatch with no copy of its text; the bound limits the adapter's copy, and the engine itself loads
the whole catalog at the first statement that needs the schema. The `meta` check requires exactly one row. The checks run in one read transaction, which must start, and
write nothing. `adopt` first turns off the connection's checkpoint on close through the engine's connection
configuration, which no authorizer can block, and restores the caller's setting only once every check passed,
so a refused connection, which `adopt` drops, leaves its log as it was whatever its synchronous level. This
replaces the rollback and level raise of the review panel's first round, which an authorizer could turn into no
operation. It then refuses, in this order, a compartment the handle already holds open (`AlreadyOpen`), a
connection inside a transaction or with an active statement (`InTransaction`), and a connection whose main
database is a file other than the compartment's file under this root (`OtherFile`): the engine's moved-file
check runs first and refuses, before any statement, a connection whose file name now names another file or
whose check fails, as on a memory database; then the name the engine holds is compared by the resolved
directory and the file name, so another root's file and a second hard link are refused. The name is the
engine's own file name of the connection (`Connection::path`), and for a name that is no UTF-8 the bytes of
`PRAGMA database_list`, which loads no schema and which no table of the same name shadows; such a pragma
answer that decodes as UTF-8 is refused as `OtherFile`, since the engine converts the text of a connection
whose encoding is UTF-16 and gives a byte that does not decode back as a character's UTF-8 spelling, so two
roots whose names differ by that byte would compare equal. A connection set to UTF-16 before its schema loads
therefore adopts under a root whose name is UTF-8 and is refused under any other. The
moved-file check compares the inode number at the name with the open file's and leaves the device out, so a
replacement on another file system whose file has the same inode number passes it; the caller keeps the root,
its ancestors, the compartment's file and its engine files in place, and mounts nothing over any of them, from
the connection's open until `adopt` returns (the second delta round's C17). Then it refuses a compartment's
file of 0 or 1 bytes, by its metadata and with no statement, as `ApplicationId { found: 0 }`, as the lazy open
does: the first statement that loads the schema deletes the log beside a file the engine reads as empty, and
the unix file system of the bundled engine reads a file of 1 byte as empty (the third delta round's C12). By
the same route, the lazy open and `adopt` refuse by metadata, before any engine call, a compartment's file
longer than 2^41 - 512 bytes, just under 2 TiB, as `Length { found }` with the file's length (the fourth
delta round's C18): the engine counts a file's pages in 32 bits, rounding the length up to whole pages, so a
sparse file within a page of 2^32 pages counts 0 pages and reads as empty, and the first schema load deletes
its log. 2^32 - 1 pages of 512 bytes, the smallest page size the engine takes, is the longest length that
counts no 0 at any page size; the lead's ruling named 2^41 bytes, and the bound sits 511 bytes lower because
the count rounds up, so a length from 2^41 - 511 bytes on wraps at 512-byte pages. A compartment's file of
1,024-byte pages reaches that length at about 2^31 pages, far past any store this unit serves. Puts through
the store's own connections stop under that bound, so no acknowledged put through a connection the store
opened or adopted carries a file past what a later open accepts (the fifth delta round's C8, corrected by the
sixth delta round's C1 in "The page cap leaves a chunk's slack under the length bound"): after the checks,
the lazy open and `adopt` read the file's page size and the connection's own `max_page_count`, and each put
sets the engine's `max_page_count` inside its write transaction to the page cap, the bound less a slack of
2^31 bytes in those pages, 2^31 - 2^21 - 1 at 1,024-byte pages, or to the connection's own limit where that
is lower. A put that would grow the file past the cap fails at the upsert, ahead of its commit, with the
engine's full error, which is `Unavailable` of class full and quarantines the handle, as every engine error
of the upsert does; a new handle opens the compartment and reads the earlier payloads. The cap is computed
after the checks because the bound in pages depends on the file's page size, which a statement that loads
the schema reads, and the checks keep every such statement behind the length check. The guarantee covers the log as `adopt` receives it; a schema read the caller made before `adopt` has already run
that deletion, and the caller hands the connection over unused. A statement that loads the schema, such as
`PRAGMA cache_size` or `PRAGMA synchronous`, is such a read, so a caller that configures its connection with
one before `adopt`, as the kill rule's cache size is, checks the file's length first: the length check stands
among the caller's duties ahead of such configuration (the fourth delta round's C16). These run before any setting, so a refused
connection on another root's file keeps its pager's settings. Then it sets `synchronous` from the marker and `read_uncommitted` to 0 and reads both back, so a
connection on a shared cache reads no other connection's uncommitted row; then it refuses, each as
`Unsupported` with the check's name, a setting read back other than it was set, a read-only or `query_only`
connection, an attached database (any answer for the third schema slot but "no such slot"), a main locking mode
other than normal, and a connection whose `temp` schema holds an object, since the fixed statement texts name
`blob` without a schema and a `temp` table or trigger would take their writes; and a check transaction that does
not start or does not end. The caller of `adopt` opens the connection on a private cache and the engine's
default file system, finalizes its statements, runs the lazy open's name and length checks itself, hands over a
connection that owns its native handle, hands it over configured and unused, and hands over a connection with
no authorizer of its own; `adopt` states these duties, because a peer on a shared cache can lower the pager's
level later, a file system that holds the file locked reads as locking mode normal, an unfinalized statement
keeps a closed connection's transaction alive, a wrapper from `Connection::from_handle` releases no transaction
when the handle closes it, a write or a checkpoint made through the connection before `adopt` at a lower
`synchronous` level can leave rows in the file that no sync covers (the sync before a handle's first put covers
the log alone; every other connection that writes or checkpoints the file keeps the store's level, as "Two
durability modes" states), and an authorizer that ignores a read of any column reads that column as NULL and one that
ignores a `SELECT` makes the statement return no row. Under an ignored `SELECT` or an ignored read of
`blob.hash`, `get` answers none for a stored payload; under an ignored read of `blob.hash` the engine refuses
the upsert, whose conflict target names that column, so a put fails at the step "write the payload" inside its
transaction and quarantines the handle, which the authorizer case of `tests/adopt.rs` asserts (the second
delta round's C34, C15 and C14). Configuration such as the cache size, a busy timeout, hooks and limits stays
the caller's, as the kill rule's cache size before `adopt` is. `adopt` keeps the busy timeout, hooks, limits, cache size and checkpoint
settings of the connection it is given. Through `put` and `get` the same refusal is a `PortError` of kind
`Refused`, whose detail holds the reason's name, for that compartment alone; a `Failed` step there is
`Unavailable`. The engine creates a compartment's log and index under the process's umask and then sets their
modes, and the lazy open gives 0600 to an empty log or index that a kill between those steps left, as "The
engine files stand at 0600 whatever the umask" states. The record store reports these connection refusals as a `Failed` step; the blob store gives
them a variant of their own because through the port a refusal of one compartment's file is `Refused`, and a
refusal that a retry cannot cure belongs there. Measured on the compiled-in SQLite 3.54.1 with
1,024-byte pages: a file of 0 bytes reads as an absent application id; random bytes, and a compartment file cut
to 2 to 23 bytes, give "not a database" (code 26); a cut of 24 bytes up to the first page gives "corrupt"
(code 11). These equal the boundaries the specification measured on SQLite 3.40.0. The open checks, the layout
transaction, the engine's error classes and the quarantine are written in each of the two adapter crates:
adapters share code through the core alone, and the core holds no engine code.

### The page cap leaves a chunk's slack under the length bound

This replaces the page limit of the fifth delta round's C8 in "A compartment's file is checked as the record
store's file is", which set `max_page_count` once at admission to the length bound in pages and read it back
(the sixth delta round's C1, which the decision panel held). The rule: no sequence of acknowledged puts through
a connection the store opened or adopted leaves a compartment's file that a later lazy open or `adopt`
refuses. Two engine behaviours broke it. A connection's chunk size (`SQLITE_FCNTL_CHUNK_SIZE`), which `adopt`
keeps from the caller, makes the engine round the file up to a whole chunk when a checkpoint truncates or
extends it, so a file whose pages reached the bound grew past it by up to a chunk. A chunk size is a C `int`,
so a chunk lies below 2^31 bytes, and the cap is the bound less a slack of 2^31 bytes, over the page size: a
checkpointed file then stays at or under the bound for every chunk size a connection can carry. The engine
also raises a connection's `max_page_count` to the file's length in pages at each read that finds the log
empty, so a limit set once lapses after a chunk rounded the file up: the read-back at admission refused such
a file as `Unsupported`, and without the read-back a connection filled the rounded tail, which the next
connection's chunk rounded up again, past the bound. Each put therefore sets the cap inside its write
transaction, after `BEGIN IMMEDIATE` has taken the file's length, and admission sets and reads back no limit;
the setting answers the larger of the cap and the file's page count, so a file whose pages already pass the
cap takes no new page. The slack takes 2 GiB of the 2 TiB bound.

The bound and the slack are one pair, `Bound` in `src/file.rs`, private to the crate: production uses 2^41 -
512 bytes and 2^31 bytes, and the unit tests give a handle 256 KiB - 512 bytes and 64 KiB. The tests set a real
chunk size through rusqlite's `Connection::file_control`, which is a safe call, so no test stands in for the
engine's rounding. `a_file_filled_to_the_cap_through_a_chunked_connection_reopens` fills a compartment
through an adopted connection whose chunk size is the slack until a put is refused, checkpoints, and then a
lazy open and an `adopt` each read every acknowledged payload; `chunked_connections_in_turn_keep_the_file_under_the_bound`
fills it through a chunk of 40 KiB and then one of 64 KiB; `a_put_refused_at_the_cap_leaves_the_compartment_and_a_smaller_put_fits`
shows the refused put's answer. With the cap at the bound alone the first two find the file at 262,144 bytes,
past the small bound of 261,632, and the third finds the slack used; with the cap set once at admission and no
read-back the second finds 262,144 bytes. A connection of another program that writes or checkpoints a
compartment's file is outside the store's cap, and its owner keeps the file at or under the bound; the
crate's documentation and `adopt` state this duty. Clearing the chunk size on the store's connections would
give the rule with about as many lines; it changes a setting `adopt` keeps from the caller, and the slack
needs no setting of the connection.

### Two named limits of the owner-only modes

The published sentence is C7 of the package 1 specification: "A store directory has mode 0700 and each file in
it 0600, whatever the process's umask." The lead rules two named limits on it, for the blob store and the
record store alike (the second delta round's C28 and C29). First, the umask: the bundled engine creates a log
and its index under the process's umask and sets their modes afterwards, so the sentence holds under a umask
that keeps the owner's read and write bits. This is a limit of the bundled engine, enforced before the engine
is given the file: the open's checks read the modes of the file and its engine files first, so a log or index
that a process killed in the masked moment left without its owner's write bit is `Unsupported` until its mode
is repaired, and the engine never opens it; one that kept the write bit and lost the read bit passes those
checks, and the engine's open of it fails. Second, a default access list: on Linux a
default access list on a directory sets a new file's initial mode in place of the umask, a root that `create`
makes inherits its parent's, and setting the root's mode leaves it in place. The crate reads mode bits alone,
so a default access list on the root is outside what the crate checks, and the caller gives a root without
one. For the blob store, "The engine files stand at 0600 whatever the umask" replaces both limits; they stand
for the record store.

### The engine files stand at 0600 whatever the umask

This entry replaces the two limits of "Two named limits of the owner-only modes" for the blob store, since two
seats of the decision panel held the declines of the second delta round's C28 and C29: a precondition on the
umask narrows C7 of the package 1 specification, "A store directory has mode 0700 and each file in it 0600,
whatever the process's umask." The bundled engine opens a log or index with the create flag and the main
file's mode, 0600, and right after, where the file is empty and its mode differs, sets the mode through its
handle; a umask or a default access list on the root can only take bits from the requested 0600. Before the
engine opens a compartment's file, the lazy open, after every other check of the file and its engine files
passed, takes an empty log or index of one link whose mode lacks an owner bit and holds no group or other bit,
reads its metadata a second time, compares the device, the inode, one link and zero length with the first
read, and sets 0600 by path; a file that meanwhile holds bytes at a mode other than 0600, or another file at the
name, is refused, and a name that vanished between the two reads passes, since the engine creates it again. The
repair opens no descriptor on the file: closing any descriptor of a file releases every POSIX lock the process
holds on it, and the engine holds the locks of the log on the index, so an open and a close there by one handle
would drop the locks of another handle's connection in the same process, and another process could then take
the writer's lock or rebuild the live index. This replaces the repair through a handle that the fourth delta
round's fixes made (the fifth delta round's C1); the change by path needs no read or write permission, so an
empty file at 0000 is repaired too (its C4).
So a process killed between the engine's create and its mode change leaves no file that fails later opens, and
a reopen after a cut creation works. A log or index that holds bytes at a mode without the owner's write bit is
still `Unsupported`, and one with a group or other bit still `ModeBits`, so the changed mode never meets a
file the engine wrote. Two effects remain, and the crate's documentation states them. Between the engine's
create and its mode change, another connection's open of the compartment can fail as `Unavailable`, and a
retry succeeds; a kill there leaves an empty file that the next open repairs. A default access list's named
entries stay on a file, with no permission: setting 0600 sets the access list's mask to the empty group bits.
The store makes no engine file ahead of the engine, since the engine's own create and mode change through its
handle are the same two steps. `modes_are_owner_only` runs children under the umasks 0277 and 0477 that
create, write, reopen and write again, and finds the root at 0700 and every file at 0600;
`refused_compartment_files` plants empty logs and indexes at 0400, 0200 and 0000, which the store brings to
0600 and opens, and ones that hold bytes at 0400, which it refuses. In `src/tests.rs`,
`the_repair_of_a_mode_keeps_the_locks_a_handle_holds_on_the_index` runs the repair while a second handle of
the same process holds the writer's lock through the index, and a peer process finds that lock busy before
the handle commits; `the_repair_of_a_mode_sets_0600_by_path_and_checks_the_file` repairs files at 0000, 0200
and 0400 and passes a vanished name, and refuses bytes at 0400, a replaced file and a second link.

### A refused lazy open keeps the compartment's file and its log

Issue 38 asks that a refused compartment file keep its bytes. The lazy open turns off the checkpoint on close
of the connection it opened before the first check, as `adopt` does, and turns it back on at admission. At a
refusal it turns it back on only where the log reads absent or empty directly before the connection drops, so
the close, where it is the file's last, removes the empty log and index that the connection opened; otherwise
the refused connection closes with the file and its log as they were. Frames a peer commits between that read
and the close can be folded into the file: the read of the log's length and the close are two steps, and that
window is a stated limit of the blob store. Before this, a refusal such as `NewerLayout` on the last connection folded
committed frames into the file and removed its log. The acceptance case `refused_compartment_files` builds a
file whose log holds a newer layout's committed frame and compares the file and the log byte for byte directly
after each refused `adopt`, `get` and `put`. This replaces the first delta round's decline of C64, whose reason
rested on a sentence of issue 36 about the record store. The entry below replaces its rule at a refusal.

### A refused open copies no frame into the refused file

This entry replaces the release of the close checkpoint where the log reads absent or empty, of "A refused lazy
open keeps the compartment's file and its log", since a seat of the decision panel held the decline of the
first delta round's C64: a peer's commit after that read could still be folded into the refused file at the
close. Every refused connection, of the lazy open and of `adopt`, keeps its close checkpoint held, so its close
copies no frame into the file. Before its first read, the open reads whether a log, an index or a journal
stands beside the file; where none does, the refusal interrupts the connection and gives its close checkpoint
back. The interrupt stays set until a statement starts, and none runs before the close, so the close's
checkpoint stops before it copies a frame's first page: where frames wait in the log, the checkpoint fails and
the close keeps the log and its index, and where none wait and the close is the file's last, which the engine
learns from a lock on the file that no other connection holds, the engine removes both. A refused open beside
no engine file thus leaves the root's listing as it found it, and one beside a log or index leaves them as they
were. The lead's ruling named a removal by name of an empty log or index; the engine sets the index at 3 bytes
or more when it opens it, and an unlink by name of a log or index that a peer holds open splits that peer from
later openers, so the removal is the engine's own, under its lock. The behaviour rests on the bundled engine's
checkpoint, which reads the interrupt before each page it copies. The unit case
`a_released_close_copies_no_frame_and_removes_only_an_idle_log` commits a peer's frames after the refused
connection read the file and finds the file's bytes and the log unchanged after the close, with a control close
that folds them, and `refused_compartment_files` compares the root's listing after each refused `adopt` and
`get`.

### A repeat is found by comparing bytes in the engine

`put(compartment, bytes)` hashes the bytes and asks the engine whether a row with that hash holds equal bytes:

```sql
SELECT data = ?2 FROM blob WHERE hash = ?1;
```

An equal row is a repeat: the put takes no write lock, writes nothing and returns the hash. A probe that reads
NULL, from a cell of another type, counts as unequal. A missing or unequal row is written by one upsert inside
one `BEGIN IMMEDIATE` transaction, and the probe runs again inside that transaction before `COMMIT`: a row that
does not hold the bytes then, since an authorizer or a trigger turned the upsert into no operation, fails the
put and quarantines the handle:

```sql
INSERT INTO blob (hash, data) VALUES (?1, ?2) ON CONFLICT (hash) DO UPDATE SET data = excluded.data WHERE blob.data IS NOT excluded.data;
```

A put returns only after `COMMIT` returned and the connection left its transaction, checked by the engine's
autocommit state after `BEGIN` and after `COMMIT`, so an authorizer or a hook that turns either statement into
no operation fails the put; a `COMMIT` that leaves the transaction open is `OutcomeUnknown` and quarantines. The
put therefore returns only for bytes the store can give back, and a put of
the right bytes repairs a row whose bytes were damaged. The handle keeps no memory of what it wrote: a repeat is
what the file holds, so a row removed by another connection is written again. A payload over the engine's
length limit is `Refused` and quarantines nothing, whether its bind at the probe or its row at the upsert meets
the limit. A busy probe or a busy `BEGIN` after the 5-second timeout is `Unavailable` and leaves the handle
usable, since neither has begun a write; every other engine error of the probe, the upsert, the second probe and
`COMMIT` quarantines. This replaces the first round's "a busy probe included", which quarantined a handle for
good on a transient lock before any write.

### `get` returns bytes only when their hash equals the key

`get(compartment, hash)` reads `SELECT data FROM blob WHERE hash = ?1;`. No file for the compartment, or no row,
is none. Bytes are returned only when the cell is a BLOB whose BLAKE3 hash equals the key; a row whose bytes
do not match, or whose cell holds another type, is `Refused`, the row stays, and the handle stays usable, so a put of the same bytes through the same handle
repairs the row. The hash check runs after the handle's lock is released. An adopted connection whose authorizer
ignores a read of `blob.hash` reads the key as NULL, and one whose authorizer ignores a `SELECT` returns no row,
so under either `get` answers none for a stored payload; `adopt` takes a connection with no authorizer of the
caller's and names this among the caller's duties.

### The quarantine and its results

Decision 6 of the package 1 specification (a failed writer is quarantined) holds for puts: a handle whose put met an engine error other than a busy
`BEGIN` or an oversized payload, or whose read met the engine's corruption error, is quarantined. Every later
put on it, into any compartment, returns `Unavailable` before any engine or filesystem call, for good, and the
handle keeps the first error as its fault; `get` still answers and returns what other handles and processes
put later; the detail of a quarantined put names the quarantine and the first fault. The quarantine of one
handle stops no other handle and no other process. The adapter rolls back only while the connection is still
inside the transaction and never retries a commit or a sync. This replaces "never reopens a connection": where
a failed put leaves the connection inside its transaction after the engine's guard and one more `ROLLBACK`,
the handle closes that connection, which releases the compartment's write lock where the caller finalized its
statements and the connection owns its native handle, records a fault for the close, so the handle is quarantined whatever the put's own error was (an
oversized row included), and a later `get` on the compartment opens the file again through the checks; that
connection serves reads alone, since the handle puts nothing more. A refusal or a `Failed` step of the lazy
open leaves the handle usable for `put` as for `get`: the open has begun no write. A sync inside the engine's
automatic checkpoint reports no result to the adapter, so its failure quarantines nothing; the log keeps the
committed frames until a checkpoint completes its database sync, except the frames of a pass that ended before
the log's live end, the second limit of "Two durability modes". `fault()` is none until a quarantine; afterwards it gives the failed step, the error's class (busy,
full, I/O, corrupt, other) and the engine's extended code or the operating system's error number, with no path
and no message text. Two results are the blob store's own: an engine error from `COMMIT` is `OutcomeUnknown`,
and a failed sync while building, or of the root before a first put returns, is `Unavailable`; both
quarantine. Three cases the decision leaves open are settled here: the engine's corruption error met by a read
quarantines; a hash mismatch on `get` is `Refused` and quarantines nothing; a filesystem error while building
that is no failed sync returns `Unavailable` and leaves the handle usable.

### Two durability modes

The marker fixes the mode at `create`, and `durability()` gives it back, which the wiring of a later unit reads.
`Full` sets `synchronous=FULL` on every connection of the handle: the engine syncs the log at each commit, one
log sync for each new payload, beside the header syncs of a log restart and the syncs of each checkpoint. The
promise of a durable put rests on a local journaling filesystem whose file and directory syncs and device
flushes are honoured, and on storage whose writes are powersafe: the engine opens its log with its
powersafe-overwrite default, under which it assumes that a power loss during a write changes no byte outside the
bytes written and pads no log frame to a sector boundary. The promise needs the path down to the root durable
before the store is used: the caller makes durable the entries that name the root's parent and every directory
above it, the ancestors it made, renamed or linked among them, and the root's own entry too where it installed
a store and passes it to `open`, since `create` syncs the root's parent and the root, and `open` runs no sync
(the fourth delta round's C12, which the second and third delta rounds raised as C32 and C22). In both modes,
a restore copies one snapshot of the root into a new directory and places the marker last, so that an
interrupted restore leaves a root that `open` refuses. Under `Full` the restore also syncs the marker, each
compartment's file and any log beside it, and then the root, before any connection opens a restored file, by
`open`, by `adopt` or by any other program, as the restore rule of "The root's namespace and the engine files
that travel together" states. The crate's documentation states both parts beside the path sentence, and
`open` and `adopt` point to them; the syncs alone are a duty of `Full` (the fifth delta round's C5, split by
the sixth delta round's C6, with its C2 and C3). The crate's tests kill processes, and a kill leaves the page cache in place, so they
observe no power loss, no missing sync and no damage beside a write. Before a handle's first put into a compartment returns, the handle
syncs the root and then, under `Full` alone, the compartment's log through a descriptor of its own, so a row that recovery of a
killed writer's log made visible, and that no sync covered, rests on a completed sync before a repeat
acknowledges it while it stands in the log; a failed sync there quarantines. The log is the one engine file the adapter opens beside the
engine, since the engine holds its locks on the database file and the shared-memory index, and closing any
descriptor of a file releases every POSIX lock the process holds on it; the repair of a log's or an index's
mode at open works by path, as "The engine files stand at 0600 whatever the umask" states. Beyond those
conditions three limits stay, and the crate's documentation states each beside the order for callers. First,
where an earlier sync of that log failed, the kernel can have marked its pages clean, and a new sync then
covers nothing; a checkpoint that rewrites the recovered frames would take a write lock on every first repeat.
Second, a checkpoint pass that ends before the log's live end, because it stopped at a reader's mark or
because another connection committed while it ran, advances the log's backfill mark with no sync of the
compartment's file; where writeback of that pass's pages then failed, as a later failed sync of the file
reports, the kernel can have marked them clean: a later checkpoint copies only the frames past that mark, and
the engine then reuses the log, so those pages never reach the disk (the second delta round's C35, widened to
a pass a writer overtook by the third delta round's C21). The adapter observes no result of the engine's automatic checkpoint and runs none of its own, since
issue 38 has `adopt` set no checkpoint pragma and an adopted connection keeps its checkpoint settings. Third, a
write or a checkpoint made through a connection before its adoption at a lower `synchronous` level can leave
rows in the compartment's file that no sync covers; that is the caller's duty, since `adopt` takes a connection
configured and unused (the second delta round's C34). The promise also needs every connection that writes or
checkpoints a compartment's file to run at the store's `synchronous` level: a peer that no handle holds, lazy or
adopted handles of other processes, and the checkpoint at the last close of a connection that only read, since
the engine checkpoints and removes the log at that close; a write or a checkpoint at a lower level can leave
acknowledged rows, those of earlier puts included, in pages that no sync covers (the third delta round's C20).
Configuration before `adopt`, such as the cache size, a busy timeout, hooks and limits, stays the caller's. The
crate's tests kill processes and observe none of the three limits and not this condition. `NoSync` skips
the log sync, since it promises nothing after a power loss, and sets `synchronous=NORMAL`, under which the engine syncs at checkpoints and when the
log starts or restarts, and skips the sync at each commit; it exists for a bench of single puts, and the wiring of the package 1 specification's decision 11 refuses a store that is not `Full`.
Each connection's setting is set and read back when its compartment's file opens. Under `NoSync` an
acknowledged put survives a process kill and can be lost to an operating system crash or a power loss, so the
order for callers holds under `Full` alone.

### A handle's lock and its open compartments

One mutex guards a handle's compartments, held through a building's syncs and through a `BEGIN IMMEDIATE` that
can wait the 5-second busy timeout, so a put that waits on another process's writer in one compartment delays
the handle's calls in its other compartments; a worker that needs them apart takes a handle of its own. While a
compartment is open its log grows to the engine's default automatic checkpoint threshold of 1,000 frames, about
1 MiB at 1,024-byte pages, or to its largest transaction where that is larger, and is reused from its start
after a checkpoint rather than truncated; a reader that holds a snapshot holds back that reuse, and an adopted
connection keeps its own checkpoint settings. The engine tries an automatic checkpoint after a commit that
leaves the log at 1,000 frames or more, so with 1,024-byte pages and steady small puts a checkpoint, with its
writes and syncs, runs inside a put about once for each MiB written; a reader that holds a snapshot can make it
stop short and run again at later commits. Its shared-memory index takes 32 KiB for each region.
`journal_size_limit` trims the retained log at an eligible reset and is the lever beside the page size where a
reading asks for one. A connection handed to `adopt` on a shared cache shares its pager's synchronous level
with its peers, which can lower it after `adopt` reads it back; the lazy open uses a private cache.

### After a failed sync inside `COMMIT`

One limit stands: after a failed sync inside `COMMIT`, no live handle sees the transaction, but a later
recovery of the file may apply it. The record store reports that as `Unavailable`; the blob store reports it as
`OutcomeUnknown`, since a later read may find the payload. A transaction that recovery applies has had no sync
of its own; the first put of each handle into the compartment syncs the log before it acknowledges anything, as
"Two durability modes" states.

### The root's namespace and the engine files that travel together

The handle keeps the root's path and resolves it again at each call, and it checks a compartment's file and
its engine files by name before the engine opens the same names. The caller therefore keeps the root and its
ancestors in place, writable by the owner alone, for each call and for the life of a handle, and lets
processes of this binary alone create or replace entries in the root, as the record store asks of its
directory; the crate's documentation states it. A connection handed to `adopt` is checked by the inode number
alone, so the caller also keeps the root, its ancestors, the compartment's file and its engine files in place,
with no mount over any of them, from that connection's open until `adopt` returns. A compartment's file and its log are one unit: the engine ties
a log to its database by nothing but its name, so a log copied beside another compartment's file of the same
page size can replay that compartment's rows under the wrong name. The layout is fixed verbatim by the ticket
and carries no per-row compartment, so the adapter does not detect such a pairing. A copy or restore moves a
compartment's file together with any log beside it, both from one snapshot, since two files copied one after
the other while they change are no consistent pair: the copy is one atomic snapshot of the root, or no
connection of any process is open on the file across both copy steps, from before the file's first byte is
read until the log or its absence has been read, since a checkpoint, the last close of a connection that only
read included, changes both files (the fourth delta round's C24). The copy leaves the log out only where no
log stood beside the file across both steps. A restore goes into a new directory, so that no log, index or
journal of an earlier store stands at the destination, since the engine replays any log it finds under a
file's name (C23). Before a store at the full sync level uses the restored files, the restore syncs each file
it placed, the marker, each compartment's file and any log beside it, and then the root, since the first put
of a handle syncs the root and the log alone, and a repeat acknowledges a row it finds in the file with no
sync of that file (C25); the entry that names the new root is the caller's, as "Two durability modes" states
for the path down to the root. A close leaves the log in
place where it is not the file's last, where its connection keeps the checkpoint on close off, which `adopt`
keeps from the caller, and where a refused connection closes with frames in its log (the third delta round's
C27).

### The order for callers

A caller commits a record that names a payload hash only after the put of that hash returned, so a kill between
the two leaves an unreferenced row and every committed record names a stored payload. The crate's
documentation states this order.

### `tod-blob-fs`; six crates

This entry replaces "`rusqlite` with the engine compiled in; five crates", whose crate count is five: the
workspace holds six. `crates/tod-blob-fs` joins the table of "Four crates, each with its layer" with layer
`adapter`, `publish = false`, and the role "the local blob store". It depends on `tod-core` and `rusqlite`
alone, takes `rusqlite` from the workspace's one declaration with no feature of its own, and adds no package
to `Cargo.lock` beyond itself; its tests take `rusqlite`'s `hooks` feature as a dev-dependency, so a test
installs the commit hook, the log hook, the progress handler and an authorizer on a connection it hands to
`adopt`, and its `limits` feature, so a test lowers the length limit on such a connection and an oversized
payload is `Refused`. The crate
root sets `#![forbid(unsafe_code)]`. Every other line of the replaced entry stands.

### The tests remove what they made, by name

By the lead's ruling, this rule replaces the ticket's words "removed before use and after success" for the
scratch directories of every test of `crates/tod-blob-fs` that makes one. A case's directory is new: its name
holds the case, the seed where the case draws from one, the process id, a count and the time, and `mkdir`
makes it and fails where the name exists, so nothing is removed before use. A child process gets the
directory's path from its parent. After success the case unlinks the files it recorded (the store's files and
their engine files, markers, its own fixtures) and removes each directory it recorded with `rmdir`, deepest
first and its own last. The teardown walks no tree, follows no link at a recorded name's last component, changes
no mode and calls no recursive removal: an unlink removes a name and never a link's target, and `rmdir` fails
on a mount point and on a directory that holds an entry the case did not record. An unlink through a replaced or
mounted parent removes the name that the parent then holds, so the case keeps each directory it recorded in
place until the teardown, and before its first unlink the teardown checks that the case's directory, each
recorded directory and each parent of a recorded name is a directory and no link, and that the case's directory
and each recorded directory keep the device and inode they had when the case recorded them after they existed;
a bind mount over such a directory changes its inode. A store root is recorded before `create` makes it and once
more after, through the test files' `create` helpers, so its device and inode are known from then on; a case
that itself puts a new directory at a recorded name records it again (the second delta round's C1). A
recorded directory that stands at its name with no device and inode recorded after it existed is refused, and
one absent at its name passes, as a reserved root that a case never made (the third delta round's C2 and C3);
an existing parent of a recorded name below the case's directory that the case never recorded is refused in
the same way, one absent at its name passes, and a lookup error other than an absent entry fails the case with
the path (the fourth delta round's C27 and C26). The check fails the case with the path and removes nothing; a
replacement made between the check and an unlink stays outside it. Setup makes each directory with mode 0700
and changes no mode by path afterwards: it reads the new entry without following a link and fails the case
where the umask took an owner bit. A teardown that cannot finish fails the case with the
path it could not remove and leaves it; a failed case leaves its directory for the developer to read, and the
build's own clean removes the scratch root. The rule takes the place of a cleanup that would detect mounts and
links, since such a guard is judged by every form it misses, and it answers the review panel's C80 (round 1)
and C83 and C84 (round 2); the check of the recorded directories answers C3 and C69 of the delta round and
narrows that sentence to the case's own directories. One helper, `tests/support/scratch.rs`, holds it for the unit tests and for every
test binary, and its own tests show a link's target, a linked ancestor's other entries, and the contents of a
bind mount, a link or another directory put at a recorded directory's name left whole, a store root reserved
before `create` included.

## SQLite record store

### `rusqlite` with the engine compiled in; five crates

This entry replaces "Four crates, each with its layer", whose table names four crates and no more: the
workspace holds five. `crates/tod-store-sqlite` joins the table with layer `adapter`, `publish = false`, and
the role "the SQLite record store: the store file today, the record store port in a later unit". It depends on
`tod-core` and `rusqlite` alone. Every other line of the replaced entry stands.

`rusqlite` 0.43 (resolved 0.43.0) is declared once, in `[workspace.dependencies]`, with its default features off
and `bundled` on, to give the record store a maintained, safe interface to SQLite; a binding of the engine's
C interface would take far more than a hundred lines and its own `unsafe` code. `cargo tree -p rusqlite -e
normal,build` counts 10 crates under it on the aarch64 host: `bitflags`, `fallible-iterator`,
`fallible-streaming-iterator`, `libsqlite3-sys`, `smallvec`, and the build dependencies `cc`,
`find-msvc-tools`, `shlex`, `pkg-config` and `vcpkg`; `cc`, `find-msvc-tools` and `shlex` were in the graph
already under `blake3`, so the lock file gains 8 crates with `rusqlite` itself. Each is licensed MIT, or MIT
or Apache-2.0 (`rusqlite` and `libsqlite3-sys` are MIT); the compiled-in SQLite source is in the public domain.
`cargo deny check` under the campaign's policy reports advisories, bans, licenses and sources ok, and
`cargo machete` finds no unused dependency.

`bundled` compiles SQLite 3.54.1 into the binary. With the lock file's versions and a build environment
that sets no variable which links a system library or changes the engine's compile flags, every build,
test and bench host runs the same engine version with the same compile options, whatever the host's system
library holds, and the store relies on engine behavior that a test pins: the refusal answers by file length
below and the `STRICT` tables. A test asserts that the linked engine is at least 3.51.3 and is not 3.52.0,
and that the version the engine reports at run time equals the version the build compiled in. 3.51.3 is the
first release of its line that fixes the engine's write-ahead-log reset bug, which can corrupt a database;
3.52.0 was withdrawn. The check compares version numbers alone, so a release of another line that carries
the fix as a backport does not meet it. The build host needs a C compiler, which `blake3` already needs.
The default feature `cache` (a prepared-statement cache) stays off until a measured read needs it. The
crate's tests take the `hooks` feature as a dev-dependency, so a test installs an authorizer on a
connection it hands to `from_connection`; the production build keeps `bundled` alone. The crate root sets
`#![forbid(unsafe_code)]`, which covers the crate's own code; `rusqlite` and the engine hold the unsafe
code of the binding.

### One table for all kinds, with index columns

The layout's first step makes one `record` table for all eleven kinds, keyed by `(kind, key)`, `STRICT` and
`WITHOUT ROWID`, and a one-row `meta` table that holds the layout number, the form level and the clock mark.
The five nullable columns of `record` carry what the indexed reads of a later unit search, and each of the
four partial indexes tests only whether its column is set, so the layout names no kind code.
`record_delivery` holds every event, since every event has a delivery id, and grows with history; the other
three hold the working set alone (pending events, and open waits). One table keeps a transaction over records
of several kinds one engine transaction over one b-tree, and a new kind needs no layout step. The application
id is `0x546F6452` (1416586322); `user_version` is the layout number. A new store's `meta` row records form
level 1, a private constant of the crate that stands for the core's stored-form level until the unit that
compares the level reads the core's constant.

### `create` apart from `open`; the check order; one reason for a damaged file

`create(dir, clock)` makes a store and refuses a path that exists; `open(dir, clock)` opens the store file
read-write without the engine's create flag, so `open` never creates and a damaged or foreign file is never
mistaken for an empty store. `from_connection(connection, clock)` runs the checks that follow the engine's
open on a connection the caller opened, which lets a test reach the engine's hooks and page limit with no
test feature in `src/`; the checks of the path, its modes and its engine files and the busy timeout stay
with `open` or with the caller, which chose the file. All three constructors return `OpenError`, one
variant for each reason, checked in this order. By `open` itself, before the engine opens the file: no
regular store file, where the store directory is absent, a symbolic link or no directory, where `store.db` is absent or is no regular file (a symbolic link included) or where
the log, its shared-memory index or a rollback journal beside it exists as no regular file; a group or
other mode bit on the directory, the store file or one of those engine files; a store file of 0 or 1 bytes,
refused as an absent application id, the answer the engine gives such a file, before the engine's close can
remove a log or journal beside it. Then `open` refuses, each as `Failed` at a named step, a rollback journal
beside the store file (a store in write-ahead-log mode keeps none at rest, and the engine would replay and
delete a journal before any check could refuse the store) and an engine file without the owner's write bit;
it opens the file read-write on a private cache and refuses a handle that the engine opened read-only, as it
does for a write-protected file under the read-write flag. Then, by `from_connection`: a damaged file or no
database; a foreign or absent application id; no layout (`user_version` 0, or a negative value, which names
no layout); a layout above the binary's; a journal mode other than the write-ahead log; a schema that
differs from the layout's own; a missing `meta` row or one whose layout differs from `user_version`. One
variant each covers a path that exists (`create`) and a connection inside a transaction or with an active
statement, and one covers any other engine or filesystem error, with its class (busy, full, I/O, other: from
the engine's primary code, or full where a filesystem call finds no space or quota) and its code (the
engine's extended code, or the operating system's error number for a filesystem call). The engine's answers
"not a database" and "corrupt" at any step of any constructor give `Damaged`, so `Failed` never carries the
corrupt class. No variant holds a path or the engine's message text. `OpenError` and `ErrorClass` are both
`#[non_exhaustive]`, so a later reason or class compiles in a caller that matches with a fallback arm.

Before its checks, `from_connection` refuses a connection inside a transaction or with an active statement
(`InTransaction`), after it rolls that transaction back and sets `synchronous=FULL` where the engine allows
both, so the refused connection's close folds no log in at a lower level; it refuses, each as `Failed` at a
named step, a read-only or `query_only` connection and a connection with an attached database, which would
join the store's write transaction. It then sets and reads back `synchronous=FULL` and `read_uncommitted=OFF`
(a connection of a shared cache would otherwise read another connection's uncommitted rows), and the first
of these statements makes the engine's first read of the file, so an engine error there names that step. On
a shared cache every connection shares one pager and its sync level, so the promise of `synchronous=FULL`
holds for a connection on a private cache, which `open` always uses; a caller of `from_connection` passes
one. It then refuses, as `Failed` at the step "check the temporary schema", a connection whose `temp`
schema holds an object, since a `temp` table would take the place of a store table of the same name in a
layout step and a `temp` trigger fires on writes to a store table; the adapter's own statements name `main`
as well.

The first check reads the schema table through its last row and keeps no row, so a foreign catalog of any
size costs no memory before the application id check, and the engine's answers "not a database" and "corrupt" from any
check are the one reason for a damaged file. Measured on the compiled-in SQLite 3.54.1: a file of 0 or 1
bytes reads as application id 0 with no engine error and is refused as an absent application id, never
filled; zero bytes and random bytes of 2 bytes or more, and a cut store of 2 to 23 bytes, give "not a
database" (extended code 26); a cut store of 24 bytes or more inside its first page gives "corrupt" (11), and
so does a store whose `meta` page holds zeros. They equal the boundaries the specification measured on
SQLite 3.40.0. The schema check compares the rows `(type, name, tbl_name, sql)` of the schema table, in
`(type, name)` order, with a scratch in-memory build of the layout steps up to the store's own layout number, reading at most
one row more than that build holds,
so a store that holds a statistics table is refused, and the adapter runs no `ANALYZE`, `PRAGMA optimize` or
`VACUUM`. The comparison reads each value's storage class and its bytes, so schema text in any encoding
reaches the application id check first. The checks read the header, the schema table and one row, so their
work stays the same as history grows for a store closed cleanly at this binary's layout. The first open after
a killed writer also reads the log it left, which the engine's automatic checkpoint keeps near 1,000 pages
while no reader holds it back; beside a reader that holds the log back, an open reads a log that grows with
the commits since that reader began, which the commit unit's checkpoint rule bounds. A pending layout step
is work of its own (below). The checks run in one
read transaction, so they judge one committed state of the file, and `from_connection` sets
`synchronous=FULL` before them, so a log that a refused connection folds into the file at close is synced as
any checkpoint is.

### What a refusal leaves unchanged

A refusal of `open` runs no statement that writes and creates nothing; a refusal of `from_connection` keeps
that promise for a connection that closes with the engine's default behavior, and a connection that the
caller set to skip the close checkpoint or keep its log can leave the engine's log and index after a
refusal. A store that was closed cleanly with no engine file beside it keeps its directory's names, lengths
and bytes through a refusal while no other connection has it open, which the acceptance case asserts for
every fixture; refused opens that overlap can leave the engine's empty log and index, which the next close
by a sole connection removes. A store that a killed writer left with a log may have that log folded
into the file when the refusing connection closes; its records, layout and header fields stay. A store
closed with the engine's persistent log option keeps its log and shared-memory files at close, and a refusal
may fold that log into the file and remove both: the promise of unchanged bytes covers stores with no engine
file beside them. The engine option that keeps the log at close stays unused, since with it every refused
store that had no log would gain two engine files. While a connection is open, the adapter opens no store
file through the standard library, since closing such a descriptor drops the process's locks on that file.

### Layout steps under `user_version`

The layout moves by ordered SQL steps in Rust source; the layout number is the count of steps a store has
run, and `user_version` and `meta.layout` both hold it. `create` runs every step in its one transaction.
`open` runs the pending steps in one transaction that also sets `user_version` and the `meta` row, so a step
that fails leaves the schema, `user_version` and the `meta` row as they were. A binary refuses a store whose
layout is above its own. A landed step's text is never edited, since the schema check compares the
statement text each store holds with a scratch build of the steps it ran, and a step only adds a table, a
column or an index; a later projection arrives as an added column, a partial index and a bounded backfill
outside `open`.
The runner takes its step list as a parameter, so a unit test passes a second step of its own and the crate
gains no public item for it. A store with pending steps is checked twice: once in the read transaction, then
again inside the `BEGIN IMMEDIATE` transaction under the write lock, and only the steps still pending there
run. After the steps the checks run once more inside that transaction, and the transaction commits only where
they find the full layout, so a step or a marker write that took no effect rolls back; a `BEGIN` or `COMMIT`
that leaves the connection's autocommit state unchanged fails its step. Where two processes open one older
store at once, the second to take the write lock finds the store
moved and opens it, or refuses it as newer where the first binary knows more steps, so a shorter step list
never lowers `user_version` or `meta.layout`. A step that changes `record` is work that grows with the table
(`ALTER TABLE ... ADD COLUMN` on a `STRICT` table checks every row, and `CREATE INDEX` reads every row), and
it runs once per store inside `open`'s write transaction; layout 1 has no pending step, and the first step
that changes `record` states its measured cost against the busy timeout. Where `COMMIT` reports an error
after the moved layout became durable (a caller's log hook can do that), the constructor returns `Failed`
for a store that moved, and the next `open` reads its layout.

### The store's clock

`now` returns the greatest of three values: the host's clock, the handle's last reading, and the
`clock_mark` of the `meta` row, which `now` reads with one statement. Readings on one handle are
nondecreasing whatever the host clock returns, and a mark that another process wrote raises every later
reading. Across handles and restarts, a reading is at least the mark it reads, and, with marks that only rise
(the commit unit's update), at least each mark committed before the call; until the
unit that adds commits raises the mark at each commit, the mark stays 0, so a second handle or a restarted
process can read an earlier time than the first handle read. A host reading ahead of true time holds the
handle's readings there until the host passes it. `now` returns `Unavailable` when the mark cannot be read
or is negative, and leaves its last reading as it was. `now` calls the host clock before it takes the
handle's lock, so the clock function runs outside the lock and may take its time. Every constructor takes
the host clock as an `Arc<dyn Fn() -> Timestamp + Send + Sync>`, a plain function value, and the crate
exports `system_clock`, the function the wiring passes. Raising the mark inside each commit belongs to the
unit that adds commits.

### One host, and the compiled-in engine alone on a live store

Every process that opens a store runs on the host that holds its files, on a local filesystem: the
write-ahead log needs memory shared between the processes. Only the engine compiled into the workspace opens
a live store, so no second engine version or build of other options reads or writes the file while a Tod
process holds it. A store directory has mode 0700 and each file in it 0600 whatever the process's umask:
`create` sets both modes explicitly, syncs the empty store file before the engine opens it, and the engine
gives its log and shared-memory files the mode of the store file. `create` names the store directory's
parent by its path twice, once to make the directory and once to sync it, and `open` reads the directory,
the store file and its engine files by name before the engine opens the file by name again; the caller
keeps the store directory and its ancestors in place, writable by the owner alone, for the life of the
handle, and processes of this binary alone create or replace entries in the store directory, since a
checked entry replaced between `open`'s read and the engine's open reaches the engine unchecked. `open` anchors a relative path at `./` before the engine sees it, since the compiled-in engine reads
a name that starts with `file:` as a URI.

The unit tests in `src/` keep their stores under the workspace's `target/` directory, found at compile time
from the crate's manifest directory, since the variable `CARGO_TARGET_TMPDIR` exists for integration tests
alone; no code of `src/` reads an environment variable at run time.

## Measures

### Bench targets print budgets, and a budget only tightens

The package `tod` holds one bench target for each of the six measures, named by the measure and declared with
`harness = false`, and sets `autobenches = false`, so the six `[[bench]]` tables are its whole set of bench
targets. Each target's `main` passes its own target name to `print_budget_line` of the package's library target,
which looks it up in the budget table `BUDGETS` and prints one line,
`tod-measure {"measure": "<name>", "value": <number>}`, with that budget as the value. Keying the lookup on the
target's own name makes each target print its own measure's budget, and a unit test ties every row of the table
to a `[[bench]]` table of its name. A bench target cannot reach a module of the binary, so the table stands in
the library.

| Measure | Unit, better | Budget |
|---|---|---|
| `burst_intake` | events/s, higher | 32 |
| `recovery_throughput` | items/s, higher | 32 |
| `oldest_pending_age` | s, lower | 60 |
| `bytes_per_event` | bytes, lower | 4096 |
| `hot_bytes` | bytes, lower | 409,600,000 |
| `cost_per_accepted_report` | usd, lower | decision 12 of the specification; `BUDGETS` in `crates/tod/src/lib.rs` holds it |

A budget is an estimate from the build plan, so every reading of these targets is a budget and is reported as
one. The ticket that builds a measure's path replaces that measure's budget with a measurement that is no worse
than the budget, and makes that measurement an acceptance line. A budget only tightens: a change that would
loosen one is a new entry here that names this one.

### No entry loosens a budget

This entry replaces the last sentence of "Bench targets print budgets, and a budget only tightens", which let a
new entry loosen a budget. A budget only tightens: a change may raise a higher-is-better budget or lower a
lower-is-better one, and no entry moves a budget the other way. The reason is the measure gate, which compares
each pull request's reading with its base's and holds a worse one, so a loosened budget could not land. A first
measurement above a budget goes to the campaign's lead.
