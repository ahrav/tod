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
`tod-core` alone: `blake3` and its native build keep their own `unsafe` code and checks, and the integration test
`crates/tod-core/tests/rebuild_reservation.rs`, a crate of its own, holds a test allocator with `unsafe` code,
recorded in the trace entry's "The reservation test binary holds unsafe code of its own". `tod-kernel`, the other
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

## Stored form

### `serde` and `postcard` join `blake3` in the core

This replaces "`blake3` is the core's one dependency": the core's `[dependencies]` now hold `blake3`, `serde` and
`postcard`, each with its default features off. `serde` 1.0 (resolved 1.0.230, features `derive` and `alloc`) gives
every stored type but the eleven minted ids one derived, reviewed encoding (the minted ids' 16 bytes are written by
hand, as "Constrained types decode through their checks" records), since a hand-written encoder for eleven records
and their supporting types would take far more than a hundred lines. `postcard` 1.2 (resolved 1.2.0, feature
`alloc`) gives that encoding a published, stable wire format, version 1.1 of its specification, with no field names
and no map, so a body holds the field values alone in field order. `cargo tree -p tod-core -e normal,build` counts 6
crates under `serde` (`serde_core`, `serde_derive`, `proc-macro2`, `quote`, `syn`, `unicode-ident`) and 10 under
`postcard` (`cobs`, `thiserror`, `thiserror-impl`, and `serde` with its 6), so the core's graph grows by 11 crates,
from 9 to 20 on the aarch64 host; the graph across every target adds the same 11. `Cargo.lock` gains 13 package
versions: those 11, and `embedded-io` 0.4.0 and 0.6.1, which `postcard` names as optional dependencies behind
features this workspace leaves off, so the lock file records them and no target builds them. Each of the 13 is
licensed `MIT OR Apache-2.0` (`unicode-ident` adds `Unicode-3.0`), and `cargo deny check` under the campaign's
policy reports advisories, bans, licenses and sources ok. Neither crate reads a clock, a file or the network; the
core stays free of I/O.

`serde_json` 1.0 (resolved 1.0.157, default features off, feature `alloc`) is a dev-dependency of the core alone:
one test reads a `PortError` back in a format that tells a struct from a tuple, which a hand-written serializer
would take far more than a hundred lines to give. It adds 4 crates to the test graph (`serde_json`, `itoa`,
`memchr`, `zmij`), licensed `MIT OR Apache-2.0`, `Unlicense OR MIT` (`memchr`) and `MIT` (`zmij`), which
`cargo deny check` accepts; no build of the core outside its tests compiles them.

### A stored body is a tag and the record's struct

`crates/tod-core/src/records/form.rs` defines the bytes of every record, with its cases under `records::form::`.
`encode(&Record)` gives the varint of the record's `schema_version`, the tag, followed by the `postcard` encoding
of the record's struct, and `decode(RecordKind, &[u8])` reads it back. The form level is `SchemaVersion::INITIAL`,
the version every record constructor stamps; it is 1 and serves all eleven kinds, and the form adds no second
constant. `encode` refuses a record whose `schema_version` is not the level with `FormError::NotCurrent`, and a
record whose body would pass `MAX_BODY_LEN` with `FormError::TooLarge`. A put whose record `encode` refuses, for
either cause, is `Invalid` on every adapter of the record store: the specification's commit order names that one
cause, "a put whose record `encode` refuses", which holds both, so `Invalid` still gains the one cause its C5
names. In this change no adapter calls `encode` yet: the in-memory adapter and the conformance suite of the record
store stay as they are. The SQLite adapter's unit wires `encode` into its puts; the unit of the indexed reads,
which adds the off-level rule to the suite and changes the one suite helper that raises a record's version, adds
the in-memory refusal through `encode` and a suite rule that a record whose body is `MAX_BODY_LEN` bytes lands and
a transaction holding one a byte longer is `Invalid` and applies none of its puts, on both adapters.

`decode` refuses, in this order: bytes that end inside the tag (`Truncated`) or a tag varint longer than a `u64`
(`Malformed`); a tag of 0 (`ZeroTag`); a tag above the level, with `NotCanonical` where its varint carries a
needless byte, which no writer gives, and otherwise with `NewerThanReader` and the kind and both versions, since a
read followed by a put would drop the fields of the newer level; bytes longer than `MAX_BODY_LEN` (`TooLarge`), so
a newer body is named as newer whatever its length; then, while reading the struct, a cut body (`Truncated`), a
field whose bytes break the wire format (`Malformed`) and a field value its type refuses (`InvalidValue`); a
trailing byte (`TrailingBytes`); and last, for a body that decoded whole, a valid `schema_version` other than its
tag (`TagMismatch`), and then a body other than the record's own (`NotCanonical`). A body
`schema_version` of 0 is a value `SchemaVersion` refuses, so it gives `InvalidValue` while the struct is read and
never reaches the tag comparison. A lower tag will select a frozen copy of that level's shape and fill each later
field with its default; level 1 has no lower level, so no such copy exists yet. At level 1 every accepted body
yields a record at the current level. `FormError` is `#[non_exhaustive]`.

`decode` refuses a body that is not the one `encode` gives for the record it decodes to (`NotCanonical`). The
wire format reads a varint with a needless byte and a set out of order or with a repeated member, and each of these
decodes to a record whose own body differs from the stored one. Refusing them keeps one body for each record of a
kind at a level, so within one kind and level the stored bytes are a function of the value alone in both
directions; the check costs one encode for each decode. A body holds no kind code: the kind comes from the store's
row, bytes written for one kind may decode as another, and a successful decode does not establish the kind, so a
store compares the decoded record's key with its row's key. A body of a lower level, once one exists, is compared
with the encoding of its frozen value at its own level, before the value is filled up to the current shape.
A field whose bytes break the wire format (a varint longer than its type, an option or `bool` byte above 1, text
outside UTF-8) gives `Malformed`, and a value its type refuses, a variant past an enum's last among them, gives
`InvalidValue`.

### A body is at most 1 MiB

`MAX_BODY_LEN` is 1,048,576 bytes. `decode` refuses longer bytes at the current level after it reads the tag and
before it reads any field, and `encode` writes through a `postcard` output that fails at the first byte past the
bound, so a record whose body would be longer gives `TooLarge`, and every body `encode` writes is one `decode`
reads. That output grows by doubling with each request capped at the bound, so the buffer it asks for never
passes 1 MiB; the allocator may round a request up. A record is metadata: it holds no payload bytes, only a
reference to them, a blob's hash or a locator with the hash a fetch is checked against, and the longest single
text of a record is 4,096 bytes, so the bound holds some 250 texts at their longest or some 60,000 ids in one
list.

The bound limits what one decode builds, and the heap that build takes is an estimate, not a ceiling the code
enforces. The extreme is a list of one-byte aliases: a body at the bound holds about 524,000 of them, two stored
bytes each. On a 64-bit target whose allocator gives at least 32 bytes for each allocation, as glibc's does, each
becomes a 24-byte `String` in the list's buffer and a 32-byte allocation, and the buffer grows by doubling from
the first capacity `serde` reserves from the stored count, at most 1 MiB, to about 700,000 members, so after the
decode the list holds about 17 MiB of buffer and 17 MiB of strings. While the buffer regrows, the old and the new
buffer stand together, and the canonical check then re-encodes a body of up to 1 MiB, so the peak stands some MiB
above that figure; other allocators give other figures.

The bound is part of the stored form. Lowering it would leave stored bodies unreadable, so it never falls. Raising
it changes the values the stored form accepts, so once the stability rules bind it is a level change, and the
first raise designs its rollout as a level raise does: it splits the bound `decode` reads from the bound `encode`
writes, and the release that reads the higher bound ships before the release that writes it. Until then a reader
of the lower bound refuses a longer body at its own level with `TooLarge`, and a body at a newer level with
`NewerThanReader`.

### Constrained types decode through their checks

No refused value is built by a decode. Each constrained type decodes through a public validating conversion by
`#[serde(try_from = ..)]` above the type: the five labels and the ten bounded texts from a `String`, refused with
their `TextError`; `SchemaVersion` and `GoalVersion` from a `u64`, refused below their start with `CounterError`
(`FencingToken` shares the definition and accepts every value); and `PortError` from its kind and detail. The
labels', the texts' and the counters' conversions accept exactly what their type's `new` accepts. `PortError`'s
keeps a detail of up to `PortError::MAX_DETAIL_LEN` bytes, the empty detail and one at the bound among them, as
stored, and refuses a longer one with `port_error::DetailTooLong` where `PortError::new` cuts it, so a stored detail
is read back whole or not at all. `decode` reports each refusal as `InvalidValue`. `DeliveryId` decodes through its
two bounded texts: its own constructor checks nothing beyond them. A stored `Position` of 0 decodes as
`Position::START`, as "Position zero is reserved for the start cursor" has it, so a position has no invalid stored
value; a minted id, a hash and an operation id are any bytes of their length.

The stored types' `serde` impls serve the stored form. `PortError` reads the shape it writes: it writes a struct
of its two fields and reads from a private struct of the same name, fields and field order, which the conversion
then checks; `postcard` gives the two shapes one byte sequence, and a test reads a `PortError` and a
`SourceCursor` that holds one back through `serde_json`, which tells a struct from a tuple. A label, a bounded
text and a counter write a newtype struct and read their inner value, so they read back in a format whose newtype
structs are transparent, `postcard` and `serde_json` among them, which a test pins for one of each; a format that
tells a newtype struct from its inner value reads none of them back. Every decode bounds its input by
`MAX_BODY_LEN`; a caller that runs a stored type's `Deserialize` on other input bounds that input itself.

The `serde` derive is an attribute line of its own, `#[derive(serde::Serialize, serde::Deserialize)]`, first among
a stored type's attributes, above its doc comment, with its `#[serde(try_from = ..)]` line, where it has one,
directly below it. On each of the nine sealed structs the unchanged line `#[derive(Debug, Clone, PartialEq, Eq)]`
stays directly above the struct line that the records' seal reads; the two auxiliary records and the other stored
types take the same layout. `rustfmt` merges two adjacent derive lines into one, and the doc comment between them
keeps them apart under its default settings, so the workspace's formatting gate stays as it is. The derives name
their full paths, so `port_error.rs` gains no `use` line. Every stored type takes the derive except the eleven
minted ids, whose `serde` impls are written by hand to give their 16 bytes; `CompartmentId`, `OperationId` and
`ContentHash` take the derive. The minted ids and `OperationId` gain `from_bytes`, a constructor from their bytes
visible in the crate alone.

### Ids, hashes and keys inside a body

A minted id is its 16 bytes, most significant byte first, with no length; a hash and an operation id are their 32
bytes with no length. `postcard` would write a 128-bit integer as a varint, which takes up to 19 bytes for an id
whose top bits hold a time, and the 16 bytes are also what the SQLite adapter's index columns hold. A `Key` inside a
body, as in `Note.sources`, is written by the derive: its variant's number in declaration order, then its identity,
which the variant goldens pin. The kind codes serve a store's own column and stand in no body.

### Kind codes, key bytes and delivery bytes

`RecordKind::code` gives the kinds the codes 1 to 11 in the order `Scope`, `Event`, `Task`, `Wait`, `Operation`,
`TraceEntry`, `Subject`, `Link`, `Claim`, `SourceCursor`, `Note`, from an explicit table, never from declaration
order. A kind code is stored data in every row's key: a code never changes and is never reused, and a new kind
takes the next unused code by an explicit entry of the table. `Key::to_bytes` gives the identity's raw bytes, 16
for a minted id, most significant byte first, 32 for an operation id and the text's bytes for a source, and
`Key::from_bytes(kind, bytes)` reads them back, refusing bytes that are no key of that kind with `NotAKey`. Within
one kind the bytewise order of key bytes equals the order of `Key`, since both adapters return `scan` in that
order; a length prefix would sort the source `b` before `aa`. `DeliveryId::to_bytes` gives the delivery's stored
form at level 1, the source's text and then the key's text, each after its length as a varint; the delivery column
holds these bytes, and no later level changes them.

### Where the stored codes are fixed

This replaces the sentence of "What the other supporting values hold" that gives "the stored code of each kind,
and a reader's handling of a code it does not know" to the first adapter that writes bytes. The core's stored form
now fixes the codes, since every adapter and the trace manifest store the same bytes: a record kind's code is
`RecordKind::code` above, and a `PortErrorKind` is stored as its variant's number in declaration order, pinned by
a golden for each variant. A reader refuses a stored `PortErrorKind` number past the last variant with
`InvalidValue`; it never reads one as `OutcomeUnknown`, which is the fallback of a caller outside the core for an
in-memory kind it does not know, and the Rust enum stays `#[non_exhaustive]` for that caller. Once the stability
rules bind, a new `PortErrorKind` is appended and raises the level. A store's handling of a record kind code it
does not know stays with that store's adapter.

### What `decode` checks across fields

Nothing beyond the tag rule and the canonical check. The two cross-field rules of the records, a scope's own `scope`
(`Scope::is_well_formed`) and a task's holder and expiry (`Task::is_well_formed`), stay with the kernel, so a body
that breaks one decodes as stored. The canonical check above compares bytes and reads no rule between fields.

### The rules that keep stored bytes stable

No map, float or pointer-sized integer stands in a stored type. A set such as `Authority` encodes in sorted order,
so the `Ord` of a set's member type is part of the stored form. Fields keep their order and their types. Enum
variants are only appended; serde numbers them by declaration order, whatever discriminant they carry. A record
gains a field only at its end, after every existing field, with a default. At level 1 the four common fields end
each record, as "The nine records keep one plain form, frozen at the seal" has it; that layout describes the level 1
shape, and a field added later stands after `schema_version`. The wire format reads a struct as a fixed sequence of
fields, so every added field is a level change, and the conversion from the frozen copy of the old shape supplies
the default. Every change of stored bytes, or of the values a stored type accepts, raises the level by one in the
same commit. A writer stamps a level only on values that level accepts: a record that holds a variant or a value
first accepted at a newer level, whether read from a store or built in memory, is written at that newer level or
refused with a named error, and never mapped to an older value. Key bytes and index column bytes never change, and a
new projection is a new column. The values a stored identity accepts, the key identities and `DeliveryId` among
them, never narrow: a key, a reference in a body and an index column all hold the same identity, so a change that
refuses an identity once accepted needs a migration of keys, references and index columns together, which a level
raise of the body alone does not give. A golden constant is never edited. The rules bind from the first store that
outlives a test run, the first deployment's. Until then the level stays 1, and a golden changes only beside an entry
of this file that says why.

A level raise is read before it is written. The level is both what the writer stamps and the highest level the
reader takes, so a binary rolled back past a raise refuses the new bodies with `NewerThanReader`. The first raise
designs its own rollout: it splits the reader's highest level from the writer's level, replacing "the form adds no
second constant", and it states which release raises a store's form level and how the open-time and commit-time
checks of the store's level treat a release whose reader level is above its writer level. A release that reads a
record at a newer level writes it back at that level or refuses the put with a named error, and never narrows it,
so a read followed by a put drops no field.

The key bytes order a kind's keys; the delivery bytes serve lookups by equality alone, since their length prefix
sorts the source `b` before `aa`.

Three consequences follow for later shapes. A frozen copy of an old shape names only frozen types and literal
defaults, so a later change of a live type cannot move the old bytes. No `skip`, `skip_serializing_if`, `flatten`,
`untagged` or `tag` attribute stands on a stored type, since each makes the bytes depend on more than the field
values in order; the same holds for `default`, `other`, `with`, `serialize_with`, `deserialize_with`, `from` and
`into`. The one `serde` attribute on a stored type is `try_from`, and the one hand-written encoding, the minted
ids', writes fixed-size bytes that the goldens pin. And `T` to `Option<T>`, an array to a list, and `u8` to a wider
integer each change bytes, so each is a level change. Widening among `u16`, `u32` and `u64` keeps the bytes and
changes the values a type accepts, and a signed integer or a `bool` in place of an unsigned one changes the meaning
of a byte; each of these is a level change as well.

### The stored form's cases hold the values a lossy writer would change

This entry adds to "The rules that keep stored bytes stable". A planted-defect probe of the cases under
`records::form::` found that a writer or a reader could pass them while it changed a value the fixtures never held:
a text with a tab, a byte order mark or upper case, a text or a list cut at a length the fixtures stayed under, an id
or a hash of all zero bytes read as absent, a set written in another order than its members' bytes, an enum number
past the last read as a known variant. A later edit can make each of these changes through a `serde` attribute or a
hand-written encoding, which the consequences above rule out, and the cases are what refuses such an edit. The cases
therefore hold:

- a source key, the delivery bytes, each bounded text and a port error's detail for 24 characters (white space,
  control characters, both cases, a combining mark, a byte order mark and every UTF-8 width), each at the start, in
  the middle and at the end of a text, and each text at its bound written whole;
- each label type against every ASCII byte: its 39 bytes are read and the other 89 are refused;
- `u64::MAX` in each numeric field, an id, a hash and an operation id of all zero bytes and of all one bits, in a
  body and as a key, and each optional id, time and failure set to zero bytes;
- each of the six lists with 128 members in descending order, two neighbours equal and a later member equal to
  them; an authority's two sets in the byte order of members that differ by case, by a leading space, by a trailing
  number, by UTF-8 width and in an id's first, last and high bits; and a read set of 65,000 members whose last two
  are exchanged, which is `NotCanonical`;
- a `Wait` in each of its four states, the first unused number of each stored enum, a newer tag at each varint
  width, shortest and padded, and a body version above 32 bits;
- the level 1 bound of each label, each bounded text and the detail as a literal, `MAX_BODY_LEN` as a literal, and
  the length at which the bounded output asks for each capacity;
- a record of each kind whose fields of one type hold one value: a scope that is its own parent and reads its own
  compartment, a task that is its own parent, a link from a subject to itself, a wait whose deadline is its
  creation, a note that cites itself twice. `decode` judges no field against another, so each decodes as stored.

The golden table stays at 21 bodies. The added bodies are built inside their cases from the same fixtures, so no
golden constant is added or edited. One change of a record passes the cases under `records::form::`: `Wait.trigger`
and `Wait.cancel_rule` declared in each other's place. Each has one variant, written as `00`, so no stored byte
changes, and `records::nine_records_keep_the_plain_form` fails. The first second variant of either enum needs a
`Wait` body that holds it.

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

### The record store has four indexed reads

A kernel verb finds the records it needs without walking a whole kind. `RecordStore` gains four required
methods, each named for the verb of issue #1 that will call it: `event_by_delivery(delivery)` for `intake`,
`pending_event_summary(source)` for `intake_health`, `pending_events_by_correlation(correlation, after, limit)`
for `register_wait` and `commit_step`, and `open_waits_of_task(task, after, limit)` for `cancel_task`. The reads
that cycle 1 deferred with no verb to call them (operations by task, due waits, claimable tasks) wait for the
ticket of the verb that needs them, so each read lands with its caller's shape and no read stands unused.

The core's pure function `index_entries(&Record) -> Vec<IndexEntry>` is the one definition of what the reads
find. `IndexEntry` has four variants: an event's delivery id, the source of a pending event (the source alone),
the correlation id of a pending event, and the task of an open wait. An event yields its delivery entry in every
status, and while `Pending` its source entry and, where it carries a correlation id, its correlation entry; a
wait yields its task entry while `Open`; every other kind yields none, by a match that names every kind and every
status and state. The function decides which records each read matches: exactly the records of its kind whose
entries hold the wanted entry; which of them a read returns, how many and in what order is each method's own
rule. The in-memory adapter filters
its rows through the function, and the SQLite adapter fills its index columns from it at every put, so the two
adapters cannot drift apart on what a read finds.

`event_by_delivery` returns the event whose delivery id equals the argument, source and key, and of two such events
the one with the least key, since the port holds no uniqueness rule on the delivery id. `pending_event_summary`
returns a `PendingSummary`: the count of the source's pending events and the least `created_at` among them, both
from one state, and a count of 0 with no time for a source with none. The count is a `usize`, the type of the
pending count in `IntakeHealth`, the result of the `intake_health` verb of issue #1, which the wiring work defines
and this branch does not hold yet; the verb then takes the port's count with no conversion. Its constructor refuses a positive count with
no time and a count of 0 with one. The two paged reads return the matching records whose key is greater than
`after`, in key order, at most `limit`; `PageLimit` holds 1 to `PAGE_BOUND`, which equals the transaction bound of
64, so no adapter needs a rule for 0 or 65, and `PageLimit::MAX` is a full page. A page shorter than its limit is
the last one, and the caller continues by passing the last key it got as `after`. With `after` of `None` a read
starts at the least matching key; a supplied `after` is an exclusive bound compared by key, so it may name a
record that has left the read or a key that was never stored, and a caller that settles each record it reads
still pages through the rest.

What a read promises. Its answer comes from one committed state that holds every commit completed, on any
handle, before the read was called. An `Err` from an indexed read is a failed read and carries no answer about
which records match; a summary with a count of 0 is an answer. A read promises nothing about the caller's later commit: the transaction's
guards protect that commit, since the state can move between the read and the commit.

The second suite function, `conformance_indexed(store, other, stopped, run)`, stands beside the first,
public and unconditional. It takes the adapter, a second handle over the same records and a stopped handle, each
as `&dyn RecordStore`, compares their data addresses and refuses two equal ones, and mints every source, delivery key,
correlation id and task id it reads by from the store's clock and `run`, so its rules hold on a store that
already holds other records. Its name says what it checks beside `conformance`: the indexed reads. Its
precondition is that the store's other rows use none of the keys and indexed values it mints, which rows of
earlier runs meet, and that only the suite commits to the store during the call, since several rules compare
whole reads and scans. When it settles a record that a page returns, it settles the fixture's own record under
that key, and refuses a page that returns any other row, so its writes stay under the minted keys. After each
walk it puts every settled record back under the version its settling stored, which resets the fixture for the
next limit; that step is the suite's, and the wait state machine holds no transition from a settled state back
to `Open`. A stopped handle reads the store's records and refuses every commit with
`Unavailable`, applying nothing: the core's case passes an in-memory handle killed before its first commit, and
the SQLite case passes a quarantined handle. The function asserts eleven rules. Seven cover the reads: an event
found by its delivery id through the second handle and an unknown id that finds none; the least key of two events
with one delivery id; the summary of one source; the pending events of a correlation id and the open waits of a
task in key order, each equal to a filter of `scan` through `index_entries`; a handled event and a settled wait
that leave their reads in the commit that settles them; and pages of 1, 2 and 64 over `PAGE_BOUND` plus two
records with no record twice and none missed, the last record of each page settled before the next is asked
for. One covers the stored form: a put whose record's `schema_version` is not `SchemaVersion::INITIAL` is
`Invalid` and applies nothing, also beside a guard that would fail. Three cover gaps a real adapter exposes: a
scan returns key order for ids minted at two times with the later one put first; a reading of `now` on the second
handle after a commit through the first is not earlier than the first handle's reading before that commit; and
the stopped handle refuses every commit, applies nothing and answers every read while the live handle commits.
The twelfth rule stands in the core's case beside the two kill rules: a killed handle still answers the four
reads. The two key-order rules take their expected values from `index_entries`, and the rules on the delivery
read, the summary and settling state their expected values directly, so an error in the function itself fails
the suite.

Cases a probe of planted defects added to the eleven rules, each because a faulty store passed without it. The
delivery read and the summary miss a text that differs from a stored one by a leading space, a trailing NUL, an
accent written as two characters, or the last byte of a text of 256 bytes with a NUL inside; the delivery read
also misses an id with source and key exchanged, an id that lacks a text's last character, and an id that joins
to a stored id's text around any one character of a stored source. A stored delivery key read as a source has a
count of 0. Once the least key of a delivery id takes another id, the next key is returned. The summary counts
two pending events of one delivery id, keeps a least `created_at` of 0, stays as it was after a refused put that
would lower its time, and counts 1,001 pending events of one source with the least time on the greatest key,
so a summary that reads one page of 1,000 fails. The count follows the first function's scan of more than 1,000
subjects. Events of the delivery, summary and correlation fixtures carry a task, subjects and a scope of their
own, and waits of the task fixture a scope of their own, since `index_entries` reads none of those fields, and
one candidate of each paged fixture carries an id of millisecond 0. Each paged
fixture holds nonmatching rows whose task or key holds the wanted id's bytes. After each walk the read holds
exactly the records that were not settled. A wait put `Open` again from each settled state joins its read. A
change of indexed values is read in both directions between the two handles, and a handle whose last commit was
refused reads a later commit of the other handle. The stopped handle also refuses a transaction of one fence.
The unit cases refuse a page limit and a summary count that are valid only in their low 8 or 32 bits, and take
`index_entries` of an event and a wait with every optional field set. Each case added to the suite has a fault
control in the port file's test module, and each rule of the function has one that fails when the rule is left
out.

### A store keeps only the schema version its binary knows

This entry replaces one sentence of "The suite's fixtures hold what a lossy store would change": its words that
the changed puts under `Version(1)` "now also raise the schema version". The suite's helper that changes a record
before those puts now leaves `schema_version` at `SchemaVersion::INITIAL`. An adapter can store only a shape
its binary knows: a record at a later schema version has fields this binary cannot name, so storing it would
drop them. Both adapters therefore refuse a put whose record's `schema_version` is not the constant the record
constructors stamp, with `CommitError::Invalid`, and apply nothing. In the in-memory adapter the check stands
after the kill check and after `Transaction::is_valid`, which stays unchanged, and before any guard is judged,
so the transaction's result stays one value. The rest of that entry stands.

### The record store's contract with indexed reads

This entry replaces in part three entries, because the indexed reads grow the port and its suite. In "The record
store has four methods and one batch commit", the port has eight methods: `now`, `get`, `scan`, `commit` and the
four indexed reads; and `Invalid` has one more cause, a put whose record's `schema_version` is not
`SchemaVersion::INITIAL`. In "A port's suite asserts what the port's own methods can set up", the record store's
suite holds twenty-six rules in two functions: the twelve of `conformance`, the eleven of `conformance_indexed`,
and three in the core's case, the two kill rules and the killed handle's four reads. In "The record store's
contract after review", the sentence "Readings of `now` that do not overlap never decrease, across handles too"
gives way to a promise relative to commits alone: readings on one handle never decrease, and once a commit
applies every reading that starts later, on any handle, is at least every reading the committing handle
took before the commit. The first entry's words that the clock "never goes back" hold on one handle, and across
handles only relative to a commit that applied. A persistent store whose handles keep clocks of their own can
keep that promise through the mark each commit raises, and it cannot keep the earlier one. The first suite
function's rule on `now`, which compares readings of its two handles with no commit between them, stays as it
landed. It is a setup requirement of that suite, and no promise of the port: an adapter passes it when its two
test handles read one nondecreasing clock, such as fresh handles over a fixed or stepped test clock. The second
function's rule carries the promise relative to commits. The rustdoc of
`RecordStore`, of `commit` and of `CommitError::Invalid` states the same.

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
share an output state while each takes at most 2^32 steps (2^31 draws) and the ordinal stays below 2^32, that
is while fewer than 2^32 calls of `worker()` have been made on the family, dropped workers counted. Both bounds
are checked, each with checked arithmetic on a count held beside the state it guards. A worker's stream counts
its draws beside its SplitMix64 state, and the draw past the 2^31-th panics with a message that names the bound,
since it would repeat the next worker's first draw. The family's shared ordinal counter refuses to pass
2^32 - 1, and the 2^32-th call of `worker()` panics with a message that names the bound, since ordinal 2^32
would reuse the family's seed. These are in-memory fixtures for tests and the simulation, and neither
`Entropy::next_u128` nor `worker()` has an error to return, so each bound stops the caller at the call that
passes it. SplitMix64's output is a bijection of its state, and a minted id keeps the low 80 bits of a draw,
the draw's second output whole among them, so two workers that mint in one millisecond mint different ids, for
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

### A model request is a trace entry whose payload is a manifest blob

Decision 8 of the package 1 specification. A model request is a `TraceEntry` of kind `request` whose
`payload_ref` is `PayloadRef::Stored` with the hash of a manifest blob in the entry's compartment. No record field
changes: the nine sealed records already hold what a request needs (the task, the run, the kind label, the
versions, the payload reference, the cost and the place), and a manifest is a payload like any other. The core
names no provider. `crates/tod-core/src/trace.rs` holds the manifest, `TraceContext` (the values every entry
takes from its caller, with a constructor that leaves both versions unset), `TracePayload` (bytes or a pointer),
`Prompt`, `TraceError` and `TraceLabel` with the three labels this unit names, `request`, `output` and
`checkpoint`. Breakpoints are counts of parts; the adapter that speaks to a provider maps a count to that
provider's own marker.

- **The manifest's fields**, in this order: `parts`, the `EvidenceRef` of each part of the whole prompt in order;
  `breakpoints`, each a count of parts after which a cached prefix ends, strictly rising from at least 1 to at
  most the count of parts; `total_len`, the prompt's length in bytes; `prompt_hash`, the BLAKE3 hash of the whole
  prompt. Its bytes are the varint of its own format number, `MANIFEST_FORMAT` (1), then the `postcard` encoding of
  the four fields. The format number is the manifest's own, apart from the records' form level: a later format
  reads every earlier one, and a format above the binary's is refused as `ManifestError::NewerFormat`, carried by
  the malformed-manifest refusal. The number covers the bytes and the accepted values of the four fields and of
  the types they embed (`EvidenceRef`, the minted ids, `ContentHash`): a change to any of them raises it in the
  same commit, and the reader keeps a decoder for each earlier format, which it selects by the format number. A
  format of 0, bytes with no readable format number, a cut or trailing byte and a field that breaks the wire format
  are `Malformed`; a well-formed body then goes through the constructor, whose `BreakpointsNotRising` and
  `BreakpointPastParts` a decode returns unchanged.
- **The manifest's size.** With at most four breakpoints, `Manifest::to_bytes` writes at most 160 bytes plus 34
  for each part: an event or trace part is 17 bytes and a blob part 33. That is a property of the writer:
  `from_bytes` also reads longer, non-canonical varints of the same fields, each list's count as `postcard` reads a
  `usize`, so up to ten bytes on the 64-bit targets the workspace builds. Both stop at `MAX_MANIFEST_LEN`, 1 MiB
  with the format number, room for about 30,000 parts and the figure of a record body's `MAX_BODY_LEN`: `to_bytes` and so
  `record_model_request` refuse a longer manifest before any read or write, the writer stopping at the first byte
  past the bound through the record codec's bounded output, and `from_bytes` refuses longer bytes after the format
  checks and before it decodes a field, as `ManifestError::TooLong`. The bound limits the decoder's input bytes,
  and so the members one decode builds, at most one per input byte: an estimate of the heap that takes is 8 MiB
  for a list of one-byte breakpoints and 2 MiB for a list of event parts, and the code enforces no heap ceiling.
  It bounds neither the blob read before the decode nor the rebuilt prompt. It never falls, so every manifest
  written under it stays readable. A raise changes the manifests a format accepts, so it raises `MANIFEST_FORMAT`
  in the same commit, and a reader of the earlier format refuses the new manifests as `NewerFormat` before it
  weighs their length.
- **A session's cost.** Recording reads, and the manifests list, the sum of each request's part count. Where each
  request lists a retained prefix that grows by a bounded number of parts a turn, that sum grows with the square
  of the session's requests, within the manifest's bound; a request over a window of fixed size costs the same
  each turn, and equal manifests are one blob. A manifest that names an earlier one as its prefix is the later
  remedy, and a measured session on the on-disk adapters is what would bring it in.
- **What `record_model_request` takes.** A `TraceContext` and a `Manifest` built by `Manifest::new`, so
  breakpoints that do not rise or pass the parts are refused as `ManifestError` before the method runs, and the
  method checks the content: the length against the parts at recording, the whole hash at each rebuild. The
  manifest's counts and `total_len` are `u64` under "The rules that keep stored bytes stable"; a part's index in
  `TraceError` is `usize`, since an error value is never stored.
- **The prompt is its parts' bytes in order.** A part's bytes are the payload of what its reference names: an
  event's `payload_hash` blob, a trace entry's `payload_ref` blob (for a request entry, its manifest bytes), or
  the blob itself. Bytes between parts, such as role markers or separators, are blob parts. Recording a model
  request writes its manifest and no concatenated prompt, and a rebuild writes nothing. The same bytes can still
  stand in a store as a part, or as an unrelated payload that `record_trace` was given; a prompt of one non-empty
  part is that part's blob.
- **A trace entry is written once.** `record_trace` commits the entry under `Expect::Absent` and no method
  changes it later.
- **Recording is a host-side write with no fence**, blob first and record second: `record_trace` puts the bytes in
  the blob store of the entry's compartment, or keeps a pointer as `PayloadRef::Fetchable` with its locator and
  hash as given, then mints the id from the `Clock` and `Entropy` ports, takes `created_at` from
  `RecordStore::now` and commits the entry. A kill between the two leaves an unreferenced blob, never an entry
  that names a missing blob. `record_trace` reads no task record: the caller is the host, which knows the task's
  scope and compartment and supplies them together. An id that cannot be minted is `TraceError::IdUnavailable`. A
  refused commit is `TraceError::Port`: `Conflict`, `Fenced` and `Invalid` leave every record unchanged and are a
  `PortError` of kind `Refused` whose detail names the result; `Unavailable`, and any result the record store adds
  later, is kind `OutcomeUnknown`, since the store documents it as possibly a lost answer to a commit that
  applied, and `PortErrorKind::Unavailable` promises a call that took no effect. That mapping replaces the
  ticket's `Unavailable` by the lead's ruling on the decision panel's `ask:trace-commit-kind`. Every other port
  failure (a read, the blob put, the store clock) is `TraceError::Port` with the adapter's error unchanged, so an
  `OutcomeUnknown` from a recording method can come from a failed read or put that submitted no entry; the kind
  alone does not say that a commit was tried.
- **What recording checks.** `record_model_request` encodes the manifest within its bound and reads every part
  before it writes anything: the part's record exists in the entry's compartment, its blob is there and its bytes
  equal their hash; a part that names a pointer entry is refused; the parts' summed length must equal
  `total_len`, summed so that no overflow can make it equal. Then it records the manifest's bytes with the label
  `request`. It trusts the stated `prompt_hash`, which every rebuild proves, so a wrong hash is recorded and its
  rebuild is refused. A request refused by these checks puts no blob and commits no record. A request refused
  after them (an id that cannot be minted, the store's clock, the commit) can leave its manifest blob, as
  `record_trace` can leave its payload, and a commit refused as `OutcomeUnknown` may have applied its entry.
- **A rebuild reads one compartment.** `rebuild_prompt` reads, in order: the trace entry (absent is
  `UnknownTrace`; another kind or a pointer payload is `NotARequest`); the manifest blob in the entry's compartment
  (absent is `MissingManifest`; bytes unequal to their hash, longer than the bound or that do not decode are
  `MalformedManifest`); each part in order, its record (absent is `MissingPart`, a record of another compartment
  `ForeignPart`, a pointer entry `PointerPart`) and then its blob (absent is `MissingPart`, unequal to its hash
  `PartMismatch`), each with the part's index from 0 in the whole prompt; last the length and the whole hash
  (`LengthMismatch`, `PromptHashMismatch`). Past `total_len` it reads and sums the remaining parts, so a later
  part's refusal still comes first and the length refusal states the whole sum, and it holds no more of their
  bytes. It hashes each part as it joins them within `total_len`, so the whole hash is judged whether or not the
  bytes are held. Before the first read it reserves room for the offsets, fallibly. It keeps the reader's buffer of
  the first nonempty part as the prompt's and then reserves room beside it for exactly the rest of `total_len`,
  fallibly, so no request for the prompt's bytes comes before that part's read and a prompt that one part fills
  needs one copy of it, not two; an append within that room grows nothing, so a prompt of a size the allocator
  grants is never refused by a doubling of the room past it. The reader's own copy of each part stays
  infallible. A reservation that fails releases the bytes in the same way, and a
  rebuild whose parts, length and whole hash all pass then refuses as `TraceError::PromptTooLarge`, an appended
  variant; a wrong hash is `PromptHashMismatch` whether or not the bytes could be held. Recording holds one part
  at a time and applies no such limit, so a small manifest that repeats a large blob records and its rebuild can
  be refused so; the refusal replaces an abort of the process and detects only a failed reservation. The
  rebuild refuses a failed reservation where it asks for one, and it promises no such refusal for any other
  allocation, the reader's copy of a part among them, which can still abort the process. The bound on a
  prompt's bytes, and with it that promise, belongs to the runner's package. No bound on
  a prompt's bytes stands in this increment: the bound is set from the runner's measurements of real requests,
  in the runner's package, and decision 8 of the specification stays as published until then. The rebuild
  returns the bytes and the byte offset of each breakpoint only when every check passed. Recording and
  rebuilding share one read of a part, so both see only the entry's compartment. The checks prove the references
  consistent inside that compartment and authorize no reader: the host decides who reads a prompt, and the
  gate's read check in front of a rebuild is a later unit's.
- **The reservation test binary holds unsafe code of its own.** `crates/tod-core/tests/rebuild_reservation.rs`
  installs a global allocator, an `unsafe impl GlobalAlloc` that forwards to the system allocator and returns
  null, the refusal its contract allows, for a request above a ceiling while a test arms it, or past a per-thread
  byte budget. An integration test compiles as a crate of its own, so it stands outside the library's
  `#![forbid(unsafe_code)]`, which still covers every line of `tod-core` itself; no other file of the workspace
  holds `unsafe`. The allocator is how a test makes a reservation fail without exhausting the host's memory. The
  binary pins the refusal after every part read and the hash's precedence over it; that the offsets' reservation
  alone refuses; that reads after the release keep each part's index and reference and end at a part's error; the
  exact reservation; and, under the byte budget, that a prompt one part fills rebuilds in room for one copy of it.
  Each manifest refused as `PromptTooLarge` has a twin, the same manifest unarmed or less one part and its
  breakpoint, that rebuilds, so the binary shows the refusal comes from the failed reservation and from no fixed size. It shows no
  bound on a prompt's bytes, and none stands until the runner's package measures real requests and sets it.
- **What the checks prove.** `PartMismatch` and `MalformedManifest(NotItsHash)` judge the bytes the blob port
  returns. A blob adapter that checks a blob's hash itself and refuses the read gives `TraceError::Port` with no
  part index; matching that refusal to the trace's own refusals belongs to the unit that wires the on-disk
  adapters. The length and the whole hash prove the prompt's bytes and not the boundaries between its parts, so a
  breakpoint's offset rests on an event's `payload_hash` and compartment, and a trace entry's `payload_ref` and
  compartment, staying as they were committed, and a rebuild trusts its own request entry the same way. No kernel
  verb rewrites them; the record store's contract still lets a versioned put replace a record of any kind, so a
  rule that makes trace entries, and an event's payload and place, written once at the store is a later port
  change. `rebuild_prompt`'s rustdoc states the precondition.
- **`record_trace` writes any kind label.** The host records outputs, checkpoints of its own and other labels
  through it; a `request` entry written that way skips the recording checks, and its rebuild still checks every
  part, the length and the whole hash, so no unchecked prompt is returned. `record_model_request` is the one
  method that checks a request before it is recorded.
- **A retry after `OutcomeUnknown` reads first.** A host that records again mints a new id, so a retry after a
  commit that applied leaves a second entry of the same payload and the same cost; each entry is still whole and
  written once. A caller that retries after `OutcomeUnknown` reads the record store first, and the read settles
  nothing: the refusal carries no id, so the only read is a scan matched by content; a match names no attempt,
  since equal entries can legitimately repeat within a run, and a miss does not prove the commit never lands.
  Whether a trace entry's id should be a function of its content, or held by the caller, so a retry lands on the
  same key, is left open for a later ticket.
- **Kernel shape.** The three methods stand in `crates/tod-kernel/src/trace/mod.rs`, beside the fifteen verbs and
  outside the verb modules. `KernelError` gains one appended variant, `Trace(TraceError)`. The step's checkpoint is
  no trace method: it is one more put of the fenced step commit.
- **The acceptance case's dependencies.** The package `tod` gains `tod-core` and `tod-kernel` as
  dev-dependencies, for `crates/tod/tests/acceptance.rs` alone: the case needs the core's records and manifest
  and the kernel's three methods. Both are path crates of this workspace, so no external package enters the lock
  file, and no build of the `tod` binary outside its tests compiles them.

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
bit on any of them (`ModeBits`), a file of 0 or 1 bytes (`ApplicationId { found: 0 }`), a rollback journal, a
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
whose check fails, as on a memory database; then the name the engine holds, read as bytes from
`PRAGMA database_list`, which loads no schema and which no table of the same name shadows, is compared by the
resolved directory and the file name, so another root's file and a second hard link are refused. The
moved-file check compares the inode number at the name with the open file's and leaves the device out, so a
replacement on another file system whose file has the same inode number passes it; the caller keeps the root in
place from the connection's open until `adopt` returns. These run before any setting, so a refused connection on another root's file keeps its pager's
settings. Then it sets `synchronous` from the marker and `read_uncommitted` to 0 and reads both back, so a
connection on a shared cache reads no other connection's uncommitted row; then it refuses, each as
`Unsupported` with the check's name, a setting read back other than it was set, a read-only or `query_only`
connection, an attached database (any answer for the third schema slot but "no such slot"), a main locking mode
other than normal, and a connection whose `temp` schema holds an object, since the fixed statement texts name
`blob` without a schema and a `temp` table or trigger would take their writes; and a check transaction that does
not start or does not end. The caller of `adopt` opens the connection on a private cache and the engine's
default file system, finalizes its statements, runs the lazy open's name checks itself, hands over a
connection that owns its native handle, and installs no authorizer that ignores a read of the `blob` or `meta`
columns; `adopt` states these duties, because a peer on a shared cache can lower the pager's level later, a
file system that holds the file locked reads as locking mode normal, an unfinalized statement keeps a closed
connection's transaction alive, a wrapper from `Connection::from_handle` releases no transaction when the
handle closes it, and an ignored read of `blob.hash` reads as NULL, so `get` answers none for a stored payload
and each put fails its check inside the transaction. `adopt` keeps the busy timeout, hooks, limits, cache size and checkpoint
settings of the connection it is given. Through `put` and `get` the same refusal is a `PortError` of kind
`Refused`, whose detail holds the reason's name, for that compartment alone; a `Failed` step there is
`Unavailable`. The engine creates a compartment's log and index under the process's umask and then sets their
modes, so the umask keeps the owner's read and write bits: while a log or index has the masked mode, an open of
the compartment can fail, and a process killed in that moment leaves a log or index that fails every open of the
compartment until its mode is repaired. The same holds for the record store's engine files, so this narrows
"each file in it 0600 whatever the process's umask" of "One host, and the compiled-in engine alone on a live
store" to a umask that keeps the owner's read and write bits. The record store reports these connection refusals as a `Failed` step; the blob store gives
them a variant of their own because through the port a refusal of one compartment's file is `Refused`, and a
refusal that a retry cannot cure belongs there. Measured on the compiled-in SQLite 3.54.1 with
1,024-byte pages: a file of 0 bytes reads as an absent application id; random bytes, and a compartment file cut
to 2 to 23 bytes, give "not a database" (code 26); a cut of 24 bytes up to the first page gives "corrupt"
(code 11). These equal the boundaries the specification measured on SQLite 3.40.0. The open checks, the layout
transaction, the engine's error classes and the quarantine are written in each of the two adapter crates:
adapters share code through the core alone, and the core holds no engine code.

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
ignores a read of `blob.hash` reads the key as NULL, so `get` answers none for a stored payload; `adopt` names
this among the caller's duties.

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
committed frames until a checkpoint completes its database sync. `fault()` is none until a quarantine; afterwards it gives the failed step, the error's class (busy,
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
bytes written and pads no log frame to a sector boundary. The crate's tests kill processes, and a kill leaves the page cache in place, so they
observe no power loss, no missing sync and no damage beside a write. Before a handle's first put into a compartment returns, the handle
syncs the root and then, under `Full` alone, the compartment's log through a descriptor of its own, so a row that recovery of a
killed writer's log made visible, and that no sync covered, rests on a completed sync before a repeat
acknowledges it; a failed sync there quarantines. The log is the one engine file the adapter opens beside the
engine, since the engine holds its locks on the database file and the shared-memory index. Beyond those
conditions one limit stays:
where an earlier sync of that log failed, the kernel can have marked its pages clean, and a new sync then
covers nothing; the crate's documentation states this exception beside the order for callers, and a
checkpoint that rewrites the recovered frames would take a write lock on every first repeat. `NoSync` skips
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
alone, so the caller also keeps the root in place from that connection's open until `adopt` returns. A compartment's file and its log are one unit: the engine ties
a log to its database by nothing but its name, so a log copied beside another compartment's file of the same
page size can replay that compartment's rows under the wrong name. The layout is fixed verbatim by the ticket
and carries no per-row compartment, so the adapter does not detect such a pairing; a copy or restore moves a
compartment's file only with its own log, or after a clean close, which leaves no log.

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
and each recorded directory that existed when the case recorded it keep their device and inode; a bind mount
over such a directory changes its inode. The check fails the case with the path and removes nothing; a
replacement made between the check and an unlink stays outside it. Setup makes each directory with mode 0700
and changes no mode by path afterwards: it reads the new entry without following a link and fails the case
where the umask took an owner bit. A teardown that cannot finish fails the case with the
path it could not remove and leaves it; a failed case leaves its directory for the developer to read, and the
build's own clean removes the scratch root. The rule takes the place of a cleanup that would detect mounts and
links, since such a guard is judged by every form it misses, and it answers the review panel's C80 (round 1)
and C83 and C84 (round 2); the check of the recorded directories answers C3 and C69 of the delta round and
narrows that sentence to the case's own directories. One helper, `tests/support/scratch.rs`, holds it for the unit tests and for every
test binary, and its own tests show a link's target, a linked ancestor's other entries, and the contents of a
bind mount, a link or another directory put at a recorded directory's name left whole.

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
crate's tests take the `hooks` feature as a dev-dependency, so a test installs an authorizer on a connection it
hands to `from_connection`; the production build keeps `bundled` alone. The specification's C1 (issue 19)
reads "Tests add its `hooks` feature as a dev-dependency." By the campaign lead's ruling of 2026-12-10, the
tests also take `backup`, a feature that "adds no crate", for one case: the target of an unfinished backup
whose handle is leaked holds a write transaction with autocommit on and no busy statement, and on a store that
every other check admits, only the read of the connection's transaction state refuses it. This entry is the
repository's record of that ruling. The tests take `hooks` and `backup` and no other feature, and a build
without tests keeps `bundled` alone. SQLite requires that a backup's destination connection "is not passed to
any other API (by any thread)" from `sqlite3_backup_init()` until `sqlite3_backup_finish()`; it checks no such
use and reports no error code for it, and says that "the operations may malfunction nevertheless" and that
such use "might also cause a mutex deadlock". The test breaks that requirement on one thread to observe what
the compiled-in engine and `from_connection` do with such a connection, which a caller can still hand to
`from_connection`; a pass makes that use neither safe nor supported. The crate root sets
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
(`InTransaction`). Before the connection's first read of the file it refuses a read-only connection, an
attachment, a main file whose name is no UTF-8, a main file of 0 or 1 bytes, a rollback journal beside the
main file, exclusive locking mode and the schema repair setting; the entry "`from_connection` judges the file
before its first read" gives the reasons. An attachment is absent only when SQLite reports that the database
index does not exist. Exclusive mode lets one idle WAL handle lock out all other workers. It then sets and
reads back `synchronous=FULL`, refuses a `query_only` connection, and sets and reads back
`read_uncommitted=OFF` (a connection of a shared cache would otherwise read another connection's uncommitted
rows); the `synchronous` statement makes the engine's first read of the file, so an engine error there names
that step. On a shared cache every connection shares one pager and its sync level, and a peer can lower it
while this connection's readback reports `FULL`, so the promise of `synchronous=FULL` holds for a connection
on a private cache, which `open` always uses and a caller of `from_connection` supplies. It then refuses, as
`Failed` at the step "check the temporary schema", a connection whose `temp` schema holds an object, since a
`temp` table would take the place of a store table of the same name in a layout step and a `temp` trigger
fires on writes to a store table; the adapter's own statements name `main` as well.

The first check reads the schema table through its last row without collecting the rows in Rust. SQLite
loads its own in-memory catalog before the application id check, so engine memory use grows with the schema.
The engine's answers "not a database" and "corrupt" from any check give the same refusal reason.
Measured on the compiled-in SQLite 3.54.1: a file of 0 or 1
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

A refusal of `open` runs no SQL statement that writes. A store that was closed cleanly with no engine
file beside it keeps its directory's names, lengths and bytes through a refusal while no other
connection has it open, which the acceptance case asserts for
every fixture; refused opens that overlap can leave the engine's empty log and index, which the next close
by a sole connection removes. A store that a killed writer left with a log may have that log folded
into the file when the refusing connection closes; its records, layout and header fields stay. A store
closed with the engine's persistent log option keeps its log and shared-memory files at close, and a refusal
may fold that log into the file and remove both: the promise of unchanged bytes covers stores with no engine
file beside them. While a connection is open, the adapter opens no store
file through the standard library, since closing such a descriptor drops the process's locks on that file.

### A refused connection must not checkpoint at an unverified sync level

This changes the close policy in "What a refusal leaves unchanged" for caller-supplied connections.
The last connection can checkpoint another worker's durable WAL frames even if it never wrote a record.
If adoption fails before the adapter verifies `synchronous=FULL`, it preserves the WAL rather than let an
unsynced checkpoint replace it. That refusal can leave an empty WAL and shared-memory index. A later
connection at `FULL` can recover the committed state and clean up both files. A refusal after the readback
(`query_only`, and every reason of the checks) closes with the engine's checkpoint at `FULL` on the private
cache the caller supplies, except where the caller set the connection to skip the close checkpoint or to keep
its log: such a connection keeps its log and index beside the file after a refusal, as after a successful
adoption, which preserves both settings. None of these guarantees covers a recovery
that the caller already triggered before passing in the connection.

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
checked entry replaced between `open`'s read and the engine's open reaches the engine unchecked.
`open` resolves a relative path against the working directory before the engine sees it, since the
compiled-in engine reads a name that starts with `file:` as a URI.

The unit tests in `src/` keep their stores under the workspace's `target/` directory, found at compile time
from the crate's manifest directory, since the variable `CARGO_TARGET_TMPDIR` exists for integration tests
alone; no code of `src/` reads an environment variable at run time.

### A `meta` row with a cell out of range is refused

This entry adds to "`create` apart from `open`; the check order; one reason for a damaged file", whose last
reason of `from_connection` reads "a missing `meta` row or one whose layout differs from `user_version`". The
`Meta` reason now also covers a `meta` row whose form level is no integer of at least 1 or whose clock mark is
no integer of at least 0, the bounds the layout's own `CHECK` constraints state. The check reads the three
cells of the one row it read before, so its work is unchanged. Every other line of that entry stands.

The reason is a measurement on the compiled-in SQLite 3.54.1. The engine counts a part page at the end of a
file as a page and reads its missing bytes as zeros, with no error. The `meta` row stands at the end of the
last page of a created store, so a store file that lost its last byte or its last two bytes kept its layout
cell, read its clock mark, or its form level and its clock mark, as `NULL`, and opened; every `now` on that
handle then returned `Unavailable`. With the wider check, every cut of a created store's file is refused: 0
or 1 bytes as an absent application id, 2 to 23 bytes as "not a database", 24 bytes up to the start of the
last page as "corrupt", and, since the entry "`from_connection` judges the file before its first read", a
cut inside the last page as "corrupt" by the length check. A test pins these boundaries. The length check
finds a cut; a zeroed page that keeps the file's length and leaves the header, the schema table and the
`meta` row whole decodes as stored.

### `from_connection` judges the file before its first read

This entry adds to "`create` apart from `open`; the check order; one reason for a damaged file", "A refused
connection must not checkpoint at an unverified sync level" and "A `meta` row with a cell out of range is
refused". The engine acts on the file at a connection's first read: it replays a rollback journal, deletes a
log beside a main file of no page, and loads a schema with its errors suppressed where the repair setting
(`writable_schema`) is on. `from_connection` therefore judges, before the `synchronous` statement, the
statements that read nothing of the file: the main file's name, read through `Connection::path`, which reads
a name that is no UTF-8 as no name, so such a connection is refused as `Failed` at "read the store file's
name" and its caller passes the path to `open`, which keeps the path's bytes; a main file of 0 or 1 bytes,
refused as an absent application id as `open` refuses it, read with `lstat` alone; the rollback journal; the
locking mode; and the repair setting, refused as `Failed` at "check the schema repair setting". The checks
read the connection as it stands at adoption: a recovery or a schema load that the caller ran before it
stands.

`query_only` is judged after `synchronous=FULL` reads back, so a connection that already read the store and
is refused for it closes with the engine's checkpoint at `FULL` and leaves a store closed cleanly as it was,
unless the caller set it to skip the close checkpoint or to keep its log.
A refusal before that readback keeps the option that stops the checkpoint at close, so a refused connection
whose sync level is unknown folds no other writer's frames into the file. Such a refusal of a connection
that read the file, and a refusal at the `synchronous` statement itself (a damaged file, a busy lock, a
vetoed setting), leave the engine's empty log and index beside the file, which the next close by a sole
connection at `FULL` removes. This departs from issue 36's line under Context that the option is not used;
the reason is the committed frames of another writer.

After the schema read, and where the log beside the main file is absent or empty, the main file holds every
page of the store: a file shorter than its page count times its page size lost its tail (the engine counts a
part page at the end of a file as a page) and is refused as `Damaged` with the corrupt code. Beside a non-empty log the check stands
aside, since under this increment's fault model, a killed process, the log holds the pages past the main file's
end and recovery stays open. The check reads the length with
`lstat` and runs in the read transaction and under the write lock before the pending steps run. After the
read transaction, a store that the engine marks read-only (the header's write version above 2) is refused as
`Failed` at "check that the store file writes", on both constructors.

The caller of `from_connection` opens the connection on SQLite's default `unix` VFS, on a private cache,
without `readonly_shm` and with writable engine files. These stand as the caller's to keep: the locking
check reads the pager's mode, which a VFS that locks the file itself
(`unix-excl`) leaves normal, and the read-only checks read the main file's access, which a read-only log
index leaves writable. The journal-mode check judges the mode the engine opened the file in: a rollback-mode
file beside a non-empty log opens in write-ahead-log mode, and the next open after a close removed the log
refuses it as `JournalMode`. A test pins that answer.

### Four rules from the second delta round on the store file

This entry changes "`from_connection` judges the file before its first read", "A `meta` row with a cell out of
range is refused" and "`create` apart from `open`; the check order; one reason for a damaged file", by the
lead's ruling on the four findings that the second delta round of the review panel confirmed at critical or
high on pull request 45.

A metadata error is no absence. Before the first read, `from_connection` reads the main file's metadata with
`lstat` and refuses an error there as `Failed` at "read the store file's metadata", where the earlier entry
let an error pass its guard: a main file whose name moved away after the caller opened it then reached the
engine, whose first read deleted a committed log beside the 0-byte file. The length check reads a log as
absent on `NotFound` alone and refuses any other error on the log's metadata as `Failed` at "check the store
file's length", where the earlier entry read every error as an absent log. Both checks return for an empty
path (a temporary or in-memory database, and the recheck after the pending steps) before any `lstat`.

A length inside a page is damage, with or without a log. The length check refuses as `Damaged` with the
corrupt code a main file whose length is no whole number of pages, on both constructors and under the write
lock before the pending steps, where the earlier entry stood aside beside any non-empty log. The reason is
this increment's fault model, a killed process: the engine writes the main file in whole pages, so a length
inside a page is damage, and a rule that asks the log to supply the cut page would read the log's frames
before the engine has checked them. Beside an absent or empty log the check still refuses a whole-page file
shorter than its page count; beside a non-empty log a whole-page file shorter than its page count opens, since
under this increment's fault model, a killed process, the log holds the pages past its end. A refusal of a cut beside a non-empty log turns off the close
checkpoint, since that checkpoint would truncate the file up to the log's page count and fill the cut with
zeros, so the next open finds the same cut; a test shows the cut and its refusal standing on a second open.
The deploy increment looks at this rule again under power loss, where a torn write can leave a part page.

A schema cached in repair mode is loaded again. After the refusal of an active repair setting and before
the `synchronous` statement, `from_connection` runs `PRAGMA writable_schema = RESET`, which turns the setting
off and drops every cached schema of the connection without reading the file, so `synchronous` loads the
schema again with its errors reported. The earlier entry let a schema load that the caller ran before
adoption stand: a caller could load a damaged schema with repair mode on, turn the setting off and pass the
connection, and every check then read the cached schema. A test passes such a warm connection, holding an
index whose root page lies past the file, and sees it refused as `Damaged`, as a fresh connection is. A
recovery that the caller ran before adoption still stands, and so does a cached schema where the caller's
authorizer ignores the reset; the write oracle of the tests counts the reset as a setting, since it writes
nothing to the file.

`open` states its precondition on writable files. Its rustdoc now says what `from_connection`'s says: the
caller gives a store whose files the engine can write. `open` reads the owner's write bit of each engine file
and the main file's access, so a store whose log or index is read-only for a cause the owner bit does not
show (an immutable attribute, a read-only mount) opens, since the engine opens such a file read-only, and the
engine refuses the handle's first write. The earlier entry's refusals of an engine file without the owner's
write bit and of a handle the engine opened read-only stand; they cover what the mode bits and the main file
show. `open` runs no probe write for the rest, since a probe at open writes to a store that a caller may
have opened only to read. The handle of this unit makes no write after `open`, so no test of this unit
shows that first write refused; the record store's commit, a later unit, is the first such write.

### A connection that the rollback leaves in use runs no check

This entry changes "`create` apart from `open`; the check order; one reason for a damaged file" and "A refused
connection must not checkpoint at an unverified sync level", by the campaign lead's ruling of 2026-12-10 on the
closing round of pull request 45.

`from_connection` tries `ROLLBACK` on a connection inside a transaction or with an active statement, and then
reads the idle state again: autocommit on, no active statement and no transaction. Where it holds, the checks
run as before up to the readback of `synchronous`, and the call returns `InTransaction`. Where it fails, no
further statement runs, the close checkpoint is turned off, and the call returns `InTransaction`. The earlier
entries ran the checks whatever the rollback answered. A caller's authorizer that denies or ignores the
rollback then left a leaked backup's write transaction open, and the schema load of the `synchronous`
statement committed the backup's first page under autocommit, so a refused store held a page of another
database in its log. A test leaks such a backup into a store beside a committed log, denies and then ignores
the rollback, and finds the main file and the log byte for byte as they were. A connection with an active
statement stays busy after the rollback attempt, so its refusal now also runs no check and keeps the close
checkpoint off, where the earlier entries closed it with the engine's checkpoint at `FULL`; the reason is the
same as for every refusal before the readback, the committed frames of another writer at a sync level the
call has not verified.

### A refused store keeps its files as they were

This entry changes "What a refusal leaves unchanged", "A refused connection must not checkpoint at an
unverified sync level", "`from_connection` judges the file before its first read" and "Four rules from the
second delta round on the store file", by the campaign lead's ruling of 2026-12-10 on the second closing round
of pull request 45 (its findings C3, C5 and C7, and the declines below).

The close policy stands before every refusal. `open` and `from_connection` read the log's metadata before the
connection's first read of the file. Where the log holds bytes, or its metadata reads with an error, the
connection's close checkpoint is turned off before that read, and the admitted handle takes back the setting
that the connection had before the call (off for `open`'s own connection). A refused handle or connection then
closes without the checkpoint, so the main file keeps its bytes and the log keeps every frame it held. The promise
reaches as far as the close policy: a refused pending step can leave in the log uncommitted frames that the
engine's cache spilled before the step failed, which stand outside it and which recovery reads past. The earlier entries turned the
checkpoint off only before the readback of `synchronous` and on the length check's last refusal. A refusal after
the readback (`InTransaction` after a rollback that took effect, `query_only`, a vetoed `read_uncommitted`, a
`temp` object, a vetoed `BEGIN` or `COMMIT`, a denied page-size read, every reason of the checks, a refused
pending step) closed with the checkpoint at `FULL`: it folded the log into the main file and removed the log,
and beside a main file cut inside a page it also wrote zeros past the cut. The order of the refusals stays; the
log's metadata read refuses nothing, and an error on it is refused where it was before. Where the log is absent
or empty, a refusal after the readback closes with the checkpoint at `FULL` as before, which removes the empty
log and index that the refused connection opened. A refusal before the readback still leaves that empty log and
index, which the next close by a sole connection at `FULL` removes. Tests compare the main file's bytes and the
log's bytes before the call and after the close for the refusals of `open` and `from_connection` that the suite
reaches beside a log that holds a commit, on a whole store and on one cut inside its last page, and for the
refused pending steps of the unit tests; an absent log reads there as no bytes.

The whole-page rule stays, and its reason is this one. The adapter leaves the judgment of a log's frames to the
engine, so the length check refuses as `Damaged` with the corrupt code a main file that ends inside a page,
with or without a log beside it, also where the engine's own recovery could rebuild the cut page from the log.
Such a store is repaired with the engine's tools and opens after that. The earlier entry gave as the reason
that a killed process always leaves whole pages; it does not: a file-size limit, or a page larger than the
kernel's write unit, can leave part of a page, and the log can hold the cut page. `open`'s rustdoc states the
rule and its reason.

Declined, with the reason:

- A main file's name replaced between the caller's open and the preflight (C6), and a page-aligned cut beside
  a log that holds an unrelated commit (C4): the caller keeps the store's directory and its entries in place
  for the call, and this increment's fault model is a killed process.
- An authorizer that ignores the reset of the repair setting (C2): the caller hands over a connection with no
  authorizer of its own, as the record store's transaction unit states it, and `from_connection`'s rustdoc
  says so.
- The moved-name test's snapshot does not assert that the log stands in it (C8): the fixture writes the log
  with a checked write just before the snapshot, and the listing after the refusal equals the one before.
- No test drives the whole-page rule through the recheck under the write lock (C9): the recheck calls the
  same length check on the same path, which the tests drive on both constructors, and the layout of this unit
  has one step, so a pending step exists only in the unit tests' step lists.
- The reset tests match the authorizer's `Debug` text and the spelling `RESET` (C10): the adapter runs that
  statement as a constant, and the lead kept the same pattern under the earlier ruling on the closing round.

### A refusal closes without the checkpoint from the first check

This entry changes "A refused store keeps its files as they were", by the campaign lead's ruling of 2026-12-10 on
the third closing round of pull request 45 (its findings C1, C10 and C5), and by the lead's second ruling of that
day, on the conflict that the second paragraph states.

`open` and `from_connection` turn the connection's close checkpoint off before their first check, on every path,
and an admitted handle takes back the setting that the connection had before the call (on, for `open`'s own
connection). `create` opens its connection the same way and its handle turns the setting back on; a failed
`create` closes without the checkpoint and leaves what it made in place, the engine's log and index among it;
before this change such a close ran the checkpoint. The adapter reads the log no more to choose this setting.
The earlier entry read the log's metadata once, before the first read: a
peer that committed to the log after that read and closed left the refused connection as the last one on the
store, and that connection's close checkpoint folded the peer's frames into the main file and wrote zeros past a
cut. A refused handle or connection now closes without the checkpoint, so the main file keeps its bytes and the
log keeps every frame it holds, a peer's frames committed during the checks among them; the cache spill of a
refused pending step stands outside this, as in the entry this one changes. A test lets a peer commit
and close while `from_connection` reads the page size of a store cut inside its last page, and compares the main
file and the log after the refused connection closed with the bytes the peer left; at the commit before this
change it fails, with the cut padded from 110,591 to 110,592 bytes.

Where the log reads absent or empty as the refusal returns, the refused connection takes back the setting it had
before the call, so its close removes the empty log and index that its first read opened, and a store closed
cleanly keeps its directory's names, lengths and bytes through a refusal, as the acceptance case
`refuses_malformed` of issue 36 asserts for every fixture. That read is one `lstat` just before the connection
closes, with no statement between them; frames that a peer commits and leaves between that read and the close are
folded. The engine removes an empty log only through its close checkpoint, so a close that runs no checkpoint at
all leaves an empty log and a 32 KiB index beside every refused store in write-ahead-log mode, which the
acceptance case refuses on its first such fixture. The first ruling said that a refusal never checkpoints; the
second keeps the acceptance case with this form, and the lead records the window as a named limit of the pull
request.

A refusal of `from_connection` inside a transaction or with an active statement closes without the checkpoint
whatever the rollback did, where the earlier entry left the case of a rollback that took effect to the first
read's sample. The tests that pin the close policy now make the refused connection the last one on the store: the
leaked-backup tests keep the log through their writer's own setting and open no peer (C10), the active-statement
unit test turns the setting back on before each case, and the refusal tests that lacked it compare the files after
the close (C5): the cut inside a page beside a junk log and beside a committed log, the moved name with its moved
file, and the cold and the warm refusal of a schema cached in repair mode. The test of a refusal before `FULL` is
verified now finds the directory as it was, where it found the empty log and index.

### `from_connection` takes a connection opened on the file at the path

This entry narrows the precondition that "`from_connection` judges the file before its first read" states, and the
reason of the decline of C6 in "A refused store keeps its files as they were", by the campaign lead's ruling of
2026-12-10 on the third closing round of pull request 45 (its finding C17). Those entries had the caller keep the
store's directory and its entries in place for the call. A connection that the caller opened on a 0-byte file,
whose name another store then took before the call, passes the preflight, which reads the entry at the name,
while the engine holds the 0-byte file; the engine's first read finds no page and deletes the log at the name,
which is the other store's.

The precondition now runs from the connection's open: `from_connection` is for a connection opened on the file
that stands at the path, and from that open to the call's return the caller keeps the store's directory and its
entries as they are. `rusqlite` 0.43 offers the engine's check that a connection's file has moved through its safe
`Connection::file_control`, as `FileControl::HasMoved` on unix. After the preflight and before the next statement,
`from_connection` asks the `unix` VFS, which compares the inode of the connection's descriptor with the inode at
the name, and refuses a mismatch as `Failed` at "check that the store file stands at its name"; a name with no
entry is still refused first, at "read the store file's metadata". The crate adds no dependency and no unsafe code
for it. A test opens a connection on a 0-byte file, puts a store beside a committed log at the name, and finds the
refusal, the store and its log byte for byte as they were, the old file still empty, and the log's commit in the
store after an `open`; without the check the call returns `ApplicationId { found: 0 }`. A replacement between the
check and the first read still reaches the engine, so the precondition stays the caller's.

### The third closing round's declines

By the campaign lead's ruling of 2026-12-10 on the third closing round of pull request 45, these findings stay
declined, each for the reason given:

- C2, a whole-page rule that refuses a cut the committed log covers: the lead's ruling stands, and "A refused
  store keeps its files as they were" states the rule and the refusal it gives such a store, which the engine's
  tools repair.
- C4, a page-aligned cut beside a log that holds an unrelated commit: the lead's ruling stands under this
  increment's fault model, a killed process, and "Four rules from the second delta round on the store file" now
  says that under that model the log holds the pages past the end.
- C16, an authorizer that ignores the reset of the repair setting: the caller hands over a connection with no
  authorizer of its own, as `from_connection`'s rustdoc states.
- C11, the leaked-backup fixture reading the main file while connections hold locks: the fixture change for C10
  takes its cause out, so both reads run while no connection in the process holds a lock on the main file.
- C9, the active-statement test's second case reading a setting the first case left: the change for C10 turns the
  setting back on before each case.
- C12, no test of the log's metadata error in the close policy: `hold_log` is gone, and the refusal's read of the
  log in its place keeps the close checkpoint off on such an error, the side that folds nothing.
- C7, a test that a process able to write a mode 0400 file fails: the checks run as an unprivileged user, for whom
  mode 0400 refuses the write.
- C14, a snapshot that reads an absent store file as an empty one: the one case without a store file is refused as
  `NotRegularFile` before any connection opens.
- C3, no fixture with a log that covers the cut page: the whole-page rule refuses such a store whatever the log
  covers (C2), as the fixtures with a junk log and with a committed log show.
- C13, no test of the whole-page rule through the recheck under the write lock: the recheck calls the same length
  check on the same path, which the tests drive on both constructors, and this unit's layout has one step.
- C6, the moved-name test's baseline taken after the open and the rename: the connection has read nothing when the
  baseline is taken, and the change for C5 asserts that the baseline holds the log and that the moved file stays
  empty after the refusal.
- C15, test authorizers that match the `Debug` text of an action: the adapter runs those statements as constants,
  and the lead kept the pattern under the earlier ruling.

### One contract transaction is one SQL transaction

`SqliteStore` implements `RecordStore`, and `commit(transaction)` runs these steps in order. Step 1 takes no
engine lock and runs no engine operation, under the handle's own mutex: a quarantined handle returns
`Unavailable`; then an invalid transaction (over 64
entries, two puts on one key, a check on a key the same transaction puts) or a put whose record `encode` refuses
(a `schema_version` other than `SchemaVersion::INITIAL`, or a body longer than `MAX_BODY_LEN`) returns
`Invalid`; then each put's body and its five index columns are built, and the handle's last clock reading is
converted to the engine's signed 64-bit integer. Step 2 is `BEGIN IMMEDIATE`. Step 3 reads the `meta` row.
Step 4 judges the guards in list order: a check reads the key's version, a fence reads the task's body, decodes
it and compares its `fencing_token`. Step 5 runs the puts in list order: under `Absent` an insert with
`ON CONFLICT (kind, key) DO NOTHING`, under `Version(n)` an update of the row whose key and version match,
which stores `n + 1`. Step 6 raises the clock mark with
`UPDATE meta SET clock_mark = ?1 WHERE id = 1 AND clock_mark < ?1`, which only raises it, so a handle with an
older reading never lowers the mark. Step 7 is `COMMIT`. The puts and the mark stand in the one transaction, and
`commit` answers only after `COMMIT` returns.

Step 3 also compares the rows of `main.sqlite_schema`, cell by cell as the cursor reaches them, with the rows
the handle's checks validated, so a schema change that another connection made after `open`, a trigger for
one or an edit of the stored text, quarantines the handle at its next commit, whatever the header's schema
version holds; a `VACUUM` by a peer, which raises that version and keeps the rows, leaves the handle usable.
It requires the clock mark to be an integer of 0 or more. `BEGIN IMMEDIATE`, `COMMIT` and `ROLLBACK` are each
followed by a read of the autocommit state: a statement that returns no error and leaves the state as it was,
as an authorizer that answers `Ignore` leaves it, is a fault of its phase with class `Other` and code 0, so
no guard or put runs outside the transaction, a `COMMIT` that left the transaction open never returns `Ok`,
and a refusal is returned only once the transaction has ended.

| Step | Event | Result | Handle afterwards |
|---|---|---|---|
| 1 | The handle is quarantined | `Unavailable` | quarantined; no engine statement ran |
| 1 | The transaction is invalid, or `encode` refuses a put | `Invalid` | usable; no lock was taken |
| 1 | The last clock reading does not fit a signed 64-bit value | `Unavailable` | no fault and nothing began; reads still answer, and since `now` never lowers the handle's last reading, every later valid commit on this handle is `Unavailable` too, with `Invalid` still ahead of it; a fresh handle on an in-range clock commits |
| 2 | Busy at `BEGIN IMMEDIATE` after the timeout, with no transaction begun | `Unavailable` | usable; `fault()` is none |
| 2 | Any other engine error at `BEGIN IMMEDIATE`, or a `BEGIN` that left the connection in autocommit | `Unavailable` | quarantined |
| 3 | The `meta` row is missing, its layout or form level differs from the handle's, or the schema's rows differ | `Unavailable` | quarantined |
| 3 | The clock mark is no integer of 0 or more | `Unavailable` | quarantined |
| 4 | A check fails | `Conflict(key)` | usable |
| 4 | A check or a fence reads a stored version that is no integer of 1 or more | `Unavailable` | quarantined |
| 4 | A fence finds no task row or another token | `Fenced(task)` | usable |
| 4 | A fence finds a task body that does not decode, also one above the binary's level | `Unavailable` | quarantined |
| 5 | A put changes no row, or its expected version is 0, or it or the next one does not fit the engine's integer | `Conflict(key)` | usable |
| 5 | A put that changes no row meets a held version that is no integer of 1 or more | `Unavailable` | quarantined |
| 3 to 6 | Any engine error (full, I/O, corruption, constraint, other) | `Unavailable` | quarantined |
| 7 | `COMMIT` returns an error | `Unavailable` | quarantined; whether it applied is unknown to the handle |
| 7 | `COMMIT` returns no error and leaves the transaction open | `Unavailable` | quarantined; the handle rolled it back |
| 7 | `COMMIT` succeeds | applied | usable |
| 4, 5 | The `ROLLBACK` after a refusal fails or leaves the transaction open | `Unavailable` | quarantined; a transaction still open retires the connection |

A refused guard or put rolls the transaction back; a `ROLLBACK` that fails there quarantines the handle with the
phase `rollback`. Where `ROLLBACK` leaves the transaction open, the handle closes its connection in the failing
call, which ends the transaction and frees the write lock at once, and every later read and `now` on the
handle returns `Unavailable` with a detail that names the closed connection. This is the one case where a
quarantined handle stops reading: a connection whose transaction stands sees its own staged writes and holds
the write lock, and the adapter never reopens a connection. Closing frees the lock only for a connection that
owns its SQLite handle and holds no unfinalized statement, which `from_connection` asks of its caller; a
close that fails keeps the connection. When `commit` returns, with any result, the handle's
connection holds no transaction and no active statement, which a unit test checks for each judged result. Where
a panic between `BEGIN` and its end leaves a transaction open, the handle's next read, or its next commit while
it holds no fault, rolls it back and quarantines the handle with the phase `rollback`, which frees the write
lock for other handles; a read refuses with `Unavailable` while the transaction still stands, since it would
see that transaction's own writes. A commit on a quarantined handle, and `fault()`, read the handle's state
alone. A fence reads the task row through the read path's own row check and counts every row that check
refuses as damage, also a task body above
the binary's level, unlike a read: step 3 found the `meta` row's level equal to the binary's in the
same transaction, so such a body disagrees with its own store. A version above `i64::MAX` matches no stored
row, so an expected version that does not fit is a conflict at its turn, as the in-memory adapter answers. The
adapter's versions stop at `i64::MAX`: a put under `Version(i64::MAX)` on a row at that version conflicts,
as the port's top version does, where the in-memory adapter would store the next; the adapter's own commits
start at 1 and add 1, so only a row written from outside reaches it, and a wider range needs a layout step. The guards are read after `BEGIN IMMEDIATE`, under the write lock, so
two handles that each check the key the other puts cannot both apply; the conformance case
`two_handles_at_once` races them for 64 rounds.

The handle keeps the layout number and the form level its checks found, and step 3 requires the `meta` row to
hold both, so a handle open across a layout step or a raise of the form level by another process is
quarantined at its next commit and changes nothing. This replaces the sentence of "The store's clock" that the
mark stays 0 until the unit that adds commits: every applied commit now raises the mark to the committing
handle's last reading, so a second handle or a restarted process reads a time at least that reading.

### The rollback rule

After an engine error inside the transaction the adapter reads the connection's autocommit state, issues
`ROLLBACK` only while a transaction is open, and keeps the first error as the fault. Measured on the compiled-in
SQLite 3.54.1, as the specification measured on 3.40.0: a commit that the commit hook refuses (extended code
531) and a store filled under `max_page_count` (code 13) leave the connection already out of its transaction,
and a `ROLLBACK` then fails with code 1; a statement on a zeroed page (code 11) leaves the transaction open with
the write lock held, and `ROLLBACK` then succeeds. Reading the state follows the engine either way, and the case
`quarantines_failed_writer` shows the rollback: after the zeroed-page fault a second handle commits within its
busy timeout.

### Index columns from `index_entries`

Every put writes all five index columns, set or null: `delivery`, `pending_source`, `pending_correlation` and
`open_wait_task` from `index_entries` of the record, and `pending_since` from the event's `created_at` beside
its source entry, so a record enters and leaves an index in the commit that changes it. The bytes are the
delivery id's stored form, the source's text, and the 16 bytes of the correlation id and of the task id.
`pending_since` holds a `created_at` that fits a signed 64-bit value as itself and a later one as its
two's-complement value, since the column is `INTEGER` in a `STRICT` table. The summary therefore reads
`min(CASE WHEN pending_since >= 0 THEN pending_since END)` and `min(pending_since)` in its one statement and
takes the first where it is set, which is the least time compared as an unsigned value. By the lead's ruling
of 2026-12-10 this replaces, for `pending_since` alone, the specification's resolved question that made a
`pending_since` past `i64::MAX` a commit `Unavailable`: the second suite function of the indexed reads stores
pending events at 2^63 ms and more and compares their times as unsigned values, every adapter of the port passes
that suite, and two adapters that differ on a value the port's types allow would be the difference the suite
rules out. Every real time is stored as itself. The summary is the one statement that orders or bounds by
`pending_since`, and a unit test reads it at the boundary: times of 0, `i64::MAX`, 2^63 and `u64::MAX`. The
handle's clock mark keeps the resolved question's rule: a last reading above `i64::MAX` makes the commit
`Unavailable` before `BEGIN`, so a store on a real clock writes no such time by itself.

### What a read returns

`get` and `scan` decode each row's body as the row's kind and check that the decoded record's key equals the
row's key; `scan` orders by the key bytes, whose order within a kind equals the order of `Key`. Each of the four
indexed reads is one statement that names its index (`INDEXED BY`) and binds its kind code, and the three that
return records order by key, so a read never walks a whole kind and a missing index fails at once; the two paged reads bind the `after` key's bytes, or
a zero-length value where `after` is absent, since a null matches no row. A read is one statement, so it reads
one committed state and returns no partial result; it decodes each row from the engine's bytes as the cursor
reaches it and stops at the first row it refuses. Busy past the timeout, or an interrupted statement, returns
`Unavailable` and leaves the handle usable. A row whose tag is above the binary's level returns `Refused` with a
detail that holds both levels, and a `scan` of its kind fails whole; the row quarantines nothing, since a newer
binary wrote it. The engine's corruption error, a body that does not decode, a key that does not match, a
version below 1, a cell of another storage class, a missing required row, a record that lacks the index entry
its indexed read selected it by, and a summary whose count and time disagree return `Unavailable` and
quarantine the handle. The entry check finds a row an index column names wrongly; a record whose body holds an
entry its column lacks stays outside what a read can find. The summary counts the index columns alone and
decodes no body; its statement adds `HAVING count(*) = count(CASE WHEN typeof(pending_since) = 'integer' THEN
1 END)`, so a time of another storage class beside valid ones leaves no row, which is damage. A versioned put's
`UPDATE` adds `AND typeof(version) = 'integer'`, so a damaged version is never taken for a match and repaired.
`now` reads the clock mark under the same rules, and a missing row or a mark that is no integer of 0 or more is
damage. The adapter copies no stored body: each row is decoded from the bytes the engine returns. The engine
itself loads one cell of a row it steps, up to the connection's `SQLITE_LIMIT_LENGTH`, before `decode`
applies `MAX_BODY_LEN`; a read whose cell passes that limit, or that runs out of memory, returns `Unavailable`
and quarantines nothing. A per-cell bound below the engine's limit needs a layout that stores a body's length
or tag apart from the body, which is a layout step. The adapter's statements
name the schema `main`, as its layout checks do, so a `temp` object can never stand in for a store table; the
statement texts are otherwise those of the specification.

### A failed writer is quarantined

A handle whose commit met an engine error other than a busy `BEGIN`, whose transaction-control statement left
the transaction state unchanged, or whose read met damage, is quarantined:
every later commit returns `Unavailable` without an engine statement, for good, and the crate exports nothing that
sets or clears a quarantine, so a fault alone sets it. `get`, `scan`, the four reads and `now` still answer, and
they return what other handles commit later, except on a handle that retired its connection after a `ROLLBACK`
that left the transaction open; the quarantine of one handle stops no other handle and no other
process. The adapter never retries a commit or a sync and never reopens its connection. `fault()` is none until
the quarantine and then holds a `Fault`: the phase (`begin`, `meta row`, `guard`, `put`, `clock mark`, `commit`,
`rollback` or `read`), the error's class (busy, full, I/O, corrupt, other) and the engine's extended code, which
is 0 where the fault carries no engine code: class corrupt for damaged stored bytes, class other for a moved
`meta` row or schema, a transaction-control statement that changed no state, a transaction left open, or an
error the wrapper raised. It holds no
path and no message text. A `Conflict`, a `Fenced`, an `Invalid` and a busy start quarantine nothing. Who reads
`fault()` in a worker loop, a durable quarantine mark and a second read connection are later work.

`from_connection` refuses a connection whose main database is in exclusive locking mode, which would hold the
store's lock against every other handle, and turns `count_changes` off, since a data statement that returns a
count row fails the adapter's writes. An authorizer the caller installed that answers `Ignore` or `Deny` for
the store's data statements or columns is outside the adapter's contract: such a hook can drop a write that
the engine then reports as done, and the boundary checks above cover only `BEGIN`, `COMMIT` and `ROLLBACK`.

One limit stands: after a failed sync inside `COMMIT` no live handle sees the transaction, but a later recovery
of the file may apply it. The record store reports that as `Unavailable`, which leaves the outcome open, as the
port's contract allows.

### The suites' readings of `now` on this adapter

The first suite function's rule on `now` compares readings of its two handles with no commit between them. On
this adapter that rule holds where both handles share one host clock function, since each handle keeps its own
last reading; the conformance case gives both handles one stepped clock. The second function's rule, a reading
on the second handle after a commit through the first is not earlier than the first handle's reading before
that commit, carries the adapter's own promise: the commit raised the mark to that reading, and the case runs
it with a second handle whose host clock is fixed below the first's, so the rule passes through the stored
mark alone. The stopped handle of the second function is a handle quarantined by a commit that the engine's
commit hook refused, reached through `from_connection`. The case runs both functions on a fresh store with a
second handle on the same file, then again after every handle is dropped and the store opened again, each call
with a run number of its own.

### The fourth persistent-store test drops the peer's read before the stop

This entry narrows one sentence of "The record store's contract after the delta round": "it drops the writer's
reply, lets a peer read the batch, stops the store abruptly and reopens it from its persistent state alone to
find the whole batch at its versions." The test this adapter runs is the kill of `step_commits_with_resume_state`
at the second site of a commit, after the commit record and before `COMMIT` returns: the writer's reply is lost,
the process stops abruptly, and the parent reopens the store from its files alone and finds the whole batch at
its versions. It holds no peer's read before the stop. On this engine a peer reads a commit from the log file,
and a process kill keeps the operating system's page cache, so a read before the stop can turn no defect red:
whatever the peer read, the reopened store reads the same pages. Whether `synchronous` holds at `FULL` is read
back by the store file unit's test, and power loss is the deploy increment's to test. The race of two handles
and the overlap of a scan with a commit of many rows stand in `two_handles_at_once`, and the reopen after an
abrupt stop is the kill at each of the three sites.

### The record store refuses a body past `MAX_BODY_LEN` on both adapters

By the lead's ruling of 2026-12-10 this entry replaces the assignment in "A stored body is a tag and the record's
struct" of the in-memory refusal and its suite rule to the unit of the indexed reads: the unit of SQLite
transactions adds both. The in-memory adapter refuses, as `Invalid`, a transaction that holds a put whose
record `encode` refuses, which covers a body longer than `MAX_BODY_LEN` beside the schema version it already
refused; the check stands after `Transaction::is_valid` and before any guard is judged, so
the transaction's result stays one value. The SQLite adapter refuses the same transaction in its step 1. The
second suite function gains one rule, which both adapters pass: a note whose body is exactly `MAX_BODY_LEN`
bytes lands and reads back whole, and a transaction that holds a note one byte longer, before or after a fresh
task, is `Invalid` and applies none of its puts, also where the same transaction holds a failing check, a failing
fence or a stale put, and also as a matching update of the held note; a stopped handle answers the same
transaction `Unavailable`. The suite builds the note's length exactly: subjects fill all
but the last 140 bytes or a little more, and one cursor key, whose length varint takes two bytes, fills the rest.
Four fault controls in the port's test module fail the rule: a store that refuses a body at the bound, one
that applies the other puts of a transaction with an oversized body, one that judges the guards before the
size, and one that checks the size of inserts alone. The record store's suite holds
twenty-seven rules: the twelve of `conformance`, the twelve of `conformance_indexed` and the three of the core's
case. This replaces the count of twenty-six in "The record store's contract with indexed reads".

### The form level at `open`

`from_connection` ends its checks with the last refusal of the store file's order: a `meta` row whose form level
is above the binary's, `SchemaVersion::INITIAL`, is refused as `NewerFormLevel` with both numbers. It reads the
level in the same statement as the `meta` row's layout, after the check of that row, and the handle keeps the
level it found for step 3 of every commit. A form level below 1, or one of another storage class, is a
malformed `meta` row and is refused as `Meta`, whatever the layout cell holds. The crate's form level is now the core's constant, which replaces the
private constant of "One table for all kinds, with index columns". Raising a lower level at `open` arrives with
the first level 2. The store file's unit tests used a form level of 9 as a marker that a layout step keeps the
`meta` row's other columns; that marker is now refused, so they use the clock mark alone as the marker.

### The kill harness and the facts it measured

The kill cases run the test binary itself as the child, with its role in `TOD_ACCEPTANCE_ROLE`, which only files
under `tests/` read. A child installs the engine's commit hook and log hook on its own connection before
`from_connection`, and a hook acts only while armed for the one planned commit: it writes its line and blocks
reading its standard input, so the child dies with its parent. The log hook replaces the engine's automatic
checkpoint on that connection, and one commit stays far below its threshold. Measured on the compiled-in SQLite
3.54.1 on the aarch64 host: the commit hook fires once for each committed write transaction, also one that
changed no page, and never for a read transaction or for `from_connection`'s checks; the log hook fires after
the commit record is in the log and before `COMMIT` returns, so a kill there leaves the commit applied; and the
autocommit states of the rollback rule hold as listed there.

`restart_cost_bounded` counts the callbacks of a progress handler of period 1, installed on the case's connection
after it opens and before `from_connection`: about one for each virtual-machine step that connection runs, and
none of the pager's page reads or the engine's log recovery. It takes N history commits of 30 records each (handled events and settled waits of the
current state's source, correlation id and task, with ids minted in rising time order, and one handled event of
each commit on the delivery id of the measured hit, so the hit's matches grow with history) for store A, and store B
starts as a copy of store A's closed file and takes 9 N further commits. The opening, `get`, the four indexed
reads and two misses (a `get` and a delivery read whose keys sort past the whole history) cost the same count of
engine operations on both stores within 64, and one scan of the event kind costs at least 640 operations more on
B. N is a measurement that replaces the specification's figure of 200. On the aarch64 host, in a debug build at
`synchronous=FULL`, one such commit took about 3.6 ms on a small store and about 4.5 ms as the store grew. At
N = 200 the acceptance binary took about 8 seconds against its 5-second bound; at N = 100, by the lead's first
ruling, it took about 5 seconds, 4.95 to 5.86 seconds over six runs, with no margin. By the lead's ruling of
2026-12-10 15:05 UTC, N is 50: store B takes 450 further commits, and the control still fails a restart that
scans the history by a wide margin. At N = 50 the acceptance binary takes about 2.3 seconds for one seed (2.31 to
2.36 seconds over six runs of seed 0, and at most 2.40 seconds a seed over the seed set after its first run, which
also links the test binary). This replaces the N of 100 that this entry named before. The 30 records a
commit, the 5-second bound and the store's sync mode stay as they ship, and the case adds no knob of its own.

### The record store's adapter after its first review

This entry replaces three sentences of the store file's entries, each for the reason given.

In "`rusqlite` with the engine compiled in; five crates", the role of `crates/tod-store-sqlite`, "the SQLite
record store: the store file today, the record store port in a later unit", becomes "the SQLite record store:
the store file and the record store port over it", since this unit adds the port; the crate's manifest
description says the same.

In "`create` apart from `open`; the check order; one reason for a damaged file", the sentence "beside a reader
that holds the log back, an open reads a log that grows with the commits since that reader began, which the
commit unit's checkpoint rule bounds" promised a rule that this unit does not add. The commit path sets no
checkpoint and `from_connection` keeps the caller's hooks, so beside a reader that holds the log back, or on a
connection whose hook replaces the automatic checkpoint, the log, and the work of the first open after a killed
writer, grow with the commits since; no rule of this crate bounds them. `restart_cost_bounded` measures stores
closed cleanly, with no log, and its progress-handler count does not see the engine's recovery of a log inside
the pager. A bound on the retained log is later work.

In the same entry, "a foreign catalog of any size costs no memory before the application id check" holds for
the adapter's own copies: the first check steps the schema table and keeps no row. The engine itself parses the
schema table when it first prepares a statement, within the connection's limits, which `from_connection` keeps
as the caller set them.

### A handle whose rollback left its transaction open is retired

By the ruling of the campaign's decision panel of 2026-12-10, three seats of three, this entry amends the
specification's decision 6 for one state. Decision 6 publishes that a quarantined handle still reads; that holds
for every quarantine but one. Where a `ROLLBACK` leaves the handle's transaction open, the adapter closes the
connection in the failing call, and the handle holds no connection in that state and no stand-in for one. Every
later call on that handle (`commit`, `get`, `scan`, the four indexed reads and `now`) returns `Unavailable`
without an engine call, and `fault()` keeps the first error as the fault. The reason: a connection left inside its
transaction holds the write lock against every other handle and process, and its reads see rows that were never
committed, so a handle that kept it would stop the store's writers and answer reads off uncommitted rows. This
also replaces the sentence of "One contract transaction is one SQL transaction" that a close that fails keeps the
connection: the handle drops its connection whatever the close returns. The close fails only for a connection that
holds an unfinalized statement, and the handle holds none when it closes; a connection that does not own its
SQLite handle closes nothing, which `from_connection` asks its caller never to pass. The case
`a_rollback_that_leaves_the_transaction_open_retires_the_connection` reads through each of the calls after the
retirement.

### Three limits of the adapter stand

By the lead's ruling of 2026-12-10 three findings of the second review stay declined, each as a limit of the
adapter that this entry states.

- A put under `Version(i64::MAX)` on a row at that version conflicts, as the port's top version does. The stored
  version is the engine's signed 64-bit integer, and the next version does not fit it. The adapter's own commits
  start at 1 and add 1, so only a row written from outside reaches that version; a wider range is a layout step.
  "One contract transaction is one SQL transaction" states the same rule.
- A VFS that locks the store file for the connection's life is the caller's duty on `from_connection`. The caller
  passes a connection on a VFS that lets other processes share the store's write-ahead log, as the default unix
  VFS does, and `open` opens the file on the default VFS. `from_connection` reads `main.locking_mode`, the pager's
  mode; `rusqlite`'s safe interface names no connection's VFS, so the adapter has no check of it.
- An authorizer of the caller's that drops column assignments is the caller's rule on a connection it hands over.
  Such a hook can make an `UPDATE` report success with a column unchanged, and the adapter's boundary checks read
  the transaction state after `BEGIN`, `COMMIT` and `ROLLBACK` alone. The rustdoc of `from_connection` states that
  the caller hands over a connection with no authorizer of its own, and "A failed writer is quarantined" states
  the limit.

### The tests' scratch directories are new, and teardown removes what the case made by name

By the lead's ruling of 2026-12-10 this entry replaces the ticket's line "One directory for each case and seed
under `CARGO_TARGET_TMPDIR`, removed before use and after success", and the mount and link guard that the review
rounds added to its removal before use. A guard that detects mounts and links must be reviewed for every form it
misses, so the tests take a form that needs none. Each case that the record store's unit adds or changes and that
makes a scratch directory makes a new one through `Scratch::new` of `tests/scratch/mod.rs`, which the unit tests
of `src/` share by its path: the name joins the case's name (and seed, for the acceptance cases), the process id,
the time in nanoseconds and a count of the process's cases, and the directory is made, requesting mode 0700, by a
call that fails where the name exists, so nothing is removed before use. A child process of an acceptance case
receives the case's directory on its own command beside its role. The case records by name each directory and
store directory it or `create` makes, and the store file and the engine's three files that can stand in a store
directory. Teardown, after the case's checks pass, unlinks each recorded file, removes each recorded directory,
the last recorded first, and then the case's own directory, each with `remove_dir`, which removes an empty
directory alone. It reads no directory, follows no link, changes no mode and calls no recursive removal. A
recorded entry that never came to stand is passed over; any other failure fails the case with the path, so an
entry the case did not make keeps its directory and fails the teardown by name. A case that fails leaves its
directory in place. The listings that read a closed store's files require each entry to be a regular file before
reading it.

### The record store's cases hold what a planted defect would change

This entry adds to "One contract transaction is one SQL transaction", "The rollback rule", "What a read returns"
and "A failed writer is quarantined". A probe planted defects in the adapter one at a time and ran the cases
against each. The cases caught 206 of 228 at the head before this entry, and the cases below are the ones a
faulty adapter passed without.

- **Two more races of two handles.** The case `two_handles_at_once` keeps its race of 64 rounds, in which each
  commit checks the key the other puts. It gains a race on one key, where both commits of a round put the same
  key under `Absent` and, a round later, under `Version(1)`, and a race on one task's lease, where both commits
  are fenced under the token the task holds and put the task with the next token. In each round exactly one
  commit applies; the other returns `Conflict` of the key, or `Fenced` of the task, or `Unavailable` with no fault
  where its start was busy. An adapter that reads a put's expectation or a fence before `BEGIN IMMEDIATE` and
  trusts it inside the transaction passes the first race and fails these two.
- **A read fails once its index is gone.** Each indexed read names its index, so a handle that is open while a
  peer drops the index returns `Unavailable` from that read. The engine picks the same index for a statement that
  names none, so the answers and the restart case's counts alone cannot tell the two statements apart.
- **The error's text.** `fault()` and the detail of a read's error read `<step> failed: <class> error, code
  <code>`, the step, the class and the engine's code, with no message text of the engine. The quarantine case
  compares the text after each of its three faults and after the scan of the damaged page, and the interrupted
  read compares its detail.
- **Numbers at their edges.** A put under a version above `i64::MAX` conflicts also where its low 63 bits equal
  the row's version. An invalid transaction is `Invalid` ahead of a last reading that fits no engine integer. A
  `meta` row whose layout number or form level is below the handle's quarantines the next commit, as a higher one
  does.
- **The first error stays the fault** where a `ROLLBACK` fails after an engine error inside the transaction: the
  test denies the clock mark's update through the caller's authorizer, then ignores or denies the `ROLLBACK`.
- **A row is its kind with its key bytes.** A subject and a task whose keys hold the same bytes stand in two
  rows, and an update of one leaves the other.
- **An event at the body bound** lands with all four event index columns set: a pending event of exactly
  `MAX_BODY_LEN` bytes with a source of 256 bytes, a delivery key of 236 bytes or more and a correlation id.
  The wait-only task column remains null. Updating the event to handled clears its pending columns.

Three limits stand. The restart case counts the engine's steps for `from_connection`, `get` and the four indexed
reads; the reads a commit makes for its own guards and puts are uncounted. No case reads the connection's
`synchronous` setting after a commit: the store file's unit reads it at adoption, and a missing sync is outside
what a killed process shows. A summary whose count and time disagree and a read on a connection whose
transaction stays open are states the adapter's own statements and its rollback at the start of each call
exclude, so no case reaches the two branches that answer them.

### The engine loads a stored cell up to its own bound

By the lead's ruling of 2026-12-10 on the closing round of the record store's pull request, this entry
withdraws "The engine's length limit bounds one stored cell" and replaces it. That entry had `from_connection`
set the engine's length limit on each handle's connection through `rusqlite`'s `limits` feature and read the
engine's refusal of a longer value as damage. The round showed what the limit costs: `create` returned a handle
without it, the setting ran after a statement that loads the schema, the engine's refusal of a long value and
of a long statement were both read as stored damage, and the bound did not hold while the engine seeks and
compares rows. The limit, the feature and their case are gone, and the three sentences that entry replaced stand
as they were written.

The bound on a stored body is the adapter's: `put` refuses a body above `MAX_BODY_LEN`, as `encode` does, so the
adapter never writes a longer cell. A stored cell above `MAX_BODY_LEN`, which only a writer outside the adapter
can make, is loaded by the engine up to the engine's own bound before the adapter refuses it as damage at
`decode`. The case `an_oversized_stored_body_is_damage` stores bodies one byte past `MAX_BODY_LEN` and twice
that bound and reads each as damage with the adapter's own code 0. An engine error with the code for a value
too long keeps its class from the engine's primary code, as every other engine error does.

### The admission order as the merged code runs it

This entry replaces the order that the second paragraph of "`create` apart from `open`; the check order; one
reason for a damaged file" gives for `from_connection`, now that the record store's branch holds the store file
unit's admission. The reason for writing the order out whole is that a reader who follows a shorter list can move
a check across `synchronous`, and a refusal before that statement must leave the file unread.

`from_connection` runs in this order. It turns the connection's close checkpoint off. It refuses a connection
inside a transaction or with an active statement (after a `ROLLBACK`; where the rollback leaves the connection
idle, the refusal comes after the checks up to `synchronous`, and where it leaves the connection in use, no
further statement runs), then a read-only connection, an attachment, a main file whose name is no UTF-8, a main
file of 0 or 1 bytes, a rollback journal beside the main file, a connection whose file no longer stands at its
name, exclusive main locking and the schema repair setting. It drops the cached schema with
`writable_schema = RESET` and sets and reads back `synchronous=FULL`, the first statement that reads the file.
It refuses a `query_only` connection, sets and reads back `read_uncommitted=OFF` and `count_changes=OFF`, and
refuses a `temp` object. In one read transaction it reads the schema table, checks the main file's length
against its page size and page count, and reads the application id, the layout number, the journal mode, the
schema rows and the `meta` row, ending with the form level. It then refuses a store that the engine marks
read-only and runs any pending layout steps. The rustdoc of `from_connection` gives the same order.

The schema comparison, `layout::holds`, orders the catalog with a `LIMIT` of one row past the layout's count, so
"reading at most one row more than that build holds" in the same entry holds: the bound covers the rows the
engine's sort keeps, and the engine still scans every catalog row into that sort. The case
`the_schema_check_sees_one_object_past_the_layout` adds a view, which sorts after every object of the layout,
and shows that the check reads that one row.

### The scratch helper takes single names and checks each directory before it goes in

This entry replaces the teardown sentences of "The tests' scratch directories are new, and teardown removes what
the case made by name", whose promise that teardown follows no link held for the last component of each removal
alone: a case or store directory replaced by a link sent the unlinks into the link's target, and a recorded path
could be absolute or lie outside the case. Each call of `tests/scratch/mod.rs` that records an entry for teardown
takes a single name: one normal component, with no separator, no parent or current component and no root. A
store or directory is recorded inside the case's own directory or inside a directory the case recorded before,
and the helper joins the name to that directory's path. A name that fails the check fails the case with the path.

Teardown starts at the case's directory and goes one level in at a time. Before it touches an entry inside a
directory, it reads that directory's metadata with `symlink_metadata`, which follows no link, and requires a
directory; the case's directory must also keep the device and inode that `Scratch::new` found. Inside a directory
that passes, it unlinks each recorded file by its name and removes each recorded directory inside it the same
way, the last recorded first, and removes the directory itself with `remove_dir`. A recorded entry that never came
to stand is passed over; an entry that stands as no directory where the case recorded one fails the case with the
path. The check and the removal are separate calls, so the guarantee covers each directory as it stood at its
check. The unit tests of `src/` and the transactions cases keep the `Scratch` that `fresh` made until `remove`
ends the case, so no teardown rebuilds a case from a path. The cases of `tests::teardown` plant a link at a
recorded store directory, at a recorded directory above it and at the case's directory, each beside an outside
sentinel store file, and show that teardown fails with the path and the sentinel stands; they also show that a
name of more than one component fails the case.

### The closing round's declines on the record store

By the lead's ruling of 2026-12-10 on the closing round of the record store's pull request, these findings stay
declined, each as a limit this entry states. The store's files are the adapter's alone, and the increment's fault
model is a killed process: a second writer that edits the catalog, the rows or the scratch tree during a case is
outside that model.

- C27, a cached trigger whose catalog row another writer removed: the commit guard compares the catalog rows on
  disk, and the connection runs the schema it parsed when the schema cookie last changed. A writer that removes a
  catalog row under `writable_schema` at the same cookie is a writer outside the adapter, so the guard covers the
  catalog as the adapter and the engine's own statements leave it.
- C15, a failed close reported as closed: a limit of the retired state. A handle whose `ROLLBACK` failed and whose
  close then failed is unusable: its reads, `now` and commits return `Unavailable`, and the native connection
  keeps its transaction and the write lock until the process ends, which frees the lock.
- C10, an impossible expected version on a damaged row: a put whose expected version is 0 or has no successor
  conflicts before it reads the row, as the port's top version does, so a damaged version cell on that key,
  which only a writer outside the adapter makes, answers `Conflict` there; the next read or guard that meets the
  cell quarantines the handle as damage.
- C36, a child that writes where its environment names: the parent sets the case directory on the child's own
  command, the directory is new and owner-only for each case, and no other process writes to it during a case.
- C18, a damaged-page fixture that may zero a file it did not inspect: the fixture's file stands in the case's new
  owner-only directory, where no other process replaces it between the engine's open and the descriptor's.

The findings at medium and below other than C5, C7 and C8 stay declined with these reasons. C5 (code 18 classed
two ways) closes with the length limit's removal, since the engine's code 18 now takes its class from the
primary code everywhere.

- C13: `fault()` names the first fault and a retired handle's read detail names the closed connection; an
  accessor for the retired state is an addition to the public interface.
- C26, C33, C19, C22, C14, C37, C32, C25, C28, C29, C20: each asks for a stronger test of a rule whose case
  stands; the probe of planted defects measured these cases, and its misses stand in the pull request.
- C17: the listings read files in the case's new owner-only directory, which no other process changes.
- C35: the case directories stand under the build's target directory; a umask that clears the owner's bits fails
  the first store of a case with a permission error, and no case passes wrongly.
- C12, C23, C21, C24: the text of a comment or a message, whose rule the code and its case state.
- C31: the length limit whose slack it names is gone. The probe still tests a pending event at the body bound
  with all four event index columns set.
- C30: a failure to build the scratch schema after the layout commits reports the layout step; the store is
  complete, and a retry of `create` returns `PathExists`, which the rustdoc's retry rule covers.
- C11: a malformed layout or form level in the commit's `meta` read quarantines the handle as every fault there
  does; only the class in the fault differs.
- C34: `now` calls the host clock before it takes the handle's lock, as its rustdoc states, on every call.

### A refusal for an attachment keeps the close checkpoint off

This entry replaces the exception of "A refusal closes without the checkpoint from the first check", which gave a
refused connection back the caller's close checkpoint setting wherever the main file's log read absent or empty.
That setting covers every pager of the connection, and the main log's length says nothing of an attached
database's log: a caller connection with an attached database in write-ahead-log mode at `synchronous=OFF`, whose
log held a peer's commit made at FULL, was refused at "check for attached databases" and its close folded the
attached log unsynced and removed it. A refused connection now takes back the caller's setting only where it has
no attached database and the main log reads absent or empty; a connection with an attachment closes without the
checkpoint, so the attached log keeps every frame it holds. The case
`an_attachment_refusal_keeps_the_attached_log_beside_an_empty_main_log` of `tests/admission.rs` shows the attached
log's bytes unchanged after the refusal. The change is to `SqliteStore::settle` and the rustdoc of
`from_connection`, both of the store file unit's admission, by the lead's ruling on finding C9 of the record
store's closing round.

### Body validation and the in-memory store lock

This refines "The record store refuses a body past `MAX_BODY_LEN` on both adapters". The in-memory
store checks transaction shape and counts each body's encoded bytes before taking the shared lock.
The counter uses the same serializer, schema-version check and size bound as the byte-producing
encoder. It needs no body buffer. These checks depend only on the caller's transaction, so readers
can proceed while they run. Under the lock, an unavailable handle still takes precedence over invalid
input, and all guards, put expectations and row changes see one state. A killed handle can therefore
count the bytes of up to 64 puts before refusing them. Doing that work outside the lock keeps it off
other handles' read paths and avoids a second lock acquisition for a successful commit.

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

### The event mix, version 1

The module `mix` of the library target of the package `tod` defines the fixed event mix once, in wrapping
64-bit integer arithmetic, shifts, xor and remainder, so every host computes the same mix for a seed. It is the
load that `bytes_per_event` and `hot_bytes` take in. Its parameters and the evidence for each:

| Parameter | Value | Evidence |
|---|---|---|
| Events | 100,000, one payload each | Large enough that the stores' fixed costs (headers, the first pages of each file) fall below 1 percent of the reading |
| Repeats | exactly 25,000, each of an earlier payload of its own compartment | An estimate of the repeat share, recorded as OQ3 of the package 1 specification (issue #19); the first deployment's measurement replaces it |
| Distinct payloads | 75,000, summing to 307,200,000 bytes for every seed | The build plan's budget of 4,096 bytes for each event; 250 sizes, each the length of 300 payloads, with a mean of 4,096 and a long tail to 88,383 |
| Compartments, sources | 4 compartments, 8 sources (two for each) | The smallest set that exercises the compartment in the blob store's key and more than one source cursor per compartment |
| Tasks, subjects, kinds | 500 tasks (task `t` in compartment `t % 4`), 2,000 subjects, 8 kind labels | Spread enough that no record field repeats in every row |
| Correlation | one event in eight, by draw | Fills the correlation index column for a part of the pending events |
| Payload text | an index line, then lines of one of 255 topics over 511 shapes and 4,095 words | Text with the skew of real reports; nothing is compressed in this increment, so the stored payload bytes depend on the lengths alone; the allocated bytes also hold the blob store's hash index, whose page layout follows the payloads' hashes |

The streams, the event list, the attributes and the payload text follow decision 10 of the package 1
specification (issue #19) word for word. A test of `tests/mix.rs` pins a BLAKE3 digest of `events(0)` and its first 256 payloads, which a
reference generator written apart from this code gave, beside the vectors of each layer. A change of the mix
moves every later reading, so it is a new entry here that names this one, with the new digest.

### The mix's record values

The footprint turns each event of the mix into records with these values, fixed before any full reading
existed:

- The clock starts at 1,800,000,000,000 milliseconds and advances one millisecond for each event: event `i` is
  built at the start plus `i`, which is also its `created_at`. The footprint steps the record store's host clock
  to that time and reads the store's clock, as intake will, and the reading is the event's time and the time of
  its mints; so each commit raises the store's clock mark to its last event's time.
- The `SourceId` of source `s` is `mix-source-<s>`; the kind label of kind `k` is `mix.kind.<k>`; the delivery
  key is the 36-character key of the attribute stream.
- The `n`th mint draws twice from `Stream(0, 0x6964, n)`, the first draw the high 64 bits. Mints 0 to 3 are the
  four scopes, one bounding each compartment, whose `CompartmentId` is derived from it; 4 to 503 the tasks; 504
  to 2,503 the subjects; all at the start time. Event `i` mints its `EventId` at `n = 2,504 + 2 i` and, where it
  carries one, its `CorrelationId` at `n = 2,505 + 2 i`, at its own time. An id that cannot be minted is an
  error of the footprint.
- An event holds its compartment's scope and compartment, its one subject, its kind label, its delivery id
  (the source's text and the key), the hash its put returned, the status `Pending`, `task` set to its task's id,
  and its correlation id where it carries one.
- Each source has one cursor, with its compartment's scope and compartment, the start position, a staleness
  bound of 60,000 milliseconds, and as `created_at` the time of the first event of the chunk that first puts
  it. The first chunk whose first event names a source puts its cursor under `Absent`; each later such chunk
  puts the same cursor under its stored version.

### The footprint takes the mix in as intake will, and its counting rule

The module `footprint` makes its two stores itself, in `records` and `blobs` under the directory it is given:
the record store through `SqliteStore::create` with a stepped host clock, and the blob store through
`FsBlobStore::create` with `Durability::NoSync`. It takes the events in at seed 0 in mix order, in chunks of 30,
the intake commit bound of issue #1, which a compile-time check ties to `COMMIT_BOUND` of the core: for each event one `put` of its payload, then one commit for each chunk
that holds its events, each under `Expect::Absent`, and the cursor of the chunk's first event's source. A
payload's put returns before the commit that names its hash. It writes events and source cursors alone and
runs only the adapters' own statements, so no statement of its own rewrites or compacts a store; `rusqlite`
stands under the package's `[dev-dependencies]` alone. One stepped clock drives the minted ids and the record
store's host clock, and the draws are seeded, so two runs write the same rows. A refused clock read, put or
commit is an error. Before any write, the routine refuses with `NotPrivate` a directory that is absent, a link,
not a directory or writable by its group or others, and with `Occupied` a directory that already holds `records`
or `blobs`, a dangling link among the cases; it then makes neither store beside another's data in the directory
as the call found it. The caller keeps the directory and its ancestors in place, and lets no other process write
under it, until the call returns: the checks are by name and the walk resolves the two store names again after
both stores are dropped.

The counts it returns are its own tallies: the events it committed; the puts whose pair of compartment and
returned hash the run had not seen before; the summed length of those payloads. They show that the whole mix
went in. That the store keeps a repeat once is shown by the blob store's acceptance case and by the row count
of the 2,000-event case of `tests/mix.rs`.

The counting rule: after the mix is taken in and both stores are dropped, the footprint is the sum, over every
regular file under the two store directories, of the bytes the filesystem allocates to the file, its block
count times 512. Directories are left out of the sum, and the routine fails where a name ending in `-wal` or
`-shm` remains. `hot_bytes` is that sum; `bytes_per_event` is that sum divided by 100,000, printed exactly.
Both are read on a local filesystem with 4 KiB blocks that stores bytes as written. The block count holds what
the filesystem charges to the file, its blocks of extent maps and any preallocation among them, so two readings
compare on the same terms only on the same kind of filesystem.

One pure function of the library, `measure_line`, returns a measure's line from the routine's result. It
returns the line only for 100,000 events, 75,000 writing puts, a distinct sum of at least 307,200,000 and a byte
sum at least the distinct sum, and `None` for any other result, so a bench main that passes its own run's
result prints no reading of a store that did not take the whole mix in. `measure_line` judges the tallies it is
given, and `Footprint`'s fields are public, so a value built by hand with the whole mix's counts passes it. The
lead's ruling on that hole keeps both public, since `tests/mix.rs` pins the line function from outside the
library, and holds the rule that a bench main builds no result value and holds no number by two checks: the unit
test `each_measured_bench_main_is_one_call_of_the_bench` of `src/lib.rs`, which reads the two bench files' text,
binds them to their targets through the manifest test and finds there the one expected call, no `Footprint`, no
`measure_line` and no digit; and the read of the judged files before landing, where a reader who built none of
the code checks that each of the two mains is the one call. The text test reads the files' text alone, so a main
that reached the same end through another public item is for the read to find. Each of the two bench mains is one call of `footprint::bench` with its own target
name and the target's scratch directory, `CARGO_TARGET_TMPDIR`, which the compiler fills in. `bench` refuses a
name outside `MEASURED` before any filesystem call. It takes the mix in once under a new directory of its run,
which "The package `tod`'s scratch directories are new and removed by name" gives, and prints what the line
function returns. Every failure, a removal that leaves the run's directory among them, writes its cause to
standard error, prints nothing to standard output and exits with a failure. The cases drive the refusals before the take-in by exit status; no case observes standard
output in a child process, and the path where a whole take-in meets a refusal of the line function runs on a
host that breaks the counting rule's filesystem precondition alone. A bench main holds no number and reads no
environment variable.

### The package `tod` wires the two stores behind two features

This entry replaces, for the package `tod`, the role of "Four crates, each with its layer" and the start
with no dependency that the entry states: the package's role is the `tod` binary, the wiring of the two stores,
the event mix and the bench targets of the six measures. `tod-core` becomes a dependency of the library target. `tod-store-sqlite` and `tod-blob-fs` are
optional dependencies behind the features `store-sqlite` and `blob-fs`, both on by default. The modules
`stores` and `footprint`, the benches `bytes_per_event` and `hot_bytes` (by `required-features`) and the tests
that use them compile only with both features on; the mix, the line function and the budget table need
neither. The package's `src/` implements no port. The set of packages in the lock file stays the same: the
three dependencies are workspace crates, and `rusqlite` under `[dev-dependencies]` takes the workspace's one
declaration, so the package `tod` gains edges to packages the lock file already holds. This entry also replaces
in part the dependency bullet of "A model request is a trace entry whose payload is a manifest blob": `tod-core`
moves from the dev-dependencies to the dependencies, unconditional, because the footprint builds the core's
records and ids and calls its ports; `tod-kernel` stays a dev-dependency, for the acceptance case alone. The new direct dependencies, each with its
reason and its transitive count from `cargo tree -e normal,build`, the crate itself left out:

- `tod-store-sqlite` (optional, `store-sqlite`): the record store that `stores` wires and the footprint
  commits through; 28 crates, `tod-core` and `rusqlite` with theirs.
- `tod-blob-fs` (optional, `blob-fs`): the blob store that `stores` wires and the footprint puts through; 28
  crates, the same graph.
- `rusqlite` (dev-dependency): the row count of each compartment's file and the held reader of the
  engine-log case in `tests/mix.rs`, through the test's own connection; 10 crates, all in the lock file
  already.

`cargo deny --config` with the campaign's policy reports advisories, bans, licenses and sources ok, and `cargo
machete` finds no unused dependency.

`stores::create(root)` and `stores::open(root)` each return the two handles or the module's own error, which
holds an adapter's error or the wiring's refusal. Each resolves `root` to an absolute path once, at entry, and
derives every later path from it, so a change of the working directory during the call cannot split the pair.
The record store stands in `records` and the blob store in `blobs` under the root; `create` makes the root with
mode 0700 where it is absent, syncs the directory that holds the root's entry, opened as `root/..` so a root
spelled with a final `..` syncs the right one, on every call before either store is made, passes the record store the system clock of its crate and makes the blob
store with `Full`. A root that holds exactly one of the two names is refused by both functions with
`OneStore`, and `open` refuses a blob store whose marker is not `Full` with `NotFull`, so the wiring starts no
store empty beside the other's data in a root as the call found it. Both functions first refuse with
`NotPrivate` an existing root that is a symbolic link or another entry that is not a directory, or that its group
or others can write, and only then judge the two names; an existing root's mode is kept as it is. The caller
provisions the root under its own trusted control, keeps the root and its ancestors in place and writable by
their owner alone for the call and the life of both handles, and lets processes of this binary alone create or
replace `records`, `blobs` and the entries inside them, as each adapter asks of its own directory. The checks
judge the root and the two names by name before the adapters act, so an outside write between a check and an
adapter's call can redirect a lookup or publish a store beside the other; the wiring reserves neither name.

`open` creates neither store, nor the root, nor a marker; the record store's engine opens its log and index
beside an existing store file, and the record store's `open` runs any pending layout step. `open` opens and
judges the blob store first, so a `NotFull` refusal comes before the record store's `open` could run a layout
step on a pair the wiring refuses, and then syncs the blob store's directory, so the marker's entry is behind a
completed sync before a record handle exists. Behind the record store's `open` and ahead of the returned pair,
`open` syncs the record store's directory and answers `Root` with the failure's kind, dropping the record handle:
after a clean close the engine removes its log, makes it again at the first read of that `open`, and discards
the result of its own sync of that directory, so the wiring's checked sync puts the new log's entry behind a
completed sync before the record handle can acknowledge a commit through that log. A record store handle whose rollback left its transaction open answers
`Unavailable` to its record calls and `now`, and its `fault()` keeps the first fault; an ordinary quarantined
handle still reads. The caller drops both handles and calls `stores::open` again, whose `SqliteStore::open` runs
its own path checks, opens a connection of its own with no authorizer, and then runs the store validation that
`from_connection` also runs on a connection it admits.

### `bytes_per_event` and `hot_bytes` are measured

This entry replaces in part "Bench targets print budgets, and a budget only tightens" and "No entry loosens a
budget". The budget table `BUDGETS` holds four rows: `burst_intake`, `recovery_throughput`,
`oldest_pending_age` and `cost_per_accepted_report`, whose bench targets still print their budgets. The
constant `MEASURED` names `bytes_per_event` and `hot_bytes`, whose bench targets print a measurement through
the footprint and `measure_line`. The unit test over the manifest compares its bench targets with the four
rows and the two measured names. Every other line of the two replaced entries stands: a budget only tightens.
The first readings below are historical observations; the measure gate compares each pull request's reading
with its base's, measured on the bench host.

| Measure | Budget it replaces | First reading |
|---|---|---|
| `bytes_per_event` | 4,096 | 3740.75392 |
| `hot_bytes` | 409,600,000 | 374,075,392 |

The first readings come from `cargo bench -p tod --bench bytes_per_event` and `--bench hot_bytes` on the
aarch64 host, each run twice with equal values. After the footprint began to read the record store's clock for
each event, both commands gave the same values again, twice each, with the scratch directory on a local xfs
filesystem with 4,096-byte blocks; the first readings' filesystem was not recorded. Both are at or under their budgets, and `bytes_per_event` is
above 3,072, the floor below which a reading would show compression that this increment does not have.

### The package `tod`'s scratch directories are new and removed by name

By the lead's ruling, this entry replaces the sentence of "The footprint takes the mix in as intake will, and its
counting rule" by which `bench` "resolves `tmp/<measure>` to an absolute path once, removes that directory before
and after", and it answers the review panel's C2 and C28 of the first round and C1 and C50 of the second. A
scratch directory is new: a call that fails where the name exists makes it, so nothing is removed before use, and
what the run or the case made is removed by name at its end, with no walk and no recursive removal.

`bench` makes `tmp/<measure>-<process id>-<nanoseconds since the epoch>` with mode 0700, resolved to an absolute
path once, with a time of 0 where the clock stands before the epoch, and fails the run with a message where the
name exists. `tmp` must exist; the bench mains pass
`CARGO_TARGET_TMPDIR`, which Cargo makes. After the take-in it unlinks, with `remove_file`, the files it knows the
two stores hold: in `records` the record store's file, and in `blobs` the blob store's marker `LAYOUT` and the file
of each of the mix's four compartments, each database file with its `-wal`, `-shm` and `-journal` names, where an
absent name passes. It then removes `records`, `blobs` and its own directory with `remove_dir`, which removes an
empty directory alone. Before it unlinks a name, its own directory must keep the device and inode it had when the
run made it, and each store directory must read through `symlink_metadata` as a directory. The first entry it
cannot remove, a directory that holds an entry the run did not make among them, ends the run with a failure that
names the path, and the directory stays. The check and each removal are separate calls, so the guarantee covers
each directory as it stood at its check. The bench holds the blob store's file names as the blob store's layout 1
writes them; a name a later layout adds stays, and the run fails with its directory's path.

The tests of the package `tod` take the blob store's helper, `crates/tod-blob-fs/tests/support/scratch.rs`, through
a `#[path]` module in each test binary and in the unit tests of `footprint.rs`, so the workspace holds the one
design of "The tests remove what they made, by name" for both packages; a case's directory name starts with the
name of the package whose binary includes the helper. The helper's own tests stay in `tod-blob-fs`. Each case of
`tests/mix.rs`, `tests/relative_root.rs` and `prompt_rebuilt_exactly::on_disk` takes a new directory through
`Scratch::new` under `CARGO_TARGET_TMPDIR`, the on-disk case with its seed in the name, records each store's
directory, its file or marker, each compartment's file and the engine's files beside each database file, its
own fixtures and the directories it makes, and ends with `Scratch::finish`. A case that reopens a store keeps
the same directory for both opens. This replaces, for those cases, the ticket's words "removed before use and
after success".

### The package `tod`'s cases hold what a planted defect would change

This entry adds to "The event mix, version 1", "The footprint takes the mix in as intake will, and its counting
rule", "The package `tod` wires the two stores behind two features" and "The package `tod`'s scratch
directories are new and removed by name", and it replaces one sentence of the second: "no case observes
standard output in a child process, and the path where a whole take-in meets a refusal of the line function
runs on a host that breaks the counting rule's filesystem precondition alone". A probe planted 343 defects in
the package's `src/`, its manifest and bench mains, the two adapters and the kernel's trace methods, one at a
time, and ran `cargo nextest run -p tod` at seed 0 against each. The cases caught 290 at the head before this
entry and catch 324 with it. The cases below are the ones a faulty build passed without.

- **Digests of five more seeds.** `tests/mix.rs` pins the digest's input length and BLAKE3 hash for seeds 1, 2,
  3, 4,294,967,296 and 18,446,744,073,709,551,615. A second generator, written from decision 10 apart from this
  code, gave them; it gives the pinned digest of seed 0. At seed 0 `mix64(0)` is 0 and the last event makes a
  distinct payload, so a plain stream that starts at `mix64(seed)` and a decision draw taken after all distinct
  payloads are made both pass the digest of seed 0. Seeds 1 and 4,294,967,296 end with a repeat that takes no
  decision draw, and the case asserts that they do.
- **A refused put and a refused clock read end the take.** A unit case plants a file that is no store file at
  the first event's compartment name, and another removes the record store's `meta` row through the test's own
  connection; each asserts the error's variant and that nothing is counted. The refused-commit case now reads
  back every payload of the refused chunk, which shows that each put precedes the commit that names its hash,
  and finds the next new payload absent.
- **The walk counts allocated blocks of regular files alone.** A unit case walks a directory that holds a
  file whose length lies past its written bytes, a file whose name starts with a dot, a link to a file outside
  and a directory large enough to hold blocks of its own, and compares the sum with the two files' block
  counts; a directory that is gone fails the walk. On the hosts' filesystem a small directory holds no block and
  a store file's length rounds up to its blocks, so the 2,000-event case alone passes a walk that counts
  directories or rounded lengths. The case needs a filesystem under the workspace's `target/tmp` that charges a
  directory its blocks.
- **The bench's body runs in a child process.** `bench(measure, tmp)` is one call of the private
  `run(measure, tmp, count)` with `mix::EVENTS`; this adds three production lines. A unit case starts itself
  again in a child process that runs `run` over 600 events and reads the child's two streams: the line function
  refuses the footprint, so the run fails, names the refusal on standard error and writes no `tod-measure` line
  and no cause to standard output, and it removes its own directory beside an entry at the measure's bare
  name. A second case runs the child under a umask of 200, where the record store cannot be made: the failed
  take-in still removes the run's directory. A third plants an entry in the run's directory while the child
  takes the events in: the run fails with the directory's path as its cause and leaves the entry.
- **The removal.** The run directory's mode is 0700; the removal unlinks the `-wal`, `-shm` and `-journal` name
  of each database file, removes a run that made no store or the record store alone, and leaves a run directory
  that holds a stray entry beside the two stores.
- **A refused bench name touches nothing.** The bench's refusal case compares the modification and change times
  of the three directories a run could stand in. With the by-name removal a bench that lost its name guard
  takes the mix in, fails at the line function and removes its directory, which the byte-for-byte snapshot
  alone passes.
- **The wiring.** `take_in` refuses an absent directory and makes none. `stores::create` makes an absent root
  0700 under a umask of 177, in a child process.
- **The manifest and the mains.** No dependency table other than `[dev-dependencies]` names `rusqlite`, and each
  of the four budget mains is the one call of `print_budget_line` with its own target's name.
- **The whole mix reads back** in the ignored `mix::footprint_split`: the reopened record store reads the last
  event's time from its clock mark, holds 100,000 events, one at each millisecond from the start, and one
  cursor for each source, whose versions sum to the count of commits.
- **A held-out round.** A mutation tool then wrote 247 further defects in the package's `src/`: replaced
  function bodies, operators and match guards. Of the 228 that built, the cases before this entry caught 211, two
  of them by a case that never ends. From the rest came four cases: the run directory's refusal is compared as
  a whole text, and a name below a regular file fails with another text; a store file that cannot be unlinked
  ends the removal with that file's path; a root below a directory that its owner cannot search is a lookup
  error from `create`, `open` and `take_in`, and no absent root; and `each_refusal_names_its_reason` pins the
  text of each refusal of the wiring and of the footprint.

Limits that stand. The line a bench prints on success, its count of lines, its exit status and the count of
events it passes to the take-in are judged by the bench commands alone, since no default case takes the whole
mix in; the same holds for the four budget targets' standard output. The record values are judged on the first
2,000 events: a defect that first shows behind them is judged by the bench commands and `footprint_split` where
it stops a commit or moves the clock mark, the events' times or the cursors' versions, and is unjudged where it
changes another field of a late event. No case observes whether a repeated payload is put again, or the order
of the records inside one commit: the stores hold the same bytes either way. No case races a second caller with
`create`, and no case observes a sync that `open` makes.

### The footprint keeps directory handles through cleanup

This replaces the directory type checks in "The package `tod`'s scratch directories are new and removed by
name". A directory at the expected path can belong to a different run. The bench keeps the run directory open,
opens the record directory after successful record-store creation, and creates and opens the empty blob directory
before the blob adapter writes its marker. It reapplies mode 0700 after creating a directory because the umask
can clear owner permissions. The public `take_in` still leaves both stores with its caller.

Before removing any files, cleanup compares each named directory's device and inode with the open handle. If a
store name exists without a matching handle, cleanup stops and reports its path. This includes a record directory
left by a failed create before the adapter returned a handle. Cleanup unlinks known files relative to the held
store directory, including the blob marker's temporary name `.new-LAYOUT`. It checks identity again before each
directory removal. The caller controls the parent namespace through the final removal. The bench host must expose
open directories through `/proc/self/fd` on Linux or a traversable `/dev/fd` on other Unix systems.

This also replaces three fixture assumptions in "The package `tod`'s cases hold what a planted defect would
change". The allocation test compares regular-file blocks regardless of how the filesystem accounts for directory
blocks. The short-run child applies its selected fixture after the directory is claimed and before intake. Its
umask clears the owner's write bit; the child checks mode 0700 before it plants a stray file or explicitly makes
the directory read-only. Neither refusal depends on scheduling the parent during intake.
