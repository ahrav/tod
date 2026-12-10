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
`DeliveryId`. The mapping keeps distinct native values of one source distinct, a mapped value never equals a
literal value or another mapped one, and the same native value gives the same value on every read, after a
restart and on every worker, so a repeated delivery reproduces its `DeliveryId`. A destination adapter uses the
same mapping for delivery and lookup. The adapter never truncates, since a cut would merge distinct deliveries
under `DeliveryId` dedupe. An intake adapter that cannot represent a delivery fails the read: it never skips the
delivery or reports a position past it. The mapping itself is the adapter ticket's to choose. Two types join the ticket's
list: `DeliveryKey`, the source's own key that `DeliveryId` pairs with its `SourceId`, and `Locator`, the pointer
half of `PayloadRef`.

### Adapter mappings reserve a separate namespace

This qualifies the mapping rule in "Labels are short lowercase names; text types are opaque bounded text".
An adapter that maps native values reserves a subset of valid outputs for mappings. It encodes literals in
that subset too, so a native delivery key equal to the mapped form of a longer key still gets a distinct
`DeliveryId`. The mapping must be stable across workers and restarts and one-to-one over the supported native
values. If the adapter cannot meet those conditions within the bound, it fails the read without advancing
or acknowledging the cursor.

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

This extends the cutover rule in "The operation id hashes four inputs and nothing else". A writer's guard set is
every encoding version that a writer that is not fenced can admit under, whether or not that version holds an
operation yet. A version joins the guard set of every writer that is not fenced before any writer makes it active,
and it stays in every guard set while a writer that admits under it can run, so a guard set never shrinks on a
rollback. A writer whose guard set lacks a version is fenced before that version becomes active, so a commit built
from a lookup taken before the activation fails its fence. Before admitting a request, a writer resolves the inputs
against every version of its guard set and every encoding version with retained operations. A match uses the
stored id, including for a confirmed operation. Only an absent action gets an id in the writer's active encoding,
and the commit that admits it settles the absence: it puts that id under `Expect::Absent` and carries a
`Check(key, Absent)` guard on the action's id under every other version of its guard set. Two writers with
different active encodings, during a forward cutover or a rollback, therefore cannot both admit the action: each
commit checks the key that the other puts, so the later of the two returns `Conflict`. A writer whose commit
returns `Conflict` resolves the inputs again and uses the stored id. The rule holds on every path that creates an
operation, `request_effect` and `commit_step` alike. The cutover fences writers that cannot perform this lookup,
including on rollback. Otherwise a repeat of a confirmed action could reach the destination under a second id.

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

### The wiring is three types

The wiring stands in `crates/tod-core/src/ports/wiring.rs`, named as `tod_core::ports::wiring`, and the kernel's
handle in `tod-kernel`; `ports/mod.rs` gains the line `pub mod wiring;` in its alphabetical place and stays a list
of modules, so the wiring is named by its path and no port file changes.

- `Ports` is a plain struct with one public `Arc<dyn Trait>` field for each of the six called ports, named by the
  port key (`record_store`, `blob_store`, `clock`, `entropy`, `intake`, `destination`). It derives `Clone` and is
  not `#[non_exhaustive]`, so a crate outside the core, such as the simulation rig, builds a `Ports` value from
  six trait objects of its own, each wrapping an adapter. A provisional port takes a field when a verb first
  calls it.
- `InMemoryPorts::new(seed)` builds the six in-memory adapters of a first worker over one fresh store: a
  store, a blob store, an intake and a destination that its workers share, and the worker's own clock, reading
  0, and the entropy stream of `seed`. `worker()` builds a further worker over the same rows, store clock, blob
  store, intake and destination, with a further store handle (`InMemoryRecordStore::worker`, so its own commit
  counter and kill control), a clock of its own reading 0 and an entropy stream of its own. `ports()` hands out
  the worker's `Ports`, and `record_store()`, `clock()`, `intake()` and `destination()` give the concrete
  adapters with their controls. The store clock moves by the store's `advance` and `set`, each worker's clock by
  its own, so a test moves the store's clock apart from every worker's clock.
- `Kernel { ports, worker }`, built by `Kernel::new(ports, worker)`, holds the ports of one worker and its
  `WorkerId` and nothing else, so a handle has no place to keep a grant, a lease or a cursor between calls: each
  verb reads authority from the store inside the call (I4, I6). Each worker has its own store handle, clock and
  entropy stream; the record rows, the store clock, the blob store, the intake and the destination, with their
  fault controls, are shared across the family.

A worker's entropy stream is a function of the seed and the ordinal of its `worker()` call: the `n`-th call on
any value built from one `new` (the first worker is ordinal 0) seeds SplitMix64 with `seed + n * S` modulo
2^64, where `S` is SplitMix64's increment `g` times 2^32. The `j`-th state of stream `n` is then
`seed + g * (n * 2^32 + j)`; `g` is odd, so multiplying by it is a bijection modulo 2^64, and two streams never
share a state while each takes fewer than 2^32 steps (2^31 draws) and fewer than 2^32 calls of `worker()` have
been made on the family, dropped workers counted. Past either bound two streams can meet; neither is checked,
since reaching one takes 2^31 draws on one worker or 2^32 store handles. SplitMix64's
output is a bijection of its state, and a minted id keeps the low 80 bits of a draw, the draw's second output
whole among them, so two workers that mint in one millisecond mint different ids within those bounds, for
certain. The wiring names the increment as `SPLIT_MIX_INCREMENT`, a copy of the one `InMemoryEntropy` adds, and a
unit test ties the two: a seed two increments ahead gives the second draw of the first seed. A second test pins
the seed formula with the stride written out, for seeds 7 and `u64::MAX`, a worker's worker among them. The
ordinals are counted on the shared family, so one seed and one order of `worker()` calls give every worker the
same stream of draws; the same ids also need the same clock reading at each mint and the same order of draws,
so a driver that replays ids makes its `worker()` calls from one thread in one order.

## Kernel verbs

### Fifteen verbs on one handle, split between the run and the host

`Kernel`, in `crates/tod-kernel/src/lib.rs`, has the fifteen verbs of decision 8 of the specification as methods,
each returning `Result<T, KernelError>`, in six directory modules, each a `mod.rs`, because the measures select
changes by these directory names:

| Module | Verb | Takes | Returns |
|---|---|---|---|
| `intake/` | `intake` | `&SourceId`, `max: usize` | `IntakeOutcome` |
| `intake/` | `intake_health` | `&SourceId` | `IntakeHealth` |
| `router/` | `bind` | `EventId` | `Option<TaskId>` |
| `leases/` | `claim` | `TaskId` | `Lease` |
| `tasks/` | `commit_step` | `&Lease`, `Step` | `()` |
| `tasks/` | `register_wait` | `&Lease`, `WaitRequest` | `WaitState` |
| `tasks/` | `settle_wait` | `CorrelationId`, `Settlement` | `SettleOutcome` |
| `tasks/` | `cancel_task` | `TaskId` | `()` |
| `tasks/` | `run_tool` | `&Lease`, `ToolRequest` | `CorrelationId` |
| `ledger/` | `request_effect` | `&Lease`, `EffectRequest` | `OperationId` |
| `ledger/` | `dispatch` | `&Lease`, `OperationId` | `OperationState` |
| `ledger/` | `record_receipt` | `OperationId`, `Receipt` | `OperationState` |
| `ledger/` | `reconcile` | `OperationId` | `OperationState` |
| `ledger/` | `ask_person` | `&Lease`, `Question` | `CorrelationId` |
| `gate/` | `read` | actor `TaskId`, `&Key` | `Record` |

The run-side verbs, the ones a model session's run calls, are `read`, `commit_step`, `run_tool`,
`request_effect`, `register_wait` and `ask_person`; the other nine are the host's, which the host calls on an
event, a deadline or a receipt. The run-side verbs other than `read` take the lease, and every commit they make
carries its token. Of the host's verbs only `dispatch` takes a lease: it refuses a cancelled task first, then
fences its dispatch mark, so a stale token returns `LeaseLost` before any destination call. The other eight take
none, so a receipt, a reconcile, a settlement, intake, `bind`, a claim and a cancel land whoever holds the task. A verb takes a lease by reference and a request by value, and a kernel
handle keeps nothing between calls. `read` returns the record without its store version, because the gate
admits a record and the version is the store's concern.

At M0 every body returns `KernelError::NotBuilt` and writes nothing. One unit test of `tod-kernel` calls
`run_tool` and `ask_person`, which stay `NotBuilt` through the reference kernel, on fresh in-memory ports and
finds the store empty with no commit counted (A6); a second calls the other thirteen, with one arrival pushed
first, and finds the store empty, no commit counted, no send, the source unacknowledged and the arrival still
readable. The reference kernel edits or retires the second as its bodies land. The bodies read neither field of
`Kernel` nor any parameter, so the struct carries `#[expect(dead_code)]` and each module's `impl` block
`#[expect(unused_variables)]`, each with its reason; `run_tool` and `ask_person` stand in `impl` blocks of their
own, so the expectation of each other block lapses once the reference kernel's bodies read its parameters. An
`expect` warns once its lint no longer fires, so the reference kernel removes each one as it lapses.
`tod-kernel` depends on `tod-core` alone, and no file under `crates/tod-core/src/` names `tod_kernel` (C2).

### Six asserted refusals and `NotBuilt`

`KernelError` holds `NotBuilt` and the six variants the sealed invariant file asserts: `Denied(DenialKind)`, with
`DenialKind::Read` or `Publish`, `LeaseLost`, `LeaseHeld`, `TaskCancelled`, `OutcomeUnknown` and
`SourceUnreadable`. Each is a unit variant but `Denied`, so the sealed file compares a result with `assert_eq!`
against the exact variant. Both enums derive `Debug`, `Clone`, `PartialEq` and `Eq` and carry
`#[non_exhaustive]`, so the reference kernel adds the variants its bodies need for other failures, such as a
store that is unavailable, as additions. `KernelError` implements `Display` and `std::error::Error`.
`NotBuilt` satisfies no assertion of the sealed file, which asserts exact refusals, so every case fails by an
assertion at M0.

Once built, each asserted refusal comes from these verbs, by decision 8 of the specification; the reference
kernel may add variants of its own:

- `NotBuilt`: every verb at M0; `run_tool` and `ask_person` through the reference kernel.
- `Denied(Read)`: `read`, for a record whose compartment, or a cited source's, the actor's effective authority
  lacks, for a chain past `NOTE_CHAIN_DEPTH` and for an input the gate cannot resolve. `Denied(Publish)`:
  `dispatch`, when the publish set of the task's effective authority lacks the destination.
- `LeaseLost`: `commit_step`, `register_wait`, `request_effect` and `dispatch`, from the store's `Fenced` result
  alone.
- `LeaseHeld`: `claim`, from a read that shows another worker's live lease; a lost claim race is read again.
- `TaskCancelled`: `dispatch` on a cancelled task, before the fence is consulted.
- `OutcomeUnknown`: `dispatch` on an operation already `Unknown`, which writes nothing and sends nothing. What
  the call that first meets an unknown outcome returns is the reference kernel's choice; it stores `Unknown`.
- `SourceUnreadable`: `intake`, when a read of the source fails; chunks committed earlier in the call stay.

### `bind` returns an optional task id

The table of decision 8 gives `bind` a task id, and the text under it has an event that stays unbound. `bind`
returns the task the event names; otherwise the task of the registered wait that carries the event's correlation
id; otherwise, for an event with no correlation id, a new task. An event with a correlation id and no registered
wait stays `Pending` and starts no task. `Option<TaskId>` states both: `Some` for the task the event is bound to,
`None` for an event that stays unbound.

### The verbs' types are plain values in `tod_core::verbs`

The request and outcome types stand in `crates/tod-core/src/verbs.rs`, declared in the crate root, since the
kernel and every later crate build them and the sealed file reads them. Each is a plain struct or enum with
public fields, as the records are; each struct has `new`, `Lease` included, so the sealed file builds a value
without a struct literal, and a field added later gets a default that `new` assigns. `new` takes every field in
field order, except `IntakeHealth::new`, which takes `state`, `position` and `pending` and starts
`checked_at`, `last_failure` and `oldest_pending_at` empty, as a record's constructor starts an `Option` field,
so the producer sets those three by name and no two `Option<Timestamp>` arguments stand side by side. The
constructors are plain functions, not `const fn`, as the records' are, so a later default may be a value that
only a runtime call builds. All derive `Debug`, `Clone`, `PartialEq` and `Eq`. `HealthState` and `SettleOutcome`
carry `#[non_exhaustive]`; the others stay exhaustive. The types carry no `schema_version`: `SchemaVersion`
versions a stored record's form, and these values are call arguments and results that no store holds, as an
`Arrival` is.

| Type | Fields or variants |
|---|---|
| `Lease` | `task: TaskId`, `token: FencingToken`, `expires_at: Timestamp` |
| `Step` | `handled: Vec<EventId>`, `waits: Vec<WaitRequest>`, `effects: Vec<EffectRequest>`, `then: StepEnd` |
| `StepEnd` | `Continue`, `Park` (into `Waiting`), `Finish` (as `Done`) |
| `WaitRequest` | `correlation_id`, `trigger`, `deadline: Timestamp`, `cancel_rule`: the `Wait` fields the run supplies, without `task`, `state` and the common fields |
| `Settlement` | `Completion(EventId)`, `Timeout` |
| `SettleOutcome` | `Settled`, `AlreadySettled(WaitState)` with the stored state, never `Open`, `NotRegistered` |
| `ToolRequest` | `input: Vec<u8>` |
| `EffectRequest` | `kind: EffectKind`, `destination: DestinationId`, `payload: Vec<u8>` |
| `Question` | `text: Statement` |
| `IntakeHealth` | `state: HealthState`, `position`, `checked_at`, `last_failure`, `pending: usize`, `oldest_pending_at` |
| `HealthState` | `Stale`, `Unreadable`, `Busy`, `Quiet` |
| `IntakeOutcome` | `stored: Vec<EventId>`, `duplicates: usize`, `position: Position` |

`IntakeHealth` carries the five values of evidence of decision 8: the stored position, the store time of the last
good check, the last failed read, the count of the source's pending events and the oldest stored `created_at`
among them. Its state is judged in this order: `Stale` when the store's clock is more than the cursor's
`stale_after_ms` past the last good check, or past the cursor's `created_at` before any check; else `Unreadable`
when a failure is stored; else `Busy` with pending events; else `Quiet`. Whether a failed attempt also counts as a
sign of life, so a long outage reads `Unreadable`, is package 8's to fix. A `WaitRequest`'s `deadline` is a time
of the store's clock, which judges the timeout; no time of a worker's `Clock` is stored.
`IntakeOutcome` lists the events one call stored, counts in `duplicates` every delivery the call skipped as a
repeat of an earlier delivery, in the same chunk or already committed, and gives the position its last commit
stored. The two counts are `usize`, as `max`, the length of `stored` and the two count bounds are,
so a case compares them with no conversion. `commit_step` returns `()`, as decision 8's table gives it: the ids of
the waits and operations a step creates are read through the store, scanned by task. `Settlement` is the second
input of `settle_wait`, a completion event or the deadline; the timeout is judged by the store's clock, so it
carries no time. A `ToolRequest` carries the tool call as opaque bytes, as an arrival carries its payload; the
package that builds `run_tool` and the `Runner` port fixes their encoding. A `Question` carries its text as a
`Statement`, the core's bounded text of 4,096 bytes; both verbs stay
`NotBuilt` through the reference kernel, and a later package that builds them adds the fields it needs with
defaults.

The module also holds two of the four bounds of decision 6, each a public constant the sealed file reads:
`LEASE_TERM_MS` (30,000, the lease term in milliseconds of the store's clock) and `NOTE_CHAIN_DEPTH` (8, the most
citations a read follows along any one chain from the note it reads; the read checks every source it reaches and
denies a read that meets a longer chain). A unit test pins both values. The other two stand with their ports,
`TRANSACTION_BOUND` in
the record store's file and `COMMIT_BOUND` in the intake's. The lease term is a count of milliseconds, as
`SourceCursor.stale_after_ms` is, because every stored time is a `Timestamp` in milliseconds.

### The state machines' edges are pure functions of the core

Decision 9 of the specification gives the edges of the wait, operation and task state machines, and the
reference kernel moves every record through them, so `crates/tod-core/src/machines.rs` holds one pure function
for each machine, which the bounded proofs of the next milestone take as their subject. Each takes the stored
state and the state a verb moves the record to, and returns the new state or `Refused { from, to }`:

- `machines::wait(from, to)`: `Open` to `Completed`, `TimedOut` or `Cancelled`. A settled wait refuses every
  settlement, so the first settlement stands.
- `machines::operation(from, to)`: `Intended` to `Dispatched`; `Dispatched` to `Confirmed`, `Failed` or
  `Unknown`; `Unknown` to `Confirmed` or `Failed`. `Confirmed` and `Failed` are final, and `Unknown` refuses
  dispatch, so an unknown outcome is never sent again.
- `machines::task(from, to, open_wait)`: a claim enters `Running` from `Pending`, `Running` and `Waiting`; a step
  continues in `Running`, parks from `Running` into `Waiting` only when `open_wait` says the task holds an open
  wait once the move lands, or finishes from `Running` as `Done`; a settlement returns `Waiting` to `Pending`; a
  cancel enters `Cancelled` from `Pending`, `Running` and `Waiting`. `Done` and `Cancelled` are final.

The claim edge from `Waiting` is this kernel's reading of "claim enters `Running`": a successor takes a parked
task over by a claim, as the takeover of the sealed file does, and the parked task's wait stays open and
settles as before. A write that keeps a state, such as a new payload of an `Intended` operation or a step that
continues a running task, calls the function with equal states only where the edge list holds that pair
(`Running` to `Running`). The unit tests judge every pair of states of each machine against the written list of
legal edges, both values of `open_wait` for the task. Each function matches the source state exhaustively, so a
new state fails the build at that match, and `Refused` implements `Display` and `Error`.

### The reference kernel's verb bodies

Thirteen verbs have bodies; `run_tool` and `ask_person` keep returning `NotBuilt`. For those thirteen this entry
replaces the paragraph "At M0 every body returns `KernelError::NotBuilt`" of "Fifteen verbs on one handle": the
lint expectations of the built bodies are gone, and the unit test that called them retires. The kernel's own
tests in `crates/tod-kernel/tests/verbs.rs` call the bodies, and the sealed file calls them once the two test
tickets' changes stand on this branch.

Each verb reads what it needs through the record store, plans a transaction from those reads, and commits it.
`intake` commits once for each chunk and once for a failed read, `cancel_task` commits the task and then its
waits in batches, and `dispatch` commits its mark before the destination call and its outcome after it; an error
in one phase keeps the commits of the phases before it. A commit that returns `Conflict` means another handle
wrote first, so the verb plans that transaction again from fresh reads; a plan whose reads disagree with each
other, as `read`, `intake_health` and the dispatch mark check, starts over the same way. Each transaction gets up
to eight plans, and then the verb returns `Contended`. A failure the verb cannot store as an outcome ends it with
an error and no panic. `dispatch` stores a destination's refusal or unknown outcome and returns the stored state,
which can be an outcome another handle stored first; `intake` stores a failed read unless the cursor holds newer
evidence and returns `SourceUnreadable`; an error of that storing commit, `Contended` or `Unavailable` among them,
takes the place of the answer. A row of another record variant under a key of a loaded type breaks the store's
contract and ends the verb with `Unavailable`. `Unavailable` from a commit says nothing on whether the commit
applied: the verb acknowledges nothing and sends nothing on it, and the next call reads the store before it
acts. A `Park` or `Finish` step whose commit applied and reported `Unavailable` is refused when it runs again:
with `IllegalTransition` where the task stands `Waiting`, `Pending` after a wake, or `Done`, and with
`LeaseLost` after a cancel or another claim. The task's state alone then may not tell whether the step applied;
its handled events and new waits show it. The kernel
reads time through `RecordStore::now` and the worker's `Clock` (for the time prefix of a minted id only),
randomness through `Entropy`, keeps no state between calls and iterates ordered collections only.

`KernelError` gains the variants for failures outside the six asserted ones: `Unavailable` (a port or the store
failed the call), `NotFound(Key)` (a record the call names is absent), `NotDue` (a timeout before the deadline by
the store's clock), `IllegalTransition` (the state machine refuses the move, a step or a new wait or intent names
a task that is not `Running`, or a finish would leave an operation unsent), `WrongTask` (an event a step marks handled that is not bound to the lease's task, an operation of
another task, or a completion bound to another task than the wait's), `NotCorrelated` (a completion event that
lacks the wait's correlation id), `PayloadMissing` (the blob store lacks an operation's payload), `TooLarge` (a
commit past the transaction bound), `Contended`, `OutOfRange` (a clock past an id's time range, a fencing token at
its largest value, or a lease expiry with no later store time) and `NotLeased` (a lease whose token matches a
task that no claim has granted). Minting returns `OutOfRange` on `None` and never unwraps.

- **Leases.** A lease is live while the store's clock stands at or before `lease_expires_at`; another worker's
  claim returns `LeaseHeld` then and is granted once the clock passes it. The holder's own claim is granted
  again with a new token. Each grant raises the token and sets the expiry to the store's time plus
  `LEASE_TERM_MS`; a grant whose expiry would leave no later store time is refused with `OutOfRange`, so every
  lease can pass. A fenced verb reads the task first; where the stored token differs from the lease's, it
  commits the bare fence, so `LeaseLost` comes from the store's `Fenced` result and a stale holder's call writes
  nothing. A matching token on a task with no lease holder, or with one of its two lease fields set alone, is
  refused with `NotLeased`. `commit_step` acts on a
  `Running` task only, after the token check. `register_wait` and `request_effect` answer a registered
  correlation id or an operation past `Intended` from the store under any current lease, as decision 8's repeat
  rule says, and need a `Running` task for a new wait or a new or replaced intent. Such an answer reads the task
  again after the record and returns only where the task's version stands, so the lease and the answer held
  together; a moved task starts the plan over, where a stale token gives `LeaseLost`. `dispatch` refuses a
  `Cancelled` task with `TaskCancelled` and acts on a task in any other state whose stored token is the lease's,
  a `Pending` task that a settlement woke among them, so an intent of a park step is still sent. The commits of
  `register_wait` and `dispatch`'s mark check the task's store version before the fence, and `request_effect`
  puts the task unchanged under its version, so a cancel, a takeover, a finish or a change of the task's scope
  between the read and the commit makes the verb read the task again; `commit_step` puts the task under its
  version. A step, a park and a finish leave the lease fields as
  they are, so after a wake another worker's claim waits for the stored expiry, up to `LEASE_TERM_MS` after the
  last claim, while the holder's own claim is granted at once. Package 3 owns lease release and that wake
  latency.
- **`commit_step`** refuses a task that is not `Running` before any plan or blob put, so a parked or woken task
  runs again by a claim, the holder's own included, and a step on it before that claim is `IllegalTransition`.
  It then plans the step's waits, as `register_wait` does, then the handled events, then the effects, keeping
  the last request of each operation id, as `request_effect` does, then the task's move through
  `machines::task`. A handled event that is not bound to the lease's task refuses the step with `WrongTask`, and
  every other listed event is marked, by the lead's ruling on request `11-review-spec-readings`: an event bound
  to the task and carrying a correlation id is the run's to handle, and invariant 1 is an atomicity rule, so a
  `Continue` step with no wait and no intent marks its events in the commit of the task's own record. Whether a
  step may handle such a completion before its wait registers is the tasks, leases and waits package's. A
  park that rests on an open wait stored before the step checks that wait's version in its commit, so a
  settlement that lands first makes the park read again and find no open wait; a witness the step itself puts
  under `Absent` takes no check, since that put conflicts and the plan runs again. The move is judged before any
  payload is stored. A `Finish` step is refused with `IllegalTransition` while the task would keep an operation
  that is `Intended` or `Dispatched`, its own new intents included, because no claim grants a `Done` task a lease
  to send it; `request_effect`'s task put makes a finish that read the task before a new intent read it again. A
  `Finish` step may carry new waits; they settle as any wait does, and a settlement wakes only a `Waiting` task.
- **`register_wait`** takes as the early completion the first pending event, in key order, that carries the
  correlation id and is unbound or bound to the task; the registering commit marks it handled and binds it to
  the task.
- **`settle_wait`** refuses a completion event that lacks the wait's correlation id with `NotCorrelated` and
  one bound to another task than the wait's with `WrongTask`, binds an unbound completion event to the wait's
  task, and returns a `Waiting` task to `Pending` in the same commit. A settlement that reads the task in another
  state checks the task's version, so a park that lands first makes the settlement read again and wake it.
- **`cancel_task`** raises the token in its first commit, then cancels the open waits, at most
  `TRANSACTION_BOUND` in each further commit. A cancel of a cancelled task commits only the waits a crash left
  open; a cancel of a `Done` task is `IllegalTransition`.
- **`intake`** dedupes against the source's stored events, read by one scan for each chunk, and stores each new
  payload in the blob store before the chunk's commit. It reads chunks until a chunk consumes no delivery or the
  call has consumed `max`, so a source that returns short pages is read to its end. It acknowledges through the
  stored position after every good check, an empty one included, so an acknowledgement lost to a crash between a
  commit and its `ack` is made again by the next check. A chunk's check carries a store reading taken when the
  read returned, and its events one taken after their payloads were stored, before the commit; a failed read
  carries a store reading taken after the read returned, with the cursor version read after it. A failed read is
  stored on the cursor by a commit of its own, retried on a conflict without a second read, unless the cursor
  already holds a good check or a failure later than it, or as old while the cursor's version has moved past the
  one read after the failure; an error of that commit, `Contended` or `Unavailable`, returns in place of
  `SourceUnreadable`. A read that returns nothing scans no event. Each other scan reads every stored event, so the
  time of a chunk grows with the stored history; a measure of intake states the stored event count beside its
  figure.
- **`intake_health`** reads the cursor, the store's clock, the source's pending events and the clock again, then
  the cursor's version again; a staleness verdict that differs between the two clock readings, or a changed
  version, starts the reads over, up to eight times, and then the call returns `Contended`, so one answer
  describes one cursor at the instant of the scan.
- **`request_effect`** derives the operation id from the compartment and the `serves` value of the task's
  stored record, never from the request. The lead's ruling on the operation id of a goal action
  (`ask:goal-operation-id`) adds the task's id as a fifth input of `OperationId::derive` on the supporting
  types' branch; when that change reaches this branch, `operation_id` in `ledger/` passes the stored task's id.

- **`dispatch`** refuses an operation whose store version leaves no room for the mark and the outcome commit
  with `OutOfRange`. It checks the publish set of the task's effective authority before any destination call: on
  `Dispatched` it looks the write up only after that check, so a revoked grant calls the destination neither
  for a lookup nor for a send. Before a denial and before a lookup, it reads the task, the operation and each
  scope of the chain again and starts the plan over where a version changed, so both rest on rows that held
  together at one instant; a grant changed after that instant is not undone. It commits the dispatch mark with a check on the task's version, the fence, a
  check on the version of each scope it read for the publish set, and the operation's put. On `Dispatched` with
  no held write it commits the same guards with a put of the operation unchanged, which raises its version, then
  delivers again under the same id. A destination error of kind `Unavailable` took no effect, so the operation
  stays `Dispatched` and the call returns `Unavailable`; `OutcomeUnknown` and every other kind store `Unknown`.
  `Refused` stores `Failed` only for a first send whose mark still holds the operation's version: a send again,
  or a first send after which another send was admitted, stores `Unknown`, since that other send can still land
  and `Failed` is final. The outcome commit carries no fence, as a receipt does, because a receipt is a fact of
  the destination; where it meets `Conflict`, the verb reads the operation again and keeps the stored state
  wherever `machines::operation` refuses the move from it. The fence is judged at the mark, and the send follows
  that commit. So "at most one write" rests on the `Destination` contract of one held write for each operation
  id. `deliver` is called again for an id after an `Unavailable` answer, after a mark whose send never ran, and,
  where a holder pauses between its mark and its send, in overlap with a successor whose lookup found no write.
  The kernel cannot tell an `Unavailable` send that took no effect from one still in flight, so a refusal of the
  send again stores `Unknown`; with no write held and no receipt, `reconcile` leaves that `Unknown` as it stands,
  and package 4 owns its settlement. The sealed cases reach no commit inside another running verb, and the
  simulation rig of the next increment does.
- **`record_receipt`** returns `Confirmed` unchanged for a repeated receipt and refuses a receipt for an
  `Intended` or `Failed` operation with `IllegalTransition`. **`reconcile`** looks up `Dispatched` and `Unknown`
  operations only.
- **`read`** denies a key that holds no record, a scope chain that returns to a scope it holds or holds an
  ill-formed scope (its `scope` other than its `id`), and a missing cited record, all as `Denied(Read)`. It follows citations through notes only; another cited record is a leaf
  whose compartment it checks. A source admitted at some depth is skipped when it is reached again at that depth
  or nearer and checked again when it is reached deeper, so a chain longer than `NOTE_CHAIN_DEPTH` denies in
  every order of the sources, and the citation walk of one pass makes at most one store read for each cited key
  and depth. After a pass that admits or denies, `read` reads the version of every row the pass used again, one
  read each: the actor's task, each scope, the record and each cited source, an absent key as absent. Equal
  versions show that the rows held their values together at one instant; a changed version starts a fresh pass,
  up to eight, and then the read returns `Contended`. A pass that fails on a port error returns that error.

### Three behaviors of the reference kernel's own choice

These three are no contract; the sealed file observes none of them, and the later package named with each fixes
it.

- The `dispatch` call that first meets an outcome it cannot establish stores `Unknown` and returns `Ok` with the
  state `Unknown`; a later call returns `OutcomeUnknown`. Package 4 fixes what the first call returns.
- A failed intake attempt counts as a sign of life beside a good check: `intake_health` judges staleness from the
  later of `checked_at` and the last failure's time, so a long outage of a source reads `Unreadable` while failed
  reads keep arriving within `stale_after_ms` of each other, and `Stale` once the newest attempt, good or failed,
  is older than that bound. Package 8 fixes it.
- The order of `dispatch`'s refusals beyond the contract pair (a cancelled task is refused with `TaskCancelled`
  before the fence is consulted): then `LeaseLost` from the fence, `NotLeased`, `NotFound` for the operation,
  `WrongTask`, the operation's state (`OutcomeUnknown` on `Unknown`), `Denied(Publish)`, and `PayloadMissing`.
  Package 4 fixes it.

### `commit_step` refuses two steps, by the decision panel's ruling

This entry replaces the two readings of decision 8 that the bullet on `commit_step` in "The reference kernel's
verb bodies" keeps on the lead's ruling on request `11-review-spec-readings`: that a step may mark handled an
event bound to its task that carries a correlation id, and that a `Continue` step with no wait and no intent
marks its events in the commit of the task's own record. The campaign's decision panel ruled against that
reading, and `commit_step` refuses both steps with `KernelError::IllegalTransition`, before any blob put or
commit, as commit `3683f89` had it.

- **A completion before its wait (invariant 3, three seats of three).** A pending event that carries a
  correlation id is a completion, and it is consumed only by settling a wait. `commit_step` refuses to mark such
  an event handled while no wait for its correlation id is stored or stands among the step's own waits. A
  completion that arrives before its wait registers stays observable as a pending event; a step that marked it
  handled first would let a later `register_wait` open a wait that times out, and a successor with the
  transcript discarded could not find the completion. A step that holds the wait plans it as `register_wait`
  does, so the event completes that wait in the step's commit.
- **A handled mark with nothing that continues it (invariant 1, two seats of three).** A handled mark needs, in
  the same commit, what continues the event: a wait, an operation intent, or the task's end, a finish as `Done`
  or a park into `Waiting`. `commit_step` refuses a `Continue` step that marks an event handled and holds no wait
  and no intent, so what comes next never lives in a transcript alone. The dissenting seat would have kept the
  lead's reading: a wait or an intent that its own verb stored before the step is a safe order, and this refusal
  refuses it too.

Open for the tasks, leases and waits package: whether such a completion stays pending for good when no wait for
its correlation id ever registers, and whether a step may cite a wait or an intent stored before it as what
continues its events.

## Invariant tests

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
