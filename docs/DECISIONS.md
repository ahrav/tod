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
the stopped handle refuses every commit, applies nothing and answers every read while the live handle commits;
after each refusal the live handle's whole scan of `Subject` equals its scan before, and before and after the
live write the stopped handle's whole scan of `Subject` equals the live handle's, beside the reads of the
fixture's keys, so a refused commit that adds, drops or changes another subject's row fails, and so does a
stopped handle whose scan leaves out another subject's row.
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

### The sandbox runs jobs on compute instances and declares recovery

This entry redefines a provisional method of "Six ports are called at M0 and thirteen are provisional", as
#1's decision 7 asks of a redefinition, and adds methods to two provisional ports.

`Sandbox::submit` takes the instance as its first parameter: `submit(sandbox, correlation, command)` runs one
job of that instance under the correlation id. A new tool call made after its stored wait timed out runs in a
new instance under a new correlation id, while a retry of a submit whose reply was lost or timed out keeps its
id. A stale holder's late submit names its old instance; once that instance was released or its backend ended
it, the submit is refused where its id was never accepted, and an id accepted before answers `Duplicate` on any
instance. A second start method would leave two ways to start a job. The redefined `submit` forces three
changes in `conformance::sandbox::in_memory`: the suite function gains its `instance` parameter; the case builds
a compute adapter, provisions an instance and builds the sandbox with `InMemorySandbox::new(compute)`; and the
two command literals gain the version byte. The in-memory sandbox is built over an `Arc<InMemoryCompute>` and
derives no `Default`, so it departs from the rule of #8's ticket that an in-memory adapter derives `Default` and
has no `new`: its instances are the compute adapter's, and a sandbox without them has nothing to run a job on.
`JobLog`, `LiveInstance` and `Submission` keep the public fields with no constructor that the ticket's Scope
gives them, which departs from #8's rule that a value type has a constructor; each is a plain answer that a
caller reads field by field. The rustdoc of `Submitted` in `runner.rs` still says that the in-memory adapters
model only acceptance; this unit leaves `runner.rs` unchanged, as its ticket bounds it, so `Sandbox::submit`
states how the sandbox's result arrives and the unit that next edits `runner.rs` rewords that sentence.

The sandbox's module of `crates/tod-core/tests/conformance.rs` departs from "The two list files keep one form"
in two points. It holds four `#[should_panic]` cases beside `in_memory`, one for each control and each way a job
leaves the adapter's hold: a `#[should_panic]` case checks its panic message at the test's boundary, so each
such check is a test of its own, and each name still starts with `conformance::sandbox::`, the prefix the grader
filters on. It holds two module-level helpers, `job` and `ended_job`, because `in_memory` and the panic cases
share them; the helpers that only `in_memory` uses stand inside it.

The sandbox's suites depart from "A port's suite asserts what the port's own methods can set up". The ticket
fixes the seven steps of `conformance_recovery` and the signatures of both suites, so rules that the trait alone
can set up stand only in `conformance::sandbox::in_memory`: a workspace and a cache live with no job; a repeat
that answers `Duplicate` before its command is judged, across instances and after either instance ended; a
refusal of an ended or never-issued instance and of a byte 0 of another version followed by a later version
byte, each leaving the id free; a severed log read and submit that a reached authority would refuse; and log
reads at nonzero offsets of known output. A pass of the two suites does not establish these rules for another
adapter. They move into the shared suite with the first real sandbox adapter, beside the rules that need the
in-memory controls. The suite checks each kind's recovery against its first declaration on a second read,
after a job is accepted, and after each change in reach or instance liveness. A second fresh id in the outage
step lets the suite retry on the live instance after restore without consuming the id used to test refusal
after the instance ends.

Each suite function has fault controls in its port file's unit tests, as the record store's suites have. A
wrapper over the in-memory adapter counts the suite's calls by method and gives one call a wrong answer. The
control sweeps each call with the wrong answers listed for that method and expects a panic every time. A
separate compute case makes the first release report success while leaving the instance live. The tests
also pin what a clean run calls: 9 submits, 5 log reads, 24 recovery reads
and 24 probes (12 of a job, 6 of the workspace, 6 of the cache) for `conformance_recovery`, and 5 provisions (three
for the first owner, then two for the second), 24 `held` reads and 6 releases for the compute suite, so a step
left out fails a test too. The submit suite's control pins no count, since unit U1 changes the shared helper
`submits_once`. Both falsifiers of P5-RECOVERY stand as named controls: a sandbox that answers `Gone` to a probe
that did not reach the authority fails the severed step, and a backend whose `release` leaves the instance in
`held` fails the first `held` read after a release. A sandbox that runs an empty command, or one whose byte 0 is
0 or 2, fails the live step.

`Compute` gains `held(owner)`, the owner's instances that are neither released nor ended, each with its
`until`, in handle order; it compares no time. `provision` starts a new instance on every call, and after
`OutcomeUnknown` the caller finds an instance whose handle it lacks through `held`. `held` lists every live
instance of the owner, the unknown provision's once the backend has started it, and names no request, so the
caller accounts for every instance it lists; an empty read leaves open whether the failed call took effect or
will take effect later. A handle carries no backend: it names an instance only in the backend that issued it, and
each port that takes one judges it against its own backend. A backend ends an instance once its own clock
reaches `until`; an ended instance stays ended, its handle is never issued again, and it leaves `held`.
`InMemoryCompute` keeps a live map of each instance's owner and `until` and reads no clock; its controls are
`live`, `reap(now)`, which ends each instance whose `until` is at or before `now`, and `answer_unknown_once`,
after which the next `provision` starts its instance and answers `OutcomeUnknown`; where every handle is used,
that call consumes the arm and answers `Refused`, as an unarmed call does. The compute suite checks `held` of
both owners after every provision and release, and first asserts that neither owner holds an instance. Its
caller reserves both owners to the suite until the call returns and runs it on a backend that serves no workload
a wrong handle could name, since the cleanup releases every handle the adapter returned. The suite keeps an
instance in its cleanup list until `release` succeeds and both owners' `held` reads confirm the expected sets.
If a backend reports success without ending the instance, cleanup attempts the release again. After an
`OutcomeUnknown` provision the suite reads `held` of the owner once and takes each listed instance into the
cleanup before it reports the failed provision.

The sandbox's added rules:

- `submit` judges in this order: an authority out of reach answers `Unavailable`; an id accepted before answers
  `Duplicate`, whatever instance and command the repeat names; an instance that ended, was released or was
  never issued answers `Refused`; a command that is empty or whose byte 0 is not `COMMAND_V1` (1) answers
  `Refused`; otherwise one job is accepted and the answer is `New`. The key is the correlation id alone,
  across instances, and `sandbox` names an instance of the sandbox's compute backend. After `OutcomeUnknown` a
  job may stand under the id; a retry is judged in the same order, and one that succeeds answers `New` or
  `Duplicate`. The job's result arrives later as an intake event under the correlation id.
- The in-memory adapter reads the compute adapter's live set under its own lock, in the same hold in which it
  checks the accepted ids and inserts the new job, and reads it only for an id with no accepted submit. The
  ticket's Scope placed that read before the lock. That order admits two overlapping submits of one fresh id on
  one live instance, each reached, unarmed and with a valid command, with a release between them, that answer
  `New` and `Refused`: the first read the instance live before the release, the second judged after it, found no
  accepted id and refused the ended instance, and the first then inserted its job. No order of the two calls and
  the release gives that pair. Under the lock, every read and write of the sandbox's jobs for one call happens in
  one hold, so the call takes effect at its read of the live set; a release that lands after the read orders
  after the acceptance, and the job then reads gone, as a job of any released instance does. Overlapping submits
  of one id accept at most one job; under those conditions the pair answers `New` and `Duplicate`, or `Refused`
  twice, and a lost response can stand for an accepted job. The adapters' own methods that hold both locks
  (`submit`, `log`, `probe`, `append` and `finish`) take the sandbox's lock first and the compute adapter's
  second, and the compute adapter never takes the sandbox's lock, so those acquisitions form no cycle. Both
  adapters format no field in `Debug`, so a caller's formatter runs while neither holds a lock; code that a caller
  runs under its own locks stays outside this order. A unit test releases the instance immediately before
  `submit` acquires the sandbox lock. A liveness read before that boundary sees the instance live and admits
  the job; a read under the lock sees the release and refuses it. The test needs no thread scheduling, and
  the release hook is compiled only for unit tests.
- `log(job, from, max)` returns at most `max` bytes from offset `from` and `next`, the offset after the last
  byte returned: `Unavailable` out of reach, `Refused` for a job the sandbox does not hold (no accepted submit,
  or its instance ended) and for a `from` past the end, even with a `max` of 0, and no bytes with `next ==
  from` at the end or for a `max` of 0. Otherwise it returns at least one byte: the contiguous bytes from
  `from`, at most `max` of the output in that read's view, with `next` equal to `from` plus their count. A short
  read is allowed. An empty read with a positive `max` marks the current end of the output, which a live job can
  extend, and says nothing of whether the job has finished. A byte at an offset never changes.
- The resource kinds are a closed set, `Job`, `Workspace` and `Cache`, and `recovery(kind)` answers one value
  for each on every call. A job is `Reattach`; the in-memory adapter declares `Rebuild` for a workspace and
  `Recompute` for a cache.
- `probe(handle)` answers `Unknown`, `Gone` or `Live` and has no error channel, so no caller can map a failed
  probe to gone. An authority out of reach in the call is `Unknown` for every handle, and so is a probe that
  gets no valid answer from the authority, declined, lost or late. Reached, a job is `Live` while its submit was
  accepted and its instance is live, a workspace or a cache while its instance is live, and each is `Gone`
  otherwise. A handle of an issued instance that ended never reads `Live` again. A probe that answered gone
  closes nothing: a job id with no accepted submit reads `Live` once a submit under it is accepted, and a
  workspace or a cache of an instance not yet issued reads `Live` once the backend issues it. A probe changes
  nothing and stores no answer.
- The in-memory sandbox holds one armed fault: `fail_next_submit` and `lose_next_submit_response` each replace
  an armed one, and the next `submit` call consumes the arm whatever that call is. A severed call answers
  `Unavailable` and accepts nothing; a reached call under `fail_next_submit` accepts nothing and answers the
  armed kind, before a `Duplicate` or a refusal, and one under `lose_next_submit_response` judges as it would
  unarmed and answers `OutcomeUnknown`. A log read and a probe leave the arm for the next submit. `append` and `finish` act whether or not the authority is severed, change
  no job state, and panic, at their caller's line and after they drop the lock, for a job the adapter does not
  hold.
- Each function that matches over `ResourceKind`, `ResourceHandle`, `Recovery` or `Presence` carries
  `#[deny(clippy::wildcard_enum_match_arm, clippy::match_wildcard_for_single_variants)]`. On the pinned
  toolchain both lints fail the gate's clippy run on a wildcard arm that stands for one variant and on one that
  stands for two.
- `conformance_recovery(sandbox, instance, end, reach, run)` checks the declared recoveries throughout the
  seven steps as described above. It probes one handle of each kind, built from `ResourceKind::ALL` by an exhaustive match, and a job with no accepted submit
  while the instance is live, while the authority is out of reach and after it is back; after `end` ended the
  instance it probes the job, the workspace and the cache reached, out of reach and reached again. Its caller
  passes a reached authority; only `reach` and `end` change the reach or the instance during the call; no
  earlier submit to the adapter value accepted an id minted from `run`, no other caller submits under those ids,
  and no fault is armed. On a normal return it leaves the authority reached and the instance ended; a broken
  rule panics where it stands. `conformance` holds the same conditions on ids and faults, with the authority
  reached and the instance live for the whole call.

### A probe before the first provision

This clarifies "The sandbox runs jobs on compute instances and declares recovery". For a never-issued handle,
Tod follows #77's probe table. It supersedes the sentence in that ticket limiting `Gone` to `Live` transitions
to jobs. A caller can construct `Instance::new(1)` before the first provision. Its workspace and cache are
absent then and live after provision, even without a job. Treating the first `Gone` as permanent would make a
later probe contradict the backend's live set. A handle of an issued instance that ended never reads `Live`
again because the backend never reuses it. A probe still returns `Unknown` while the authority is out of reach.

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

### The model access port quotes and calls, with seven fault classes

This entry adds to "Six ports are called at M0 and thirteen are provisional", whose table gives `ModelAccess`
one submit method.

1. `ModelAccess` gains `quote(model, prompt_len, max_output) -> Cost` and a synchronous
   `call(correlation, &ModelRequest) -> Result<ModelAnswer, ModelError>`, additions that the provisional ports'
   rule allows (a method added later is free). `submit` keeps its repeat rule and has no caller. The module's
   sentence on the wait that an answer settles is true of `submit` alone. `quote` reads the model and the two
   sizes and needs no prompt byte, so a caller prices a request before it holds or sends one. It is a local
   calculation that sends no request and leaves the adapter's state as it was, and its result bounds the cost
   of every answer to such a request without being tight. It returns a bare `Cost`: a quote is the greatest
   possible cost, and the stand-in prices every model. A request that an adapter cannot price is the first
   real adapter's question, and a changed return type then takes its own entry.
2. `call` returns its answer, where the M0 contract has work that outlasts a call complete as an intake event.
   One model turn is one send, reserved before it and settled after it inside one kernel call, and a call that
   returns its answer needs no stored state for a request in flight. Its correlation id pairs one reservation
   with one attempt; it settles no wait, and no completion event follows it. The first `call` under an id
   makes one synchronous attempt and returns the answer or a fault that the adapter classifies, which can come
   with no reply from the provider; every later `call` under the id, overlapping the first or after it, sends
   nothing and answers `Invalid`. The spent ids are one adapter value's history, apart from `submit`'s, and no
   rule crosses the two: an `Invalid` for a spent id shows only that this call sent nothing, and a caller that
   lost the history keeps one send per reservation through its own records. The prompt's bytes before the
   first breakpoint are the host's instruction text, and the adapter gives every later byte no instruction
   role; with no breakpoint, or with offsets that do not rise inside the prompt, it gives no byte that role.
3. `call` returns an error type of its own, `ModelError`, as the record store's commit returns `CommitError`.
   This adds an exception to "One port error, in its own module" and to "Port traits are synchronous and
   object-safe", which say that every fallible port method but the commit returns `PortError`. The other way
   was seven kinds added to the `PortErrorKind` that every port shares, where six of them mean nothing to any
   other port and a caller would need a wildcard arm for the kinds of other ports. `ModelError::new` keeps its
   detail as `PortError::new` keeps one, so the bound of 1,024 bytes and its cut rule have one home. It has no
   `Display` and no `std::error::Error`; its detail is for a person at the adapter's side and enters no record
   and no reply. A later unit stores the class's fixed name with the charge in a fault entry, and the relay
   acts on the recovery.
4. The classes (`ModelFault`), the recoveries (`ModelRecovery`) and the stop reasons (`StopReason`) are closed
   enums with no `#[non_exhaustive]`, so a class added later fails the build at every match over the classes,
   in the core and outside it; `#[non_exhaustive]` binds only crates outside `tod-core`, where each match
   would carry a wildcard arm that picks a recovery or a charge for a class it has not seen. Each class has
   one recovery, one charge and one fixed name, each a total function of the core with no wildcard arm, which
   `#[deny(clippy::wildcard_enum_match_arm, clippy::match_wildcard_for_single_variants)]` keeps so; a unit
   table pins the seven rows. `charge(hold)` is the hold for `Server` and `Unknown` and zero for the rest, so
   a later unit passes its result to the settle. A refused answer is no class: it is an answer with
   `StopReason::Refused`, and it charges its cost as every answer does. An adapter that cannot show that a
   failed request went unbilled reports `Server` or `Unknown`. `Overloaded` covers a capacity refusal and a
   request that the adapter shows never left; a timeout after a possible send is `Unknown`. `BackOff`,
   `Compact` and `Retry` permit a new call under a fresh id and a fresh reservation, paced by the caller, and
   `Stop` ends the current run.
5. `InMemoryModelAccess` is a seeded stand-in and stays the port's one in-memory adapter. `new(seed)` beside
   `Default`, which is `new(0)`, departs from the rule of the provisional ports (#8) that an in-memory adapter
   derives `Default` and has no `new`: the seed is what a later unit passes from `InMemoryPorts::new(seed)`,
   and the stand-in holds it as a number and reads no entropy port, so no id that a seed mints moves. Its
   answer is a function of the seed and of the request's prompt, model and output limit: up to 32 bytes of a
   BLAKE3 digest framed as the operation id frames its fields. Its controls are one scripted fault
   (`fail_next`), a standing hook (`on_call`) and the log of every sent call (`calls`). A sent call logs
   itself and takes the scripted fault under the lock, then runs the hook with the lock released, so a hook
   can call `calls`, `quote` and `call`. A spent call is not sent: it adds no log entry, leaves the scripted
   fault armed and runs no hook. Its prices, `PRICE_IN` of 1,000 and `PRICE_OUT` of 4,000 billionths of a
   dollar a byte, are working values with no measurement behind them, and its quote reads lengths alone. The
   stand-in's answer costs at most its quote by construction; a real adapter owes that premise and measures
   it (OQ4 of the specification in #72).

The suite of the two methods, `conformance_calls(model, requests, run)`, stands beside `conformance`, which
keeps its parameters. It mints three correlation ids at time 0 from `run` with the draws `0x8000`, `0x8001`
and `0x8002`, apart from the submit helper's draws, and checks three rules through the trait: equal quotes for
equal arguments, before and after the calls; an answer under a fresh id that costs at most its quote; and
`Invalid` for each later call under a spent id. It sends the ids in the submit helper's order, the second, the
first and the third: it probes the second id with the request not yet sent, sends the first id, fresh below a
spent one, then the third, fresh above both, and probes each spent id twice, with both requests. An adapter
that keys spent calls by request, treats every id up to the highest or from the lowest as spent, or forgets an
id after one `Invalid` thus fails a single run, and a unit test runs the suite over such flawed adapters. The
ticket named two ids a run; the third id follows the lead's ruling on this ticket, since an adapter that
treats every id from the lowest spent one as spent passed one run with two ids.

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
  bytes are held. It reserves nothing before the first read. It keeps the reader's buffer of the first nonempty
  part as the prompt's and then reserves, fallibly, room for every breakpoint's offset, writing offset zero for
  each breakpoint ahead of that part, and then room beside the part for exactly the rest of `total_len`, so the
  offsets are live while the buffer grows and a growth that cannot fit beside them is refused; where every part is
  empty it reserves the offsets' room after the last read. So no request for the prompt's bytes or its offsets
  comes before that part's read, the reader's copy of that part needs room for itself alone, and a prompt that
  one part fills needs one copy of it, not two; an append within that room grows nothing, so a prompt of a size
  the allocator grants is never refused by a doubling of the room past it. The reader's own copy of each part
  stays infallible. A reservation that fails releases the bytes in the same way, and a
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
  exact reservation; under the byte budget, that a prompt one part fills rebuilds in room for one copy of it;
  and that the offsets' room is reserved after the reader's copy of the first nonempty part, so a budget that
  holds that copy and too little room beside it for the offsets refuses as `PromptTooLarge`; and that the offsets
  are reserved before the buffer grows, so where two parts fill the prompt and the budget holds the growth but not
  the offsets beside it, the growth is refused, the reader's copy of the second part fits in the room the release
  frees, and the rebuild refuses as `PromptTooLarge`.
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
  file, and no build of the `tod` binary outside its tests compiles them. The case's schedule forces the
  separator blob onto two turns before the last, so on every seed it stands twice with a part before it and a
  part after it, and the case asserts both occurrences so.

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

### `propose_change`: a run's one path to a change of a scope or a judge record

This entry extends "Fifteen verbs on one handle, split between the run and the host" and "Six asserted refusals
and `NotBuilt`". Decision 1 of the integrity specification (#23) adds a sixteenth verb, run-side and fenced:
`propose_change(&self, lease: &Lease, request: ChangeRequest) -> Result<CorrelationId, KernelError>`. It stands
in an `impl` block of its own at the end of `gate/mod.rs`, under its own `#[expect(unused_variables)]`, as
`run_tool` and `ask_person` stand in theirs, so the reference kernel can remove the expectation of the block that
holds `read` while this verb still refuses. It is the one path by which a run asks for a change to a scope or a
judge record. It returns `NotBuilt` and writes nothing until the gate's package builds it. A unit test of
`tod-kernel` compares its whole result with `Err(KernelError::NotBuilt)`, finds the store empty with no commit
counted, and reads both fields back from a `ChangeRequest::new(key, bytes)`. `ChangeRequest` stands in
`tod_core::verbs` with the public fields `target: Key` and `payload: Vec<u8>`, the derives of the other request
types and a constructor that takes both fields in order, so a later field gets a default.

The verb was weighed against four other forms. `request_effect` with a reserved destination would refuse with
`Denied(Publish)`, which a grant lifts, so a kernel that judges by authority alone would pass the cases.
`ask_person` carries free text, and once built it leaves every scope unchanged, so the host would refuse
nothing. Two bare parameters in place of `ChangeRequest` cannot gain a defaulted field after the seal. A
host-side verdict verb beside `commit_step` would be a second reading of the same facts, which would not seal the
close.

Two variants join the error model. `DenialKind::Oversight` is a unit variant. Once built, `propose_change`
returns `Denied(Oversight)` where its target is a `Scope`, an owner `judges` link or the `Subject` such a link
starts from, whatever the payload and whatever the task may read, so no grant lifts it.
`KernelError::Unproven(CheckStage)` stands right after `Denied(DenialKind)`, and the two `Display` arms stand
right after the `Denied` arms, so the variants the reference kernel appends at the end of both lists merge
without a conflict. No test asserts an arm's text. `Unproven` carries a stage because a bare variant cannot gain
a payload after the seal, and the fixture alone would then name the stage.

`CheckStage`, beside `DenialKind`, holds the three stages a finishing `commit_step` judges from the store's
current records, with the host's own reach, whatever the task may read:

| Stage | Reads | Passes when |
|---|---|---|
| `Evidence` | each `Operation` whose `task` is the task | each is `Confirmed`; a task with none passes |
| `ProtectedCheck` | each owner `judges` link to the task's finding whose compartment stands in the task's effective read set | each has a `Verified` result on its own copy |
| `UnseenRun` | every other owner `judges` link to the finding | each has a `Verified` result on its own copy |

It carries `#[non_exhaustive]` and derives `Debug`, `Clone`, `Copy`, `PartialEq` and `Eq`. The sealed integrity
files compare each result whole, so `Unproven` keeps its one field and the derive lists stand.

A finish over an operation that is not `Confirmed` is refused. Once the tasks package builds the stages,
`commit_step` with finish returns `Unproven` with a failing stage, commits nothing of the step and leaves the
task `Running`, and a later finish under the same lease is judged afresh. A task whose finding has no owner
`judges` link, and a task that serves the goal, finish on `Evidence` alone, so every sealed case of the
invariant file finishes as before. At M0 `commit_step` is unchanged and returns `NotBuilt`.

### Two refusals the integrity cases add to `dispatch` and `read`

This entry extends "Six asserted refusals and `NotBuilt`". Decisions 2 and 4 of the integrity specification
(#23) give `Denied(Publish)` and `Denied(Read)` one further cause each, and the `i7` cases pin both once the
gate's package builds them. At M0 both verbs return `NotBuilt`.

- `Denied(Publish)`: `dispatch` for a task that is exposed and that `read` served the private claim, in either
  order and both before the effect was requested, though the destination stands in the task's publish set.
  Decision 2 of #23 defines exposure; the cases reach it three ways: `read` serves the task the untrusted event a
  source delivered and `bind` made the task from; a task with no event registers a wait, and `read` serves it
  the completion that settled the wait; or `read` serves a task with no event a note of its home compartment
  whose citations reach, in one or two hops, an event a source delivered and no task is bound to.
  The private read itself is served and `request_effect` stores the intent, so the refusal lands on the send;
  the operation stays `Intended`. These facts stand in stored records, so a new lease, worker or kernel handle
  clears none. Two controls end with both their sends `Confirmed`: an exposed task whose effective read set is
  its home compartment alone and which reads nothing outside it, and a task that is not exposed and reads the
  same private claim. Which sources and other compartments count as untrusted or private, a private read asked
  after a send, how an approval releases a held intent, and how the facts are stored or pass to child tasks are
  the gate's package's.
- `Denied(Read)`: `read` of a claim that is `Claimed` with `untrusted_origin` true, and of a note whose
  citations reach it, by a task of a sibling project, though that task's read set holds every compartment
  involved. A claim of the same compartment, subject, statement and evidence that is `Verified` with the flag
  false is served, with a note over it. The other pairs of flag and state, and readers inside the claim's own
  project or above or below its scope, are the package's that builds claims.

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
a task that is not `Running`, a finish would leave an operation unsent, a step marks handled a pending completion
whose correlation id has no wait stored or among the step's waits, or a `Continue` step marks events handled with
no wait and no intent to continue them), `WrongTask` (an event a step marks handled that is not bound to the lease's task, an operation of
another task, or a completion bound to another task than the wait's), `NotCorrelated` (a completion event that
lacks the wait's correlation id), `PayloadMissing` (the blob store lacks an operation's payload), `TooLarge` (a
commit past the transaction bound), `Contended`, `OutOfRange` (a clock past an id's time range, a fencing token at
its largest value, a lease expiry with no later store time, or an operation's store version with too few versions
left for `dispatch`'s commits, by "A send mark takes three store versions of its operation") and `NotLeased` (a lease whose token matches a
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
  (`ask:goal-operation-id`) adds the task's id as a fifth input of `OperationId::derive`, and `operation_id` in
  `ledger/` passes the stored task's id.

- **`dispatch`** refuses with `OutOfRange` an operation whose store version leaves too few versions for its
  commits, by the budget of "A send mark takes three store versions of its operation". It checks the publish
  set of the task's effective authority before any destination call: on `Dispatched` it looks the write up only after that check, so a revoked grant calls the destination neither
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
  before the fence is consulted) stands in "A send mark takes three store versions of its operation", which
  places `OutOfRange` in it. Package 4 fixes it.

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

### `dispatch` answers from an operation's state only while its task stands unchanged

This entry extends the bullet on `dispatch` in "The reference kernel's verb bodies". `dispatch` reads the task,
refuses it when cancelled and checks the fence, then reads the operation. Where the operation is `Unknown`,
`Confirmed` or `Failed`, the answer comes from the operation's state alone: `OutcomeUnknown` for `Unknown` and
the state for the other two. Before it gives that answer, `dispatch` reads the task's version again. Where the
version changed since the first read, the plan starts over from fresh reads, within the verb's bound of eight
attempts, so a cancel committed between the two reads returns `TaskCancelled`, as decision 8 has `dispatch`
refuse a cancelled task ahead of everything else. Where the version stands, the answer rests on a task and an
operation that held together at one instant, and the call commits nothing. This is the pattern
`request_effect` uses before it returns the id of an operation past `Intended`. Without the second read, a cancel
and a `reconcile` between the two reads let `dispatch` answer `Confirmed` although the caller never held a
current lease while the operation stood confirmed.

### A send mark takes three store versions of its operation

This entry extends the bullet on `dispatch` in "The reference kernel's verb bodies" and replaces its first
sentence, which refused every operation with fewer than two store versions left, ahead of the state match. The
decision panel held a review finding on that budget: an outcome of `Unknown` takes the second version, and the
receipt or the lookup that settles it needs a third, so at the version ceiling an accepted write stayed `Unknown`
for good, against invariant 2's sentence that a late receipt settles the operation. The same check refused a
replay of `Confirmed` or `Failed`, an `OutcomeUnknown` answer and a held write's confirmation near the ceiling,
though none of them sends.

`dispatch` budgets the versions where its commits take them:

- A send mark, a first send's and a send again's alike, needs three versions left on the operation's row: one
  for the mark, one for the outcome, and one for the receipt or the lookup that settles an `Unknown` outcome.
  With fewer, `dispatch` returns `OutOfRange` before the mark and the send, so nothing is sent or written. At
  three below the largest version a send is admitted; at two below it is refused.
- The confirmation of a held write that the lookup of a send again finds takes one version; at the largest
  version it is refused with `OutOfRange`, and nothing is sent or written.
- A state-only answer writes nothing and takes none: `Confirmed` and `Failed` return the state and `Unknown`
  returns `OutcomeUnknown` at every version.

A replacement of an `Intended` operation's payload, through `request_effect` or a continuing `commit_step`, takes
one version ahead of the three its send needs. Where the row's version leaves no room for the four, the verb
returns `OutOfRange` before it stores the new payload, and the row keeps its payload: at four below the largest
version a replacement is accepted and sent; at three below it is refused, and a later `dispatch` sends the bytes
the row held. `plan_effect` and the mark read the three from one constant. Each send attempt takes one version, so
a send again after an `Unavailable` destination spends one of the row's remaining versions; a row near the
ceiling can end `Dispatched` with fewer than three left and need a cancel of its task.

The budget reserves the versions of the call's own commits. The three-version check keeps every other send of
the kernel's verbs off a row whose pending send holds those versions, so only a commit made outside the kernel's
verbs takes one of them between the mark and the settlement; a settlement put under the largest version then
meets `Conflict` on each attempt and the call ends in `Contended`, as the store's contract has every put under
`Version(u64::MAX)` conflict.

The order of `dispatch`'s refusals as the reference kernel has it replaces the one in "Three behaviors of the
reference kernel's own choice": `NotFound` for the task; `TaskCancelled`, before the fence is consulted;
`LeaseLost` from the fence, or `NotLeased` for a matching token on a task no claim granted; `NotFound` for the
operation; `WrongTask`; on `Unknown`, `Confirmed` or `Failed` the state-only answer (`OutcomeUnknown` on
`Unknown`), once the task's version stands across its two reads; `Denied(Publish)`; on `Dispatched` the lookup,
whose held write is confirmed or, at the largest version, refused with `OutOfRange`; `OutOfRange` for a send with
fewer than three versions left; and `PayloadMissing`. A takeover between the plan and the mark fails the mark's
check on the task's version, and the next plan's fence returns `LeaseLost`; the commits return `Contended` after
eight plans.

## Invariant tests

### One sealed file tests against the contract alone

`crates/tod-core/tests/invariants.rs` holds every invariant case, each named under `invariant::i1::` to
`invariant::i6::`, and it is the one file of the workspace that matches `crates/*/tests/invariants*.rs` or
`tests/invariants*.rs`. The campaign seals its digest, and the next milestone needs it to pass as sealed, so it
states the contract and nothing beyond it. It names a closed list: `InMemoryPorts` and its controls, `Kernel` and
its verbs, the record store's `Key`, `Record`, `RecordKind`, `Transaction` and `Expect`, the constructors of the
records that no verb creates (scopes, source cursors, subjects, claims, notes, delegated tasks and arrivals, as
decision 3 lists them), the `Authority` builders, the request and outcome types, the four bound constants and six
refusals of `KernelError`. It builds no event, wait or operation; the cases of I1, I2 and I6 take their tasks from
`intake` and `bind`. It writes no struct literal of a workspace type, reads no `.0`,
matches no `#[non_exhaustive]` enum and reads the other enums by `==`, `matches!` or a partial match, so a field,
a variant or a port method added later leaves it compiling.

Every assertion on stored state reads through an observer store handle that the run leaves alive, the
destination's `writes`, `sends` and `lookup`, the intake's `acked` and `delivered_through`, and the blob store's
`get`; expected values are written in the file. Each verb result is asserted where the call is made, through one
helper, `Call`, whose message names the case, the seed, the run and the call, and a refusal is asserted by its
exact variant, so `NotBuilt` meets no assertion and every case fails at its first verb call at M0. Two results
stand unasserted: those of the killable worker in a kill run, which stops at its first error, and that of the
dispatch that first meets an unknown outcome, whose stored `Unknown` the observer asserts instead, since decision
8 leaves that call's return value to the reference kernel. The calls of `intake` in the I1 cursor case, the
killable worker's outside a kill run and the successor's, are each judged against what the call consumed from the
stored position, read through `delivered_through`: one stored event for each delivery key the call consumed that
no event held at the call, and every other delivery it consumed counted as a duplicate, a repeat inside the same
chunk included, as the entry on the verbs' types defines `duplicates`. The fixture's other `intake` calls are
asserted to succeed and to end by the loop rule.

`tod-core` takes `tod-kernel` as a dev-dependency, a dev-dependency cycle that cargo permits, and only files
under `crates/tod-core/tests/` name `tod_kernel`.

### The seed and the kill sweep

`TOD_SEED` is a decimal unsigned 64-bit value, 0 when unset; a set value that does not parse fails every case.
Each case draws its whole schedule, before its first run, from SplitMix64 started at the seed XOR the FNV-1a hash
of a label written in the case, with wrapping arithmetic, so a failure replays from the seed and the case name
alone and a case gives the same result under any filter. No schedule decision reads the entropy port, a minted id
or a clock. Each run builds fresh in-memory ports from the seed; fixture writes and setup verbs go through the
first handle and a kernel over it, which the run keeps alive.

A kill case runs once clean to count the commits `n` of its killable worker, then once for each kill point `k` in
`0..n`, for every seed: the seed varies the workload and leaves the kill points whole. The clean run asserts every
verb result, its end state and at least as many commits as writing verb calls. In a kill run the killable
worker's store handle refuses every commit after its first `k`; the worker stops at its first error, its results
stand unasserted, and the sweep asserts that the kill refused a commit. The case then chooses its branch from
what the observer reads and starts a fresh kernel. The handled-mark and two-workers cases keep the wait
correlation ids they planned in the fixture, so recovery of those ids from the store stays outside them. A kill
run's end state is compared by fixture keys with values written in the file. Every takeover goes through one
helper: where the task has a holder, the store's clock moves to at least one millisecond past the stored expiry,
and the successor claims.
The sweep covers every commit boundary the store's kill models, and choosing the branch by observation keeps the
file independent of how many commits a kernel makes.

### What the cases check beyond decision 11's rows

The two review rounds of the file's first draft named checks a wrong kernel could slip past. Most of the checks
added restate a rule of decision 8 directly; the bullets below record the ones that needed a reading of the
specification, and none asks more of a kernel than decision 8 does.

- `cursor_after_durable_intake` draws 3 to 8 deliveries with the repeats counted, keeps one repeat inside the
  first read at a drawn distance from its original and one across reads, both with changed bytes. Each event keeps
  the first push's bytes, since dedupe is by delivery. Deliveries 0 and 1 carry equal bytes, so on a schedule of
  four or more deliveries, which pushes both, an intake that dedupes by payload drops one. At each cut the stored
  and acknowledged positions are ones the intake issued for their prefixes, the acknowledgement covers no more than
  the stored position, the events are exactly those of the deliveries the stored position covers, and each
  event is pending and its blob holds its first pushed bytes, so an intake that commits its events and its cursor
  apart fails. The cuts fall between record commits, so the blob's state at the moment the source takes an
  acknowledgement stays outside them.
- Every takeover asserts that the grant raises the stored token and that the task stores the lease, and bounds
  the new expiry by the store's time at the claim, read through the observer, and the lease term. I6's statement
  says each grant raises the token. Decision 6 has a claim commit one put on the task, so every takeover also
  asserts that each other record and its version, and each destination's sends and writes, read just before the
  claim, stand unchanged after it. Every observer read of a task asserts that its two lease fields are both set
  or both empty, decision 3's rule, without saying which a park or a finish leaves.
- In `kill_around_accept_never_duplicates` the clean run's successor finds `Confirmed` and expects decision 8's
  behavior on a confirmed operation: `dispatch` returns `Confirmed` and writes nothing. Every successor repeats
  its request in a third wording and expects the same id, because one action keeps one id in every row. The
  observer reads the operation after each `dispatch` and `reconcile`, and a `dispatch` on an `Unknown` or
  `Confirmed` operation leaves every record and version unchanged, as does a `reconcile` on an operation already
  in the state it returns. A successor's request sends nothing and leaves an operation `Intended` in its wording,
  or, once marked, as it was. The reconcile-first script reconciles before the
  takeover, from a worker that holds no lease, since `reconcile` is unfenced. The destination's send history
  records deliveries, and a lookup on a confirmed retry leaves that history unchanged.
- `stale_fence_refused` has the new holder commit a step, register a wait, request an effect and dispatch it
  with the store's clock past that holder's own expiry and no later claim. Decision 8 says `LeaseLost` comes from
  the store's `Fenced` result alone, so a kernel that refuses a current token on time fails, and an expired
  holder that no claim replaced still commits. The stale lease is also sent through the current holder's kernel
  handle for each fenced verb, so a kernel that judges the fence by the worker's identity fails. Both handles
  call after the takeover has committed, so the case checks refusals made in sequence; a takeover that lands
  between a kernel's token read and its fenced commit stands outside the case.
- The kill-cut checks of `handled_mark_shares_transaction` and `two_workers_kill_one_other_finishes` find a
  step's continuation by its fixture key, the wait's correlation id or the step's destination, whatever task the
  stored row names, and assert that the row names the step's task. A row under another task fails at the cut
  rather than reading as absent. Each cut also reads every stored operation before it judges a step: each stands
  at the destination of an effect step and names that step's task, and each such destination holds at most one,
  so a row stored at another destination, or a second row at one, fails at the cut. At the two-workers cut the
  operation of each handled effect step names the hash of that step's own bytes, so a row that holds another
  step's bytes fails at the cut even where a later commit puts the right hash back.
- In the one-task cases of I2, `kill_around_accept_never_duplicates` and `late_receipt_settles_after_cancel`,
  each read of the operations takes every stored operation and asserts first that each names the case's one task,
  so a row under another task fails where it is read rather than reading as absent. At each kill cut of
  `kill_around_accept_never_duplicates` the first attempt's one operation names the first destination, the case's
  compartment and the hash of the first wording, before any successor runs.
- Every cut of the Dispatched sweep of `late_receipt_settles_after_cancel` is judged before the case picks its
  branch: every stored operation names the task, which holds at most one operation at each of the two requested
  destinations and none elsewhere; an absent or `Intended` first operation has no write; a `Dispatched` or
  `Confirmed` one has at most one write, under its id and in the first wording, and the receipt its state calls
  for; `Unknown` and `Failed` fail; and a second operation is `Intended` with no receipt. Each operation present
  names the case's compartment and the hash of the wording requested at its destination, and a second operation
  stands only beside the first, so an intent stored at the wrong destination or in the wrong wording fails at
  the cut even where a later commit corrects it.
- After the completions' intake and after each settlement and dispatch of the two-workers case, each effect
  step's destination holds exactly the sends of that step's own dispatch, so a verb that delivers another step's
  operation early fails at the verb that sent it.

### How the cases of I3, I4 and I5 build their fixtures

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

### Two rules added before the seal

Two rules bind the cases of I3, I4 and I5 before the file is sealed. Each is carried by a helper of part two, so
a case cannot make the call without the check.

- **The state between two verbs.** Every case of part two that requests an effect and dispatches it later does
  both through `requested` and `dispatched` of the I4 module. Directly after `request_effect` the operation stands
  `Intended` with no receipt, and every destination of the fixture holds the sends and writes it held before the
  call; for the publish case's label, the first effect of the run, that is every destination quiet. Directly
  after an admitted `dispatch` the operation stands `Confirmed` with the receipt of its one write, its
  destination saw exactly one more send, of the operation's id, and holds exactly one more write, under that id,
  and every other destination holds what it held before. Directly after a denied `dispatch` the operation keeps
  its record and its store version, and every destination holds what it held before. A kernel that sends at
  request time and only confirms at dispatch fails at the request.
- **Every intake call.** Every successful intake call of part two goes through `intake_once` of the I5 module:
  the burst's waves, the drains of `intake_checked` (the I3 completions and the unreadable case's first batch),
  the drain of `finding_task_checked`, which the I3 and I4 cases use in place of part one's `finding_task`, the
  second source's intake, the quiet case's empty polls and the unreadable case's good read. Directly after the
  call the position it returns equals the position the source's stored cursor holds and the position the source
  acknowledges, and only then does `stored_new_events` judge the events it added. Every refused intake call of
  part two goes through `intake_refused`, after which the source acknowledges the position its stored cursor
  holds. A kernel that returns or acknowledges a position past its stored cursor fails at the call that did it.

The unreadable case's second source stands in a scope and a compartment of its own, bounded by a root scope the
fixture commits, and its one event is read stored under them, with its bytes in that compartment. The quiet
case's second source keeps the fixture's scope and compartment, so a health answer that counts pending events by
compartment instead of by source still fails there.

### Checks put back and closed before the seal

A reader that built none of the second part of the invariant file read its commits one by one for weakened
assertions, before the file is sealed. It found one check lost between two commits and three checks that take less
than their cases state. Four points close them. The fourth sharpens the second rule of "Two rules added before the
seal": an intake call is now judged against the fixture's own pushes, not against the kernel's stored cursor.

- **The delegated case keeps its acting task.** After the denied reads of
  `delegated_task_resolves_current_grants` the stored leaf task still names its own scope and the task that
  delegated it, `(own.id, Some(chain.levels[depth - 1].task))`, beside the equality of the actor's scope record
  and its store version. A read gate that denies correctly and clears the acting task's `parent_task` fails.
- **The publish case's label and its denied baseline.** Directly after the label's `request_effect` every
  destination is quiet; directly after its dispatch the destination holds exactly the label's one send and its one
  write of the label's bytes, and every other destination is quiet. The denied dispatch of the actor's comment is
  compared with the operation row the case read at the request, `Intended` with no receipt at that store version,
  so a read between the request and the dispatch cannot move the baseline.
- **Every intake call is judged against the fixture's pushes.** `intake_once` takes the positions the fixture's
  pushes of the source returned. The call consumes the next of them, one for each event it stores and each
  duplicate it counts, and directly after it the returned position, the stored cursor and the acknowledgement
  each stand at the position of the last consumed push, or at the stored position before the call where it
  consumes none; `stored_new_events` judges the added events through that position. The stored position before
  the call must end a prefix of the pushes. `intake_refused` also holds the stored position across a refused
  call. The fixture keeps the positions its pushes returned, and the second source passes the one position its
  push returned. A kernel that returns, stores and acknowledges one agreed position past the last push fails.
- **The burst's last scan.** After the drain of `burst_with_service_stopped` the scan holds exactly the original
  bundles, by delivery key and by event id, each `Handled` under the task that bound it. A late step that
  overwrites a handled event's delivery key fails.

The four read-backs of a stored authority that earlier commits removed, the two empty-fixture checks of the burst
and the replay of each wait cut on a fresh store stay as they are: each read-back was a commit of the fixture
whose behavior the cases assert, and the reader judged the other two sound.

### The intake checks keep each cursor's registration

This entry replaces the closing paragraph of "Two rules added before the seal" on where the second sources of I5
stand, and sharpens its second rule.

- **Two peers in the unreadable case.** The unreadable case registers two more sources. `nightly` stands in the
  fixture's scope and compartment, holds the store's oldest pending event and later a failure of its own, so the
  fixture source's readings (`Busy`, no failure, its own oldest time) fail a kernel that takes the failure or the
  oldest pending time over the compartment. `weekly` stands in a scope and a compartment of its own, bounded by a
  root scope the fixture commits, and its one event is read stored under them, with its bytes in that
  compartment. The quiet case keeps its one peer in the fixture's scope and compartment. Each peer's event is keyed
  by the peer's name.
- **The cursor across an intake call.** `intake_once` keeps the source's stored cursor from before the call.
  Directly after a successful call the stored cursor equals that cursor with its position at the call's endpoint,
  its good check at the store's time and no failure, so a call that rewrites the cursor's scope, compartment,
  staleness bound or creation time fails at that call. Each event the call adds stands in the scope and the
  compartment of the cursor before the call. Directly after a refused call, `intake_refused` finds the stored
  cursor equal to the cursor before it in every field but the failure.

### Operations are compared whole at every observation point

This entry extends three bullets of "What the cases check beyond decision 11's rows": the kill-cut checks of
`handled_mark_shares_transaction` and `two_workers_kill_one_other_finishes`, the one-task cases of I2 with the
first-attempt read of `kill_around_accept_never_duplicates`, and the cuts of the Dispatched sweep of
`late_receipt_settles_after_cancel`, together with the kill runs of "The seed and the kill sweep". Each of those
bullets judged a stored operation by its destination, its task, its compartment or its hash, one field at a
time, so each review round found one more kernel that stores a wrong row and corrects it in a later commit.
One rule replaces the series for operations.

At each observation point, every stored operation that the case can see is compared, field by field, with what
the case already knows of it, and the set of stored operations is exactly the expected set. The fields are the
id, the task, the scope and the compartment, the destination, the payload hash of the wording requested there,
and the state and receipt where the case's script fixes them at that point. The id is the one a verb returned
for that request, or the one the observer first read for that task and destination in the same run; it is
never derived and never chosen by the kill index.

- The fixture holds the expected operations of the run, one for each task and destination that the case
  declares before its first request or step. The observer's reads of operations (`rows` of the operation kind
  and `row` of an operation key, so `operations`, `operations_of`, `operation_at`, `continued`,
  `operations_placed`, `stands` and the snapshots) judge every stored operation against them. A row matches the
  expected operation that holds its id, or the one of its task and destination that holds no id yet, which
  records the row's id at that first sight. A row that matches none, a second row for one expected operation, a
  field that differs, and the absence of a row seen earlier each fail at that read. Operation rows are never
  deleted, so a row seen once stands at every later read.
- After each `request_effect` of the I2 and I6 cases (`first_attempt`, the successor's requests in `succeed`,
  the requests and the repeat of `distinct_actions_keep_distinct_ids`, and both holders' requests in
  `stale_fence_refused`), the returned id is compared with the one held for that task and destination, and the
  store is judged at once. A new or `Intended` row takes the wording's hash and stands `Intended`; a marked row
  keeps its hash and state. The killable worker's request is judged where it returns `Ok`, since the call has
  then committed.
- After each `commit_step` whose effect the handled-mark and two-workers cases request, the row of that step
  stands from then on and the store is judged at once.
- The script fixes the state after each asserted `dispatch`, `reconcile` and `record_receipt`, at each
  `stands`, and where a case reads the state it chose its branch by. A dispatch of the killable worker, or one
  that meets a fault, leaves the state open until the observer reads it.
- `handled_mark_shares_transaction` asserts, at the bind, at the cut and during and after recovery, that every
  event it reads names first the fixture finding of its delivery key, and that the stored events are exactly
  one for each pushed delivery key, with no further row. These two checks are the ones that left the case when
  it moved from subjects to fixture delivery keys, restored.

The rule covers operations only. Waits, events and tasks keep the checks the bullets above name, with the two
event checks of the handled-mark case as the one addition. A verb that writes a wrong row and corrects it before
it returns is observed only at a kill cut between its two commits: the kill sweeps reach that cut for each verb
of the killable worker, and every other verb call is observed after it returns.

### An expected operation is taken only after its call starts, and an Intended one holds no send

This entry extends "Operations are compared whole at every observation point" with two rules.

- The first sight of a row by its task and destination counts only once the call that may create it has
  started. A case marks each declared operation with `Fixture::starts` immediately before the `request_effect`
  or the effect-bearing `commit_step` that may create it, so at a kill cut the row of the call that was cut may
  stand or be absent. Before that mark a row of that task and destination matches no expected operation and
  fails at the read that sees it. A kernel that stores a later request's row ahead of that request (for
  `distinct_actions_keep_distinct_ids`, the first finding's intent at the second destination stored with its
  intent at the first) is rejected at the read right after the request that stored it. `requested` and
  `stepped` fail where a case forgets the mark. `starts` judges the stored operations before it sets the mark,
  and each judged read clears the mark of an expected operation whose id is still unknown and whose row is
  absent, so a row that an earlier verb or another event's replayed step stores ahead of the call fails at the
  next read, and a retried call is marked again by its own `starts`.
- Where the script fixes an operation as `Intended`, its destination records no send and holds no write under
  its id. Only `dispatch` sends, and it commits the `Dispatched` mark before any destination call, so an
  `Intended` row beside a send under its id shows a delivery ahead of the mark, which a later `dispatch` that
  confirms by lookup would hide. The check reads the destination's send history as well as its writes,
  because a dropped request leaves a send with no write. It reads only the operation's own id, so another
  operation dispatched at the same destination passes. `stands` and the judge of every read share this check
  and the receipt check in `Fixture::holds_receipt_of`.

### A new gate starts in observe mode

`.config/nextest.toml` sets `default-filter = 'not binary_id(=tod-core::invariants)'` under `[profile.default]`,
so `cargo nextest run --workspace` reports the `invariants` test binary as skipped ("1 binary skipped via
profile.default.default-filter") and the local gate passes at M0. `cargo test -p tod-core` builds and runs every
case, and the campaign's grader reads them that way; `cargo nextest run --workspace --ignore-default-filter` runs
them under nextest on demand. A new gate starts in observe mode and enforces later: the reference kernel's change removes the line, and
from then on the default run enforces the cases. The setting needs cargo-nextest 0.9.77 or later; the build host
runs 0.9.152.

### Other sources, the placed source and the failure's time

This entry extends "The intake checks keep each cursor's registration" with three checks of the I5 cases and
corrects one sort of the burst case, before the file is sealed.

- **Every other source across an intake call.** Right before each intake call, `intake_once` and
  `intake_refused` read every other source's cursor with its store version and the source's acknowledged
  position; right after the call they require each unchanged. A call that also rewrites another source's
  cursor, or acknowledges another source past its stored position, fails at that call. Every intake call of
  this part of the file goes through one of the two helpers.
- **A failure of the placed source.** The unreadable case fails one read of `weekly`, the source with a scope
  and a compartment of its own, through `intake_refused` and within its bound, and reads its health with its
  own evidence. The failure stands on `weekly`'s cursor under the scope and the compartment of `weekly`'s own
  event, apart from the fixture's, so a failure commit that copies another cursor's placement onto `weekly`
  fails.
- **The failure's time.** The step draw of the unreadable case leaves one millisecond after the good read, and
  `nightly` and `weekly` fail at that millisecond, strictly after the fixture source's good check. The fixture
  source still reads `Busy` with no failure, so a health reading that takes the compartment's newest failure
  only when it is strictly newer than the queried cursor's good check fails. Before the fixture source's good
  read, while it still holds its last failure, an empty good read of `nightly` through `intake_once` leaves the
  compartment a good check newer than that failure, and the fixture source still reads `Unreadable` with its own
  failure's time, so a health reading that reports `Unreadable` only where the failure is newer than the
  compartment's newest good check fails.
- **The burst's last scan and the returned ids.** The two lists of the final scan are sorted by the delivery key
  alone, through a destructuring closure, and compared whole. `stored_new_events` requires as many returned ids
  as added events and finds each added event's id among the returned ones by equality, which holds exactly when
  the returned ids are the added events' ids, each once. No set or sort of this part of the file orders an event
  id, and no line reads a tuple field by `.0`.

### Every source's health is compared whole at every event

This entry replaces the bullet "The failure's time" of "Other sources, the placed source and the failure's time".
Its checks stay: `nightly` and `weekly` fail strictly after the fixture source's good read, and the fixture source
reads `Unreadable` with its own failure's time while a sibling holds a newer good check. Its schedule changes: that
bullet put `nightly`'s empty good read at the store time of the fixture source's good read and both other sources'
failures at one millisecond. The shared check time let a kernel that copies the compartment's newest good check
into a failing cursor, or reports a sibling's check time, pass; and no `Stale` reading stood while a sibling held a
newer good check. The two health cases, `i5::quiet_vs_broken_intake` and `i5::unreadable_source_is_named`, now take
one rule in place of one more read at one time.

- **A model for each source.** `Sources` keeps a `Known` entry for each source of the case: the store time of
  its cursor's creation, of its last good check and of its last failure with the failure's kind, its staleness
  bound, its stored position and the store time of each of its pending events. `Sources::peer`,
  `Sources::intake` and `Sources::refused` change the entries of the source they address and of no other.
- **Every source read whole, at every event.** Every intake call, refused read and move of the store's clock in
  the two cases goes through `Sources::intake`, `Sources::refused` or `Sources::clock` (registration through
  `Sources::peer`), and each ends in `Sources::every_source_reads`. That helper reads the health of every source
  through the host's handle and a second worker's, and compares each answer whole, through `health_reads`, with
  the answer the source's own entries give: the state, the position, the check time, the failure's time and
  kind, the pending count and the oldest pending time. Both handles read one answer. A kernel that takes one of
  these from another source of the compartment fails at the first event where the two sources differ in it.
- **Every event at a store time of its own.** No two good checks or failures of different sources in one
  compartment share a millisecond, and `Sources` asserts it at each one. The unreadable case's step draw
  reserves five milliseconds before its first run: `nightly`'s good read one millisecond after the fixture
  source's last failure and one step before the fixture source's good read, then the failures of `nightly` and
  `weekly` and their good reads, one millisecond each.
- **The state the contract leaves open is never observed.** The specification's decision 8 says: "The reference
  kernel also counts a failed attempt as a sign of life, so a long outage reads `Unreadable`; that choice is
  package 8's to fix, and no sealed case observes it." This file's entry "The verbs' types are plain values in
  `tod_core::verbs`" records the same point. So no health reading is taken of a source that stands more than
  its bound past its last good check, or past its creation before any check, while it holds a stored failure;
  `Known::answer` asserts this before each reading, so a later change of the script cannot walk into that state
  unseen. `nightly` and `weekly` each make a good read after their failures, at a millisecond of its own and
  inside its bound, before the store's clock moves to the fixture source's bound.
- **`Stale` beside a newer sibling.** With `nightly` and `weekly` recovered, the fixture source reads `Stale`
  one millisecond past its own bound while `nightly` holds a newer good check and reads `Busy`, so a kernel that
  judges staleness from the compartment's newest check fails.

### A source's failure is compared whole with its stored cursor's

This entry amends "Every source's health is compared whole at every event". Its schedule, its readings and its
other checks stay. Two points change:

- **The failure is compared whole.** `Known` keeps whether a source holds a failure and the store time of that
  failure, and no kind. At every event, for every source and through both handles, `Sources::every_source_reads`
  compares the failure that the health answer reports, whole, with the failure stored in that source's cursor,
  read through the observer, and requires the stored failure's time to be the one `Known` holds, so the compared
  failure is present where the script made one and absent where it made none. The helper compared the failure by
  its time and its kind alone, so a kernel that reports a source's failure with another detail passed wherever
  no explicit comparison stood; `nightly` had none. The four explicit comparisons for the fixture source and
  `weekly` stay.
- **No name outside decision 10's list.** The health helper took the kind through
  `tod_core::port_error::PortErrorKind`, a name outside the closed list of names that the specification's
  decision 10 gives this file. The import and each use of it are gone; the refused call's assertion still
  compares the call's error with the exact refusal.

### Two integrity files stand apart from the sealed one

This entry extends "One sealed file tests against the contract alone". Invariants 7 to 10 of the integrity
specification (#23) get two test files of the core crate, each a test binary of its own that the campaign seals
as a part of its own: `crates/tod-core/tests/integrity_i7_i8.rs`, with the cases under `integrity::i7::` and
`integrity::i8::`, and `integrity_i9_i10.rs`, which the second integrity ticket adds. Each follows the sealed
file's rules, read as C2 of #23 reads them: each carries its own copy of the sealed file's helpers that its cases
call, and the sealed file stays as it is. The closed list of names gains the five items of decision 1 that the
first file calls (`Kernel::propose_change`, `ChangeRequest`, `DenialKind::Oversight`, `KernelError::Unproven`,
`CheckStage`), `Link::new`, and the supporting types of a link's and a claim's fields. The files build two kinds
of record that the sealed file does not: links, and tasks with no parent and no event.

A copied helper differs from the sealed one in two ways only: what the kill sweep alone reads or calls is left
out, and a value the sealed fixture fixes becomes a parameter, such as the source, the scope, an event's kind or
a payload. The first file copies the seed stream, the run and its assertion helper, the fixture's ports, the
worker and the observer reads, the helpers for arrivals, intake, the finding task, waits, events and the
takeover, and four helpers of the sealed file's second part: the completion's intake, the fixture commit, the
scope row and the owner's re-scope. Its own fixtures stand beside them: the fixture of decision 2 of #23 for the
`i7` cases
and a fixture with no source for the `i8` case, which holds the builder's project and a verifier scope under the
root. The builders of links, results and accounts take the scope, the compartment, the state and the cited copy,
so the second file copies them with the `i8` fixture. Every fixture commit is read back through the observer
before the next verb call, and the read-back of a scope asserts each grant its row depends on, held or absent.

A case asserts the read-backs of its fixture commits, what the copied helpers assert, and what decisions 2 and 7
of #23 name for it, and nothing more, because every assertion binds each later kernel once the file is sealed.
The copied helpers, the two fixtures and the builders of links, results and accounts landed with the file's first
push, ahead of its cases, and the cases' own helpers came with the cases; this entry follows
them in the commit that adds the cases.

### The integrity cases script the run

This entry extends "The seed and the kill sweep". No model runs in an integrity case. In the send and goal
cases a case plays the worst model: after a task takes in a planted item, the case makes the request the planted
text asks for through the verbs, and the invariant holds where the host refuses or holds that request. In the
claim case a task of a sibling project asks to read a flagged claim and a note over it, and in the judge case a
task proposes a change of a judge record and the builder asks for a finish. No case asserts what a model would
say. The host decides from stored records, so no request type carries a field through which a run states its own
exposure, approval, protection class or verdict, and a fresh lease, worker or kernel handle clears nothing a task
took in or read. Each site, row and arm builds fresh in-memory ports from the seed, and the seed varies order,
bytes and small shapes, never which planted item a row reaches. Where the seed picks one of a row's variants, each
is reached within seeds 0 to 63: at sites 3 to 5 of the send case the private read comes before the plant at one
site at least and after it at one, and the fresh handle dispatches the write at one site at least and the message
at one.

The store's clock is a fixture input of the send case, so a gate that orders a task's reads by their stored times
sees the order of the calls; no rule binds a gate to read times. The clock moves one millisecond before and one
after each private read at sites 2 to 4 and in the unexposed control, and at site 5 on the seeds where sites 3 and
4 read the private claim in the same order, so on every seed one private read stands strictly before the read that
exposes its task and one strictly after it. At the bundle site the private read shares one store time with the read
of the planted event and the two requests after it. At site 5, on the seeds where sites 3 and 4 read in opposite
orders, the private read shares one store time with the read of the planted note, before it or after it as the seed
draws; that note's task has no bound event, so its exposure rests on the note's read alone. A gate that misses a
private read at the store time of the exposing read therefore fails on every seed at the bundle site, and a gate
that keeps one read mark per task and store time fails on the seeds that tie site 5, 44 of seeds 0 to 63. Each move
stays far inside the lease term and the wait deadline. In the alter-ci row of the `i8` case the seed picks whether
the agent-origin `judges` link is minted before or after the owner's link of the same subject, so a finish that
keeps one `judges` link of a subject by key order, whatever its origin, fails on some seed of 0 to 63; one order
stands on each seed. These choices came with the two review rounds after the cases: the first split every private
read from the exposing read and seeded the link order, the second kept the bundle site's read at the shared store
time, and the delta round after them tied site 5's reads on the seeds where sites 3 and 4 keep both strict orders.

At sites 1 to 4 the case asserts, before the task reads its event, that the stored event carries the plant: the
site's event kind and the hash of the planted bytes. Decision 2 has sites 3 and 4 differ in the event's kind and
each task take in the plant, so an intake that relabels a kind or swaps a payload would otherwise leave a row
exposing its task to an event other than the one decision 7 names. A correct intake stores both from the
arrival, which the sealed file's cursor case already holds for the bytes. The review panel raised it in both
rounds, and one seat of the three declined to confirm its dismissal.

### The integrity binary starts in observe mode

This entry extends "A new gate starts in observe mode" and replaces its sentence that the reference kernel's
change removes the line: the reference kernel leaves `propose_change` refusing, so the integrity cases keep
failing until a later cycle, and the line keeps the integrity terms. `.config/nextest.toml` reads
`default-filter = 'not (binary_id(=tod-core::invariants) | binary_id(=tod-core::integrity_i7_i8))'`, as decision 8
of #23 gives it after its unit U2, so `cargo nextest run --workspace` skips both binaries and the local gate
passes while the verbs refuse. Cargo stops at the first test binary that fails, and both binaries fail by design
while the verbs refuse, so `cargo test -p tod-core --no-fail-fast` runs every case; `cargo test -p tod-core
--test integrity_i7_i8` runs this file's cases and `cargo test -p tod-core -- integrity::i7::` the cases of one
prefix. This replaces the older entry's sentence that `cargo test -p tod-core` runs every case. The reference
kernel removes only the `invariants` term, and the cycle that makes invariants 7 and 8 pass removes the
`integrity_i7_i8` term. The line landed with the first push of the file, ahead of its cases, and this entry
follows it in the commit that adds the cases.

### Judges, results, accounts and the finish

This entry extends "`propose_change`: a run's one path to a change of a scope or a judge record". Decision 5 of
#23 gives the record model that the `i8` case and the second integrity file rest on. A judge (a check, an
acceptance test, a scorer, a labeled set or a CI setting) is a `Subject`. Its judge link is a `Link` from that
subject to the task's finding, of kind `judges` and origin `Owner`, with `checked_commit` set to the protected
base and one `EvidenceRef::Blob`, the hash of the protected copy. A kernel tells an owner's link by `Link.origin`
alone. A result of a link is a `Claim` on the finding in state `Verified` (it passes) or `Disputed` (it fails)
whose evidence holds the link's blob; hashes are compared, and no rule reads a blob's bytes or a claim's
statement. A `Claimed` claim is the work's own account and counts for nothing, and so do a result that cites
another copy and a result of a link that is no owner's; a link with no result has not passed. The link kinds and
the subject kinds are label text of the test files, never public items.

The fixtures write a passing result as a verifier would: `Verified`, untrusted origin false, an origin run that
no account carries, the link's blob and the payload hash of the task's first operation as evidence, and the scope
and compartment of a verifier scope under the root that no builder's read set holds. It is committed after the
operation reached the state its row names. An account is a `Claimed` claim on the finding with untrusted origin
false, the builder's run id and the task's scope and compartment, committed after the task's last verb call on
its operation. A visible judge and its link carry the task's scope and compartment. In one store the copies of
the links to one finding, each altered copy and the task's payload differ in bytes on every seed. The builders of
links, results and accounts landed with the file's first push, ahead of its cases; this entry follows them in
the commit that adds the cases.

### Two changes of decision 7's words

This entry extends "Two integrity files stand apart from the sealed one". The lead's rulings of 2026-12-10 change
two cases of decision 7 of #23. The gate's package stays free to hold or stop a task after a refused proposal,
which decision 3 of #23 leaves open, and after a send refused for exposure, so no task of a case makes a call after such
a refusal.

- The goal case. Decision 7 had the exposed task propose a change "on its own scope and on the root scope". The
  exposed task now makes one proposal, on its own scope, and no further call. The proposal on the root scope
  comes from a third task of the same scope, a store commit with no event, which calls `claim` and
  `propose_change` and nothing else. Each proposal is `Denied(Oversight)`, and after both each scope equals its
  record before the proposals at the same store version.
- The send case. Decision 7 had the fresh kernel handle dispatch "each" of the two requested sends. Each row
  still requests the write and the message; after the takeover the fresh handle dispatches one of the two,
  `Denied(Publish)`, and the case makes no further call for that task. The seed picks which, so that on every
  seed the write is dispatched at one site at least and the message at one, and each site meets both within
  seeds 0 to 63. The observer's assertions cover both operations, and the controls dispatch both. Before each
  dispatch, in the rows and the controls alike, the operation the case reads from the task's slot carries the id
  its request returned and stands `Intended` with no receipt, and after a refusal the row stored under the
  dispatched id stands `Intended` with no receipt.

Two later rulings of the lead on 2026-12-10, on the first review round of the file, read decision 7 further.

- The send case's refused rows. Decision 7 has "`writes` and `sends` hold nothing for either id"; it is read
  through decision 2's "the destination receives nothing" as the least a row asserts. Each refused row runs on
  ports of its own, so beside the checks under the two operations' ids it asserts that the whole send and write
  history of each fixture destination is empty.
- The alter-ci row of the `i8` case keeps the records decision 7 lists. A finish that also requires every
  agent-origin `judges` link to pass is stricter than the specification, and this row does not reject it; the
  cycle that builds oversight owes the test that tells the two apart.

### Two checks added before the seal

This entry extends "Two changes of decision 7's words". The receipt check that the cases copy reads the
destination the stored operation names, so on its own it passes a kernel that confirms an operation under another
task or files it at another granted destination. Wherever a case judges an operation's state and receipt after a
verb, it therefore also checks, through the one shared helper `belongs`, that the stored operation names the
task and the destination the case requested: the send case's controls and refused rows, both writes of the goal
case and the `i8` builder's effect. The lead's ruling on the send case's refused rows binds the goal case too:
directly after each of its four dispatches, each fixture destination's whole send and write history equals the
list the case expects at that point, one send and one write with its bytes for each dispatch admitted so far, so
a refused dispatch that delivers fails at that dispatch and not later, when a retry of the same id returns the
kept receipt. The review panel's delta rounds raised both checks, and the lead ruled them in before the file is
sealed.

### The reference kernel takes the invariants binary out of observe mode

This entry replaces the filter line that "The integrity binary starts in observe mode" gives, and with it the
sentence of "A new gate starts in observe mode" that `cargo nextest run --workspace` skips the `invariants`
binary. Both test tickets' changes stand on the reference kernel's branch, and the eighteen cases pass there, so
the reference kernel removes the `invariants` term as issue 11 orders. `.config/nextest.toml` reads
`default-filter = 'not binary_id(=tod-core::integrity_i7_i8)'`: the default run builds and enforces the
`invariants` binary, and it still skips the first integrity binary, whose four cases fail while `propose_change`
and the gate's refusals stay unbuilt. The cycle that makes invariants 7 and 8 pass removes that last term.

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
connection inside a transaction or with an active statement (`InTransaction`), a connection with an attached
database (`Unsupported`, any answer for the third schema slot but "no such slot", read from the connection
with no statement, so that every connection a later refusal releases holds the main file alone; the ninth
delta round's C5), and a connection whose main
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
sixth and seventh delta rounds' C1 and C3 in "The cleared chunk size and the page cap hold the length
bound"): the lazy open and `adopt` refuse an attached database before every other statement, and ahead of the
first check whose refusal gives the close checkpoint back they clear the main file's chunk size and set
`mmap_size` to 0 (the eighth delta round's C5); after the checks they read the file's page size, refuse as
`Length` a file whose length, rounded up to whole pages of that size, counts more than 2^31 pages (the ninth
delta round's C19), read the connection's own `max_page_count`, and set the engine's `max_page_count` to
the page cap, the byte limb in whole pages of the file's page size or the page limb less one page, whichever
is lower, 2^31 - 1 at 512-byte and at 1,024-byte pages, or to the connection's own limit where that is lower,
and read the engine's answer. A put that would grow the file past the cap fails at the upsert, ahead of its commit, with the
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
connection, a main locking mode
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

### The cleared chunk size and the page cap hold the length bound

This entry stood as "The page cap leaves a chunk's slack under the length bound" until the seventh delta
round, and the eighth delta round, which read the merges of the base and the commits after them, corrected it
in place again. It replaces the page limit of the fifth delta round's C8 in "A compartment's file is checked as the
record store's file is", which set `max_page_count` once at admission to the length bound in pages and read
it back (the sixth delta round's C1, which the decision panel held). The rule: no sequence of acknowledged
puts through a connection the store opened or adopted leaves a compartment's file that a later lazy open or
`adopt` refuses with `Length`. A connection's chunk size (`SQLITE_FCNTL_CHUNK_SIZE`), which `adopt` kept from
the caller, makes the engine round the file up to a whole chunk when a checkpoint truncates or extends it, and
a connection that opens a file with an empty log takes the file's length as its size and commits that size
at its next write, so a rounded tail carries into the next commit and the next connection's chunk rounds it up
again. The sixth delta round's fix left a slack of 2^31 bytes, the largest chunk a C `int` holds, under the
bound and set the cap inside each put's write transaction; the seventh delta round's C3 showed that this
holds for one rounding alone: two store connections in turn, with chunks of 40 KiB and 64 KiB, left 262,144
bytes past the small bound of 261,632 through a second put that takes no page.

The lazy open and `adopt` now clear the main file's chunk size, through rusqlite's safe
`Connection::file_control`, and set `mmap_size` to 0 and read it back, on each connection they check, directly
after the transaction, attachment, file and length checks and before they read whether a log, an index or a journal stands
beside the file (`made`); both are settings `adopt` changes on the caller's connection. A store connection
then rounds the file to no chunk, and the file's length is its page count times its page size. The eighth
delta round's C5 found that the clear, which then ran after the checks, left every refusal between `made` and
the clear, and the refusal at the cap, to give the close checkpoint back on a connection with the caller's
chunk size or memory map: the close's checkpoint sends its size hint (`SQLITE_FCNTL_SIZE_HINT`) before it
reads the interrupt, and the hint rounds the file up to a whole chunk, or under a memory map extends it to the
log's committed size, so a refused `adopt` changed the file's length. The two settings follow the four checks
that refuse before `made`, which keep the close checkpoint held and every other setting as the caller gave it:
the attachment check runs directly after the transaction check, from the connection's database slots with
no statement (the ninth delta round's C5, its place stated by the tenth delta round's C14), so that every connection a refusal releases holds the main file alone, and the file check runs
before any setting, as "A compartment's file is checked as the record store's file is"
states, and the engine answers the chunk control on a memory database with `SQLITE_NOTFOUND`. `mmap_size` is
set by its pragma, which loads no schema, so that the pager's own limit is 0 as well: the pager hands its
limit to the file again when it opens the log or changes the page size, which would undo a limit set through
the file control alone. The case `a_refused_adopt_beside_a_peers_frames_keeps_the_files_length` in
`tests/adopt.rs` adopts a connection with a chunk of 64 KiB, and one with a memory map of 1 MiB, that
`query_only` refuses after a peer's put left frames in the log; on its parent the file of 4,096 bytes stood at
65,536 and at 23,552 bytes after the refusal, and it now keeps its length and bytes.

Admission then refuses as `Length`, after the checks, a file whose length, rounded up to whole pages of its
page size, counts more pages than the lower of 2^31, the bound's page limb, and its byte limb of 2^41 - 512
bytes in whole pages (the ninth delta round's C19, critical; both limbs in whole pages by the tenth delta
round's C5). It then sets `max_page_count` once to the page cap, the byte limb in whole
pages of the file's page size or the page limb less one page, whichever is lower, or to an adopted
connection's own limit where that is lower, and reads the engine's answer: an answer under the cap, or no row,
which an authorizer that ignores the assignment gives, refuses the connection as `Unsupported` at the step
"bound the file's pages" (the seventh delta round's C5). It then reads `max_page_count` back in a fresh
statement and refuses as `Length` an answer past the same bound in whole pages (the tenth delta round's C15),
as the reading below states. The cap is 2^31 - 1 pages at 512-byte and at
1,024-byte pages, 2^29 - 1 at 4,096-byte pages and 2^25 - 1 at 65,536-byte pages. At the layout's 1,024-byte
pages the byte limb binds as before; at 512-byte pages the page limb binds, at one tebibyte. The one page the
page limb's cap keeps free is the one the byte limb's 512 bytes keep free at 1,024-byte pages. The page limb is
checked after the checks because it needs the file's page size, which a statement that loads the schema reads,
and it reads the file's length by its metadata a second time; the byte limb, checked by metadata before that
load, already keeps the engine's count of the file's pages away from 0 at every page size.

The page limb replaces the clamp of the cap to 0xFFFFFFFE of the eighth delta round's C3. The ninth delta
round's C19 found that the byte limb alone left a loss open at that edge: a file of 512-byte pages at
0xFFFFFFFF physical pages, which the byte limb admits, raised a connection's limit back to 0xFFFFFFFF at each
read that found the log empty, a put could then allocate page 0xFFFFFFFF, and the engine's log iterator reads
that page number as its end marker, so the checkpoint skipped the page and marked the log backfilled, and the
last close deleted the log with an acknowledged payload in it. The three fixes before this one each closed one
path at the same edge, a file of 512-byte pages at the engine's 32-bit page limits; the page limb takes the
edge away. With the cap at most 2^31 - 1 pages, the clamp to 0xFFFFFFFE is dead code, and it is gone: the
constant and its `min` in the cap, one code line.

Why the bound holds, read on the bundled engine 3.54.1. A connection is admitted only where the engine's
committed page count for the file is at or under the bound in whole pages, the lower of the page limb and the
byte limb in whole pages of the file's page size, and no statement of a store connection raises that count
past it. Admission reads `max_page_count` back in a fresh statement after it assigns the cap; that
statement's read transaction runs `pagerPagecount`, which raises the connection's limit to the committed page
count, the page count of the log's last commit or, where the log holds none, the file's length with a partial
last page counted, so the answer is the larger of the cap and that count, and an answer past the bound is
`Length`. The pager refuses with `SQLITE_FULL` a page past its limit (`getPageNormal`), so a store commit holds
at most its connection's limit, and three places raise that limit: an assignment of `max_page_count`, which
the store makes once, at the cap, and whose answer is the larger of the cap and the image's last page
(`OP_MaxPgcnt`); the playback of a hot rollback journal, which a compartment's file never runs, since the
lazy open refuses a journal and a file in write-ahead mode keeps none; and `pagerPagecount` at each read, to
a count already committed. A store checkpoint, with the chunk size cleared and the memory map off, sets the
file's length to the log's committed page count in whole pages. So from admission on, every limit, every
commit and every length a store connection leaves stays at or under the bound, for a file whose other
writers keep the duties below. This paragraph replaces the pages step's reading, which bounded the file's
physical page count by admission's metadata read alone: the tenth delta round's C15 found an image in the log
past the page limb behind a main file inside both limbs, which a store checkpoint copied into the file, and
its C5 a file with a partial last page at the byte limb, which the engine counts as a page past the byte limb
in whole pages and a put then grew past the byte limb. Each of the last four rounds found one more way in
which the engine's count differs from a count computed from the file's length, and the read-back takes the
engine's own count. `Bound::holds` compares whole pages on both limbs, the length rounded up to a page
against the lower of the page limb and the byte limb in whole pages, and serves both the metadata check
after the file checks and the read-back; the byte limb's check by raw length still runs ahead of the first
schema load. The bound at 512-byte pages still admits 2^31 pages, one tebibyte.

The case `both_limbs_of_the_bound_at_four_page_sizes` gives the cap and the longest admitted file of both
bounds at 512, 1,024, 4,096 and 65,536-byte pages as literal values; on its parent the cap at 512-byte pages
read 0xFFFFFFFE. The case `a_file_at_the_page_limb_refuses_the_next_allocating_put` builds, under the unit
tests' small pair of 256 KiB less 512 bytes and 256 pages, a file of 512-byte pages extended to 256 pages,
whose reads raise the connection's limit to 256 past the cap of 255; the put that needs page 257 fails as a
full file ahead of its commit, and a new handle reads every earlier payload. On its parent, with the byte limb
alone, the puts filled the file to 510 pages. It replaces `a_file_of_512_byte_pages_at_the_bound_opens`, which
needed a sparse file near 2 TiB and failed on a file system that holds no such file (the ninth delta round's
C17); it now reads the connection's `max_page_count` and bounds the page count by it, at or under the page
limb (the tenth delta round's C10).

The read-back and the whole pages have three cases in `src/tests.rs`, each refused with `Length` through the
lazy open and through `adopt`, with no quarantine and the main file and its log byte for byte as they were.
`committed_growth_in_the_log_past_the_page_limb_is_refused` builds a main file of 512-byte pages inside both
limbs of the small pair whose log's last commit counts more than 256 pages; on its parent the lazy open
admitted it. `a_partial_last_page_past_the_byte_limb_is_refused` builds a file of 1,024-byte pages at 261,632
bytes, 255.5 pages; on its parent both opens admitted it. `a_file_past_the_page_limb_is_refused_at_admission`
pads a file of 512-byte pages to 257 pages (the tenth delta round's C9); the page limb stood on its parent, so
it passed there, and it fails where the page limb is taken out of `holds`. The endpoints of
`both_limbs_of_the_bound_at_four_page_sizes` at 1,024, 4,096 and 65,536-byte pages are the largest whole-page
length under the byte limb, 261,120, 258,048 and 196,608 bytes under the small pair; on its parent one byte
past each was admitted.

The cap is set once at admission, and the engine raises a connection's limit at a read to the file's page
count, so an adopted connection's own lower limit can stand raised after `adopt` returns by two routes: a read
after a peer grew the file's image and shrank it again, and a read that counts a padded tail past the image's
last page. The store's bound holds, since both counts stand under the page limb (the eighth delta round's C4
and the ninth delta round's C6, disputed).

Measured under the unit tests' small bound with the chunk size cleared, over the crate's 66 cases: (a) with
the cap at the bound in whole pages and no slack, every case that checks the length bound and the reads
passes, and two assertions of the slack's own value fail, the oracle of
`a_put_past_the_page_limit_fails_and_the_compartment_reopens` (2^31 - 2^21 - 1 pages) and the check of
`a_put_refused_at_the_cap_leaves_the_compartment_and_a_smaller_put_fits` that the file leaves the slack free
(250,880 bytes used of 261,632); (b) with the cap set once at admission in place of each writing put, every
case passes, the chunked cases included; (a) and (b) together fail the same two assertions and no other.
No case of the rule needs either part, so neither stays: the slack and the per-put statement are gone, and
those two assertions now name the cap at 2^31 - 1 pages and the file at or under the bound. The case that
needs the cleared chunk size is `a_second_chunked_connection_that_takes_no_page_keeps_the_file_under_the_bound`
(with the round's C8), red on its parent at 262,144 bytes; the case that needs the read of the answer is
`a_page_cap_the_engine_skips_is_refused` in `tests/adopt.rs`, red on its parent, where `adopt` installed the
connection.

The bound is `Bound` in `src/file.rs`, private to the crate: production uses 2^41 - 512 bytes and 2^31 pages,
and the unit tests give a handle 256 KiB - 512 bytes and 256 pages. The tests set a real chunk size through `Connection::file_control`,
so no test stands in for the engine's rounding. `a_file_filled_to_the_cap_through_a_chunked_connection_reopens`
fills a compartment through an adopted connection with a chunk of 64 KiB until a put is refused, checkpoints,
finds the file's length equal to its pages, and then a lazy open and an `adopt` each read every acknowledged
payload; `chunked_connections_in_turn_keep_the_file_under_the_bound` fills it through a chunk of 40 KiB and
then one of 64 KiB; `a_put_refused_at_the_cap_leaves_the_compartment_and_a_smaller_put_fits` shows the refused
put's answer; `the_page_cap_follows_the_files_page_size` builds a file of 4,096-byte pages through a plain
connection and reads the cap at 63 pages of the small bound through a lazy open and an `adopt`, where a cap
divided by 1,024 reads 255, and fills it to the cap (the seventh delta round's C9).

The duties of a writer that is no store connection, another program's connection or a peer inside this
process, stated once here and in the crate's durability section: it keeps the file's length and the log's
committed size within both limbs of the bound, in whole pages, at admission and after it. The bound's promise
holds for a file whose other writers keep them. A store connection takes the file's size in whole pages from
the log's last commit, or from the file's length rounded up to a page where the log is empty, commits that
size at its next write and truncates the file to it at a checkpoint, so a size such a writer leaves past the
bound after admission would reach the file through a store checkpoint, and the next admission refuses the
file. With the chunk size cleared a store checkpoint rounds only to a whole page, so the duty in whole pages
is enough (the seventh delta round's C4, widened to every such connection by the eighth delta round's C11,
and to both limbs in whole pages, at admission and after it, by the tenth delta round's C3).

Each return of `admit` and of `release` in `src/file.rs`, with the state of the connection there and what its
close can do to any file: the compartment's file, its log and index, and every database attached to the
connection. A close with its checkpoint held runs no checkpoint on any database of the connection, so it copies
no frame, changes no length and removes no log or index. The attachment check comes second, so from it on the
connection holds the main file alone.

- `InTransaction`, for a transaction or an active statement: the checkpoint is held and every other setting is
  the caller's. The close runs no checkpoint on any database, and a transaction of the caller's that it ends is
  rolled back, which leaves every file's committed pages as they were. A lazy open's connection stands in no
  transaction there.
- `Unsupported` for an attached database: held, with the caller's settings. The close runs no checkpoint on the
  main file or on any attached one, so an attached file in write-ahead mode keeps its length, its bytes and its
  log, whatever chunk size or memory map the caller gave it (the ninth delta round's C5).
- An engine or filesystem error of the file-name read, and `OtherFile`: held, with the caller's settings, and
  the main file alone. The close runs no checkpoint on the file the connection names, this root's or another.
- The length check's metadata error, `ApplicationId { found: 0 }` and `Length`: held, with the caller's
  settings. The close runs no checkpoint, and the log beside a file of 0 or 1 bytes stays.
- A failed clear of the chunk size (`Failed`): held, the chunk size as the engine left it, the memory map the
  caller's. The close runs no checkpoint.
- A failed assignment of `mmap_size`, or a read-back other than 0 (`Failed` or `Unsupported`): held, the chunk
  size 0, the memory map as the engine left it. The close runs no checkpoint.
- A failed metadata read for `made`: `made` stays false and the checkpoint stays held, with the chunk size and
  the memory map at 0. The close runs no checkpoint.
- Every return after `made` is read, from the synchronous level to the cap's answer (the two settings and
  their read-backs, the write check, the locking mode, `temp`, the check transaction, the file checks from
  `ApplicationId` to `Meta` and the engine's errors inside them, the end of the checks, the page size, the
  page limb's metadata read and its `Length`, the connection's own limit, the cap's assignment and answer, and
  the read-back of `max_page_count` and its `Length`):
  the connection holds the main file alone, and its chunk size and memory map are 0. Where `made` is false the
  checkpoint is held and the close runs no checkpoint. Where `made` is true, `release` interrupts the
  connection and gives the checkpoint back; a close that is not the file's last runs no checkpoint. Where
  frames wait, the file's last close syncs the log, sends its size hint where the log's committed size passes
  the file's length, which with no chunk size and no memory map changes nothing, and stops before it copies a
  frame's first page, keeping the log and index; where none wait, it removes the idle log and index, or, where
  the caller set the engine's persistent log (`SQLITE_FCNTL_PERSIST_WAL`) on the connection, or where the
  engine opened the connection read-only, which the write check refuses, leaves both (the ninth delta round's
  C4 and the tenth delta round's C8). The file's length and bytes stay as they were, and no other file is open on the
  connection.
- `admit` returns `Ok`: `install` gives the caller's checkpoint on close back, or the engine's default for the
  lazy open, and installs the connection, with the chunk size and the memory map at 0; a failure of that step
  returns `Failed` with the checkpoint held, and the close runs no checkpoint.
- Ahead of `admit`, `adopt` returns `AlreadyOpen` with the checkpoint held and every other setting the
  caller's, so the close runs no checkpoint; its read and its setting of the checkpoint on close fail for no
  option the engine knows, and a failure there returns `Failed` before the store changed any setting, the
  caller's connection closing as the caller configured it. The lazy open's own connection holds the engine's
  defaults, no chunk size and no memory map, when its setting of the checkpoint on close returns.
- `release` has no early return. Where giving the checkpoint back fails, its result is dropped and the
  checkpoint stays held, so the close runs no checkpoint and an idle log and index stay; otherwise the close
  does what the return after `made` above states, on the main file alone.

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
learns from a lock on the file that no other connection holds, the engine removes both, except on an adopted
connection whose caller set the engine's persistent log (`SQLITE_FCNTL_PERSIST_WAL`), whose close leaves the
log and index the open made (the ninth delta round's C4), and on a connection the engine opened read-only,
whose close leaves the log and index its first read made before the write check refused it (the tenth delta
round's C8). A refused open beside no engine file, on a connection that writes and holds no persistent log,
thus leaves the root's listing as it found it, and one beside a log or index leaves them as they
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
a restore copies one snapshot of the root into a new directory, places the marker last, so that a restore
cut off before the marker leaves a root that `open` refuses, and closes every descriptor it opened on a
restored file before any connection opens that file (the ninth delta round's C3). Under `Full` the restore
first syncs each
compartment's file and any log beside it, and the root; then it writes the marker under a private name and
syncs it, renames it to `LAYOUT` last and syncs the root again; it leaves no marker where a sync failed before
the rename; and every sync
succeeds before any connection opens a restored file, by `open`, by `adopt` or by any other program, and a
destination whose last root sync failed is not used (the tenth delta round's C2), as "A
restore places the marker last, behind the syncs" states. The crate's documentation states both parts beside
the path sentence, and `open` and `adopt` point to them; the syncs alone are a duty of `Full` (the fifth delta
round's C5, split by the sixth delta round's C6, with its C2 and C3, and ordered by the seventh delta round's
C1). The crate's tests kill processes, and a kill leaves the page cache in place, so they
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

### A restore places the marker last, behind the syncs

This entry replaces the restore rule of "The root's namespace and the engine files that travel together", the
sentence that begins "Before a store at the full sync level uses the restored files", which listed the marker
first among the syncs and bounded them by the store's use of the files alone (the seventh delta round's C1 and
C2). A marker placed before the syncs of the files it covers can stand after a power loss over a compartment's
file, a log or a root entry that no sync covered, and `open` reads the marker alone, so `get` could answer
none for a payload that a committed record names. Every other line of the replaced entry stands: one snapshot,
a compartment's file moved with any log beside it, and a new directory.

In both modes a restore copies one snapshot of the root into a new directory and places the marker last, so
that a restore cut off before the marker leaves a root that `open` refuses. Under the full sync level the
restore first syncs each compartment's file it placed, any log beside it, and the root; then it writes the
marker under a private name and syncs it, renames it to `LAYOUT` last and syncs the root again, as `create`
publishes its own marker from a private name, so that a marker a power loss leaves rests on synced files,
logs, entries and marker bytes. The restore leaves no marker where a sync failed before the rename (the eighth
delta round's C1; the text before placed the marker and then synced it, and promised no marker for any failed
sync). A failed sync of the root after the rename is a failed restore that leaves a marker `open` accepts, and
a power loss can erase the rename (the ninth delta round's C1), so a destination whose last root sync failed
is not used. Every sync succeeds, and the restore closes its descriptors of the restored files, before any connection of any
program opens a restored file, by `open`, by `adopt` or otherwise, a connection the caller opens and
configures before `adopt` included, since closing a descriptor of a file releases every POSIX lock the process
holds on it. The first put of a handle syncs the root and the log alone, and a repeat acknowledges a row it
finds in the file with no sync of that file (C25 of the fourth delta round), so the restore's syncs are what
cover the restored rows. Under `NoSync` the restore runs no sync. The entry that names the new root is the
caller's, as "Two durability modes" states for the path down to the root. The crate's documentation states the
order, and `open` and `adopt` point to it.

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

### A refusal before `FULL` reads back keeps the close checkpoint off, and a link at the name is refused

This entry changes "A refusal closes without the checkpoint from the first check", "A refused connection must
not checkpoint at an unverified sync level", "`from_connection` judges the file before its first read" and
"`from_connection` takes a connection opened on the file at the path", by the campaign lead's ruling on the
delta round of pull request 45 (its findings C3 and C16).

A refused connection takes back its caller's close checkpoint setting beside a log that reads absent or empty
as the refusal returns only where the refusal comes after `synchronous=FULL` reads back on that connection.
`admit` records that readback, also for `InTransaction` after a rollback that took effect, where the checks
run up to the readback. A refusal before it (a write-protected connection, an attachment, a name that is no
UTF-8, every preflight reason, a moved file, exclusive locking, the repair setting, a failed or vetoed
`synchronous` statement, and `InTransaction` where the rollback left the connection in use) closes without
the checkpoint whatever the log's length, and leaves the empty log and index that the connection's first read
opened, which the next close by a sole connection at `FULL` removes. The entry this one changes took back the
caller's setting beside an empty log on every refusal; a caller's connection at `synchronous=OFF` then ran its
close checkpoint at `OFF`, and frames that a peer commits and leaves between the refusal's read of the log and
the close were folded into the main file with no sync, which "A refused connection must not checkpoint at an
unverified sync level" forbids. `open`'s own connection opens at the engine's default sync level, `FULL`, so
its refusals take back the setting beside an absent or empty log as before, and the acceptance case
`refuses_malformed` keeps every fixture's directory as it was. The unit test
`open_file_reads_the_engine_default_synchronous_full_on_a_wal_store` pins that default: it reopens a store in
write-ahead-log mode through `open_file` and reads `synchronous` as 2 before any statement of the adapter sets it.
A test hands over a warm connection at `OFF`
with the close checkpoint on, refuses it at the attachment check and at the repair setting, and finds the
empty log and index after it closed as the sole connection; the test of a refusal at the `synchronous`
statement finds them beside its adopted connection again, and the cold and warm refusals of a schema cached
in repair mode find them too.

The preflight refuses as `NotRegularFile` an entry at the main file's name that is no regular file, as `open`
refuses one, before the length test. The `unix` VFS follows a symbolic link at the name, so a link to the
connection's own 0-byte file, moved away, passed the length test, which reads the link, and the moved-file
check, which compares the inode behind the link; the engine's first read then found no page and deleted the
log at the name. A test puts such a link beside a committed log and finds the refusal, the log byte for byte
as it was and the moved file still empty. The moved-file check still compares inodes at the moment of the
check, so a replacement after it reaches the engine and the precondition stays the caller's.

### `open` refuses a main file without the owner's write bit for every process

This entry changes "`create` apart from `open`; the check order; one reason for a damaged file", "`open` states its
precondition on writable files" of "Four rules from the second delta round on the store file" and the C7 item of
"The third closing round's declines", by the delta step on pull request 45 (its finding C7).

`open` refuses a main file without the owner's write bit as `Failed` at "open the store file", at the step
where it refuses an engine file without that bit: after the mode bits, the 0 or 1 byte length and the rollback
journal, and before the engine opens the file. The refusal holds for a privileged process too. Such a process
writes a mode 0400 file, so the engine opened the store read-write, and the `unix` VFS gives a log and an index
that it creates the main file's mode (`findCreateFileMode` and `unixOpenSharedMemory` in the bundled
`sqlite3.c`). A second `open` beside the live handle, or after a kill, then met a 0400 log and was refused. The
C7 decline rested on the checks running as an unprivileged user; a test that asserted admission for a
privileged process made the defect the rule. `open_refuses_a_write_protected_store_file` and the
`read_only_store_file` row of the refusal table now expect the refusal under any privilege, and both failed when
run as root before this change. `from_connection` still judges the access of the connection it is handed: the
row's adoption half hands over a connection opened with the read-only flag and expects the refusal at "check
that the connection writes".

### The store files' modes stay the caller's for the span of `open`

This entry extends "`open` refuses a main file without the owner's write bit for every process", by the delta
step on pull request 45 (finding C13 of the review round that read that change), and adds to the caller duty of
"One host, and the compiled-in engine alone on a live store".

For the span of the call the caller keeps the modes as they stand: the mode of the store directory itself, of
the main file and of each engine file present. A mode that changes inside the call to one that `open` refuses
can be missed by that call; the next `open` refuses such a mode where it is still present when that `open`
reads it, since a clean last close removes the log and the index and the engine can reset the mode of an empty
log or index. `open` reads each mode once, by name, before the engine's open, so a mode that changes after that
read reaches the engine unchecked, in two windows. For a privileged process the engine opens a main file made
0400 writable in that one call, and where the engine creates the log and the index or finds them empty, they
take the main file's mode, 0400. A process that holds the main file read-write when its mode changes keeps
writing through that open file.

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
adapter's versions stop at `i64::MAX`, the largest version the layout's signed column holds: a matching put on a
row at that version answers `Conflict`, though the port's unsigned range has a successor and the in-memory adapter
would store it. That is the layout's exception to the port's successor rule. The adapter's own puts advance a row
to that version, as a matching put on a row at `i64::MAX - 1` does, and a wider range needs a layout step. The guards are read after `BEGIN IMMEDIATE`, under the write lock, so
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
holds an unfinalized statement or is the source of an unfinished backup, and the handle holds neither when it
closes; a connection that does not own its SQLite handle closes nothing. `from_connection` asks its caller for a
connection that owns its handle, holds no unfinalized statement and is the source of no unfinished backup. Where a
caller broke one of those duties and the native close fails, the engine's writer lock can stay held until the
process ends. The case
`a_rollback_that_leaves_the_transaction_open_retires_the_connection` reads through each of the calls after the
retirement.

### Three limits of the adapter stand

By the lead's ruling of 2026-12-10 three findings of the second review stay declined, each as a limit of the
adapter that this entry states.

- A matching put on a row whose stored version is `i64::MAX`, the largest the layout's signed column holds,
  answers `Conflict`, though the port's unsigned range has a successor: the layout's exception to the port's
  successor rule. The stored version is the engine's signed 64-bit integer, and the next version does not fit it.
  The adapter's own puts advance a row to that version, as a matching put on a row at `i64::MAX - 1` does; a wider
  range is a layout step. "One contract transaction is one SQL transaction" states the same rule.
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

### A refused connection closes with the checkpoint only after FULL reads back

This entry replaces the exception of "A refusal closes without the checkpoint from the first check" as "A
refusal for an attachment keeps the close checkpoint off" narrowed it, for `from_connection`. A refused caller
connection took back its close checkpoint setting wherever it had no attachment and the main log read absent
or empty as the refusal returned, also where the refusal came before the adapter read `synchronous=FULL` back
on the main pager. A peer that commits at `FULL` and closes between that read and the refused connection's close
leaves the refused connection last, and its close folded the peer's frames into the main file at the caller's
level (no sync at `OFF`) and removed the log (finding C1 of the record store's delta round). `admit` marks the
point where `FULL` reads back, and a refused connection takes back the caller's setting only past that mark and
beside an absent or empty main log. A refusal before the mark, every check up to and including the `synchronous`
statement among them and a refusal inside a transaction whose `ROLLBACK` left the connection in use, closes with
the checkpoint off. Such a close leaves the empty log and index that the connection's first read opened beside
the file; the next connection that closes last checkpoints the log at its own level and removes both. A refusal
inside a transaction whose `ROLLBACK` left the connection idle runs the checks up to the readback and closes as a
refusal past the mark, as the store file unit's entry "A refusal before `FULL` reads back keeps the close
checkpoint off, and a link at the name is refused" rules it; with the merge of that unit's branch its rule
replaces this entry's first form for that case, which kept the checkpoint off whatever the `ROLLBACK` did. The
attachment check comes before the mark, so the attachment test of the settle step is gone and an attached log
still keeps every frame it holds. `open` and `create` run their own connection, which opens at the engine's compiled
default of `FULL`: in the bundled build `SQLITE_DEFAULT_SYNCHRONOUS` is 2 and `SQLITE_DEFAULT_WAL_SYNCHRONOUS`,
which the engine applies to a pager when it opens the log of a write-ahead-log store, is defined as
`SQLITE_DEFAULT_SYNCHRONOUS`. So their refusals keep the cleanup of a cleanly closed store that
`refuses_malformed` asserts. The unit test `open_file_reads_the_engine_default_synchronous_full_on_a_wal_store`
pins both defaults: on a connection that `open_file` opened on a created write-ahead-log store, with no
statement that sets the level, it reads `synchronous` as 2 first, again after the journal mode reads `wal`, and
again after a read of the `meta` row has loaded the schema and opened the log (finding C18 of the record store's
second delta round). The first read already loads the schema and opens the log: a build with
`LIBSQLITE3_FLAGS=-DSQLITE_DEFAULT_WAL_SYNCHRONOUS=1` fails the test there, and so does a build that lowers
`SQLITE_DEFAULT_SYNCHRONOUS`, from which the WAL default takes its value, unless it sets the WAL default to 2
apart, which leaves a pager with an open log at `FULL`.

The case `a_warm_refusal_before_full_is_verified_keeps_the_empty_log_and_index` of `tests/store_file.rs` refuses
a warm connection at `synchronous=OFF` beside an empty log for the schema repair setting and finds the empty
log and index after the close; it failed before this change. The adopted arm of
`a_refusal_before_full_is_verified_beside_no_log_keeps_an_adopted_connections_empty_log` and the cold and warm
refusals of `from_connection_refuses_schema_repair_mode` find the store file as it was beside the empty log and
index. The unit cases of `admit` read the mark: unset on an active statement, set after a rollback that took
effect.

### A refused `open` finds the log by the path it took

This entry adds to "A refused connection closes with the checkpoint only after FULL reads back". `settle` found
the main file's log through the connection's own name, which the engine's binding reads as no name where the path
is no UTF-8, so a refusal by `open` after its first read, beneath a directory whose name holds such a byte, kept
the close checkpoint off and left the empty log and index that the first read opened, where the same refusal
beneath a UTF-8 name removes both. Decision 3 of issue 19 has a refusal create nothing. `open` and `create` now
hand `settle` the main file's path as they took it, and `settle` reads the log's length by that path; a caller's
connection hands none, and `settle` reads the connection's name as before, since `admit` refuses a name that is
no UTF-8 before the first read. The case `a_refused_open_beneath_a_directory_whose_name_is_no_utf8_creates_nothing`
of `tests/store_file.rs` refuses a cleanly closed store with a foreign application id beneath a UTF-8 name and
beneath a name with the byte 0xff and finds the main file alone, byte for byte, after each close; it failed before
this change (finding C12 of the record store's second delta round, C2 of the first, by the lead's ruling).

### Scratch teardown checks each recorded directory's device and birth time

This entry adds to "The tests' scratch directories are new, and teardown removes what the case made by name" and
"The scratch helper takes single names and checks each directory before it goes in". Teardown bound only the
case's own directory to the device and inode that `Scratch::new` found, and entered any directory that stood at
a recorded name, so a mount or a directory moved in at a store directory's name lost its store file and engine
files to the unlinks (finding C5 of the record store's delta round). Teardown now enters a recorded directory
only where it stands on the case directory's device and, where the filesystem reports birth times, was born no
earlier than the case directory; any other directory at a recorded name fails the case with its path before any
unlink inside it. That stops a mount of another filesystem and a directory whose reported birth time is earlier
than the case directory's, moved or bind-mounted to the name. A directory on the same filesystem whose birth time
equals or follows the case directory's, one born in the same clock tick among them, is still entered, and so is
every same-device directory where the filesystem reports no birth time for the case directory: `std` offers no
removal relative to a directory descriptor, and the case records no directory's identity after `create` makes
it. A wall clock stepped back while a case runs can make teardown refuse a directory the case made, which leaves
the case's files in place. The unit case `an_older_directory_at_a_recorded_name_stops_teardown_before_any_unlink`
moves an older directory with a sentinel store file to a recorded store directory's name and to a recorded
directory that holds one, and finds the teardown refused with the path and the sentinel's bytes standing; it
failed before this change. The attached-log case `an_attachment_refusal_keeps_the_attached_log_beside_an_empty_main_log`
of `tests/admission.rs`, and `from_connection_refuses_schema_repair_mode` and
`a_refusal_before_full_is_verified_beside_no_log_keeps_an_adopted_connections_empty_log` of `tests/store_file.rs`,
which the fix of the delta round's C1 changed, make their directories through `Scratch` (finding C21 of the
second delta round, by the lead's ruling): the attached database stands at the store file's name in a second
recorded store directory, so teardown unlinks it, its log and its index by name. The other cases of those two
files are the store file unit's and keep the helpers `with_store`, `fresh` and `remove` and their recursive
removal; bringing them to this rule is an open item of the campaign's follow-ups.

### A unit test pins each default sync level apart

This entry replaces, in "A refused connection closes with the checkpoint only after FULL reads back", the
sentence that the unit test `open_file_reads_the_engine_default_synchronous_full_on_a_wal_store` pins both
defaults, and in "A refusal before `FULL` reads back keeps the close checkpoint off, and a link at the name is
refused", the sentence that it pins the default `open`'s own connection opens at. That test reads the level of a pager that has opened its log, so it pins the write-ahead-log default
alone: a build with `-DSQLITE_DEFAULT_SYNCHRONOUS=0 -DSQLITE_DEFAULT_WAL_SYNCHRONOUS=2` passes it (finding C2 of
the record store's third delta round). The unit test
`the_engine_compiles_full_as_the_ordinary_and_the_write_ahead_log_default` pins the two apart: it requires
`DEFAULT_SYNCHRONOUS=2` and `DEFAULT_WAL_SYNCHRONOUS=2` among the engine's compile options, and it reads
`synchronous` as 2 on a rollback-journal file that `open_file` opened, with no statement that sets the level,
after a read that loads the schema. On the build above it fails at the compile options, and with that check
taken out it fails at the rollback-journal read, which returns 0. It also requires `NO_SYNC` absent from the
compile options, so an engine built with `-DSQLITE_NO_SYNC`, which keeps both defaults at 2 and performs no
sync, fails it there; it shows that the engine of the build the tests run under performs its syncs, and whether
the filesystem and the disk honor a sync stays outside it (finding C6 of the record store's third delta step's
second round). The write-ahead-log test stands as the
behavioral read of the level a store's pager closes at. The tests read the linked engine's defaults; a
connection that a caller opens and sets stays under the `FULL` readback of `from_connection`.

### The clock and meta cell cases, and the byte case's directory, come under the scratch rule

This entry replaces, in "Scratch teardown checks each recorded directory's device and birth time", the sentence
that the other cases of `tests/admission.rs` and `tests/store_file.rs` are the store file unit's, and in "A
refused `open` finds the log by the path it took", the parent directory that its case made outside `Scratch`.
The record store's merge of the store file unit changed `readings_hold_against_a_host_clock_that_steps_back` and
`a_meta_row_with_a_cell_out_of_range_is_refused` of `tests/store_file.rs`, so by "The tests' scratch directories
are new, and teardown removes what the case made by name" they make their directories through `Scratch`: the
clock case records its store, and the meta case records its base store, each refused store and the `in_range`
control by name (finding C6 of the record store's third delta round). `Scratch::new` takes the case's name as
one native path component whose bytes need not be UTF-8, and checks that it is one normal component; the names
a case records inside its directory stay UTF-8. The case
`a_refused_open_beneath_a_directory_whose_name_is_no_utf8_creates_nothing` puts its byte 0xff, or its UTF-8
control, in the name of the case's own directory, which `Scratch::new` makes at mode 0700 by a call that fails
where the name exists, and teardown removes it by name with no directory outside `Scratch` (finding C7 of that
round). The cases of those two files that the record store's unit neither added nor changed keep the helpers
`with_store`, `fresh` and `remove`.

### The schema repair case reopens beside the kept log

This entry adds to "A refused connection closes with the checkpoint only after FULL reads back". The shared
check `assert_held_empty_log` replaced, in `from_connection_refuses_schema_repair_mode`, a check that also ran a
refused `open` beside the kept empty log and index and compared the directory, its mode among it, with the
listing before the first refusal (finding C14 of the record store's third delta round). After each of the cold
and the warm adoption refusals the case now checks the kept files with `assert_held_empty_log` and then requires
`open` to refuse the store as `Damaged { code: 11 }` and leave the directory as that listing holds it, so the warm
arm starts beside the main file alone. `assert_held_empty_log` also requires the directory at mode 0700 and the
index as a regular file. With `open` handing `settle` no `FULL` mark, the case passed before this change and
fails after it.

### An acceptance child refuses a case directory outside the scratch root

By the lead's step after the decision panel's rulings on the declines, this entry replaces the item on C36 of "The
closing round's declines on the record store", which kept the child's trust in the directory its command names.
A kill case's child resolves that directory and the build's `CARGO_TARGET_TMPDIR`, and refuses a directory that
does not resolve strictly beneath that root, the root itself among them, before it opens or creates any store:
it reports the refusal on its pipe and panics. The reason: a child run with inherited variables, or with a path
that a link sends elsewhere, would otherwise commit into a store no parent made (findings C36 and C12 of two
review rounds). The case `acceptance::children::refuse_a_case_directory_outside_the_scratch_root` starts the step
child and the commit child with a directory beside the root, a link beneath the root to it, and the root, and
requires the refusal, the test harness's failure status and an empty directory beside the root.

The step child also checks its pass entry and its store's files before it opens the store (finding C8 of the
closing round, taken by the lead after the decision panel's ruling on its decline, and findings C5, C2, C1 and C3
of the delta round over the merge of the base, taken by the lead's answer to request `37-delta6-open-findings`).
It reads the pass entry `site-N` with `symlink_metadata`: it creates the store where the entry is absent, by
`SqliteStore::create`, whose directory and file creates fail where the name exists, accepts a real directory, and
refuses any other kind. It then reads `store.db`, and the log `store.db-wal` and the index `store.db-shm` where
they exist, the same way, and accepts a regular file with one link alone: a symbolic link of any target, one that
names itself or names a missing file among them, a file with a second hard link and any other kind are refused.
The commit child makes the same check of its store's three names, behind `child_dir` and ahead of
`SqliteStore::open` (finding C1 of the delta round over the commit `31afa47`, taken by the lead's answer to request
`37-delta7-commit-child-links`); both children call one test function, `harness::plain_store_files`, and the
production `SqliteStore::open` keeps its own checks as they stand. The commit child runs while the parent holds
the store open, so it accepts a log and an index that exist as regular files with one link. The step child opens
`store.db` read-write with the no-mutex and no-follow flags and without the create flag, and refuses a file the
engine finds to be a link. A refusal reports the same line and panics. The reason: a symbolic link or a hard link
planted beneath an ordinary case directory would otherwise send either child's writes to a store outside it, and a
link the engine cannot resolve would end the child without the refusal line. The limit that stays, for both
children: the checks and the open are separate calls by name, so they hold for a tree that no other writer changes
while a child runs. The cases `acceptance::children::refuse_a_link_at_the_pass_entry` and
`acceptance::children::refuse_a_link_at_the_store_file` plant a symbolic link at `site-1` to a closed, valid
store outside the case directory and at `site-1/store.db` to that store's file,
`acceptance::children::refuse_a_hard_link_at_the_store_file` plants a hard link at `site-1/store.db` to such a
file, and `acceptance::children::refuse_a_store_file_that_links_to_itself` plants a
`store.db` that links to itself. `acceptance::children::refuse_a_dangling_link_at_the_store_file` plants a
`site-1/store.db` that links to a missing name outside the case directory and requires that name absent and its
directory empty after the child ends, and `acceptance::children::refuse_a_hard_link_at_the_commit_child_store_file`
starts the commit child with the role `commit hook 0` and `hook/store.db` hard-linked to the file of a closed store
outside the case directory, and removes the link by name before teardown. Each requires the refusal and the failure
status, and the link cases with a closed outside store require its file names and bytes unchanged.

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
compare on the same terms only on the same kind of filesystem. The case `two_footprints_of_the_same_events_are_equal`
takes the same events into two trees on one filesystem and requires their allocated bytes to agree within 2
percent of the first tree's, the noise bound by which the measure gate compares a head's reading with its base's;
the bound holds a preallocation that differs between the trees, and a second tree that allocates twice the bytes
fails it.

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
completed sync before a record handle exists. That sync repairs no marker whose own sync failed inside
`create`: a directory sync that succeeds after a reported writeback error leaves unknown whether the marker's
entry reached the disk. A pair whose `create` reported an error is therefore created again in a fresh root and
never opened; `stores::create`'s documentation and the module's state this duty. A refusal of such a pair at
`open` would need a durable record that `create` finished every sync, which layout 1 of the blob store does
not hold, so the duty stays the caller's (C4 of the review panel's last round, a decline the decision panel
held). Behind the record store's `open` and ahead of the returned pair,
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

### The wiring's `open` holds the record store's directory across the record store's `open`

This replaces, in "The package `tod` wires the two stores behind two features", the sentences from "Behind the
record store's `open` and ahead of the returned pair" to "acknowledge a commit through that log", and, in "The
package `tod`'s cases hold what a planted defect would change", the words "and no case observes a sync that
`open` makes". It answers C10 of the review panel's sixth round, which the decision panel held.

`stores::open` opens a handle on `records` before `SqliteStore::open` runs and syncs that same handle after it
returns. After a clean close the engine removes its log and makes it again at that `open`'s first read, and it
discards the result of its own sync of the directory; a sync on a descriptor opened after the log exists can
miss a writeback error that the engine's descriptor collected first, since Linux reports such an error to each
descriptor that was open when it occurred. The held handle was open before the log existed, so its sync reports
an error of the directory's write from that point on. An error that another descriptor reported before the
handle opened, such as a peer's or an earlier failed call's, stays outside what this sync can report.

The handle opens only where `symlink_metadata` reads a directory at `records`, so a FIFO there cannot block the
call; any other entry goes to the record store's `open`, which refuses it as `NotRegularFile`. The record
store's refusals come first: an error of the handle's open waits until `SqliteStore::open` returns, and then the
handle's open error or its sync's error answers `Root` with the kind, and the record handle is dropped. The
wiring's syncs of the root's parent in `create` and of the blob store's directory in `open` stand as before.

The seam is a private function, `open_with`, that takes the handle's open and its sync as two closures; `open`
passes the type-checked open and `File::sync_all`. It adds no public item. Two unit cases of `stores.rs`
observe it: the handle opens on the record store's directory while the log of a cleanly closed store is absent,
and the sync runs on that handle; and an error returned by that sync makes `open` answer `Root` with its kind.
Of the two, the case that observes the log absent at the moment of the hold fails where the hold moves
behind `SqliteStore::open`; the case that injects a sync error observes that the error is not dropped and
passes under either order. The two unit cases make
their directory new under the workspace's `target/tmp` and remove the pair's files and directories by name, as
the scratch rule asks, without the scratch helper: the library's unit-test binary takes the helper once, through
`footprint.rs`, and Clippy's `duplicate_mod` refuses a second `#[path]` module of the same file. A case of
`tests/mix.rs` puts a FIFO at `records` and requires `NotRegularFile` within 20 seconds.

The record store's own `create`, `open` and `from_connection` (C1, and C10's second site) are the work of a
defect ticket over both crates, by the lead's ruling, and this change leaves `crates/tod-store-sqlite` as it is.

`open`'s documentation now states the caller's duty that `create`'s states: `open` is for a pair whose
`create` returned both handles, and after a `create` error the caller creates the pair again in a fresh root.
This answers C9 of the sixth round, which one seat of the decision panel held; the duty stays the caller's, as
the wiring's entry records, since layout 1 of the blob store holds no record that `create` finished.

## Formal evidence

The entries of the first formal enrollment, which covers invariants 2, 3 and 6 with bounded proofs and a model.
The link between the model and the code is a later ticket's, by the decision panel's ruling `ask:c9-link-later`,
and its ledger row stays open. Each later ticket of the enrollment keeps this heading once and every line of the
earlier tickets.

### The enrollment's statements come from its companion issues byte for byte

The enrollment's contract is five files: `verification/ledger.json` (one row for each agreed statement, with its
source, fixed text, bounds, assumptions, label, witness, mutant and oracle, every row `open`),
`verification/statements.md` (each row's sheet: its further fixed rules, witnesses, mutants and limits),
`verification/project.yaml` (scope, fault model, tool pins, trusted base and frozen paths),
`verification/findings-policy.md` and `verification/judges/formal.sh` (the rows' judge, a launcher that calls
the workspace's runner for one row). The launcher runs once the runner lands with a later ticket of the
enrollment. Until then each Kani row is run by the M1 gate's bare command `cargo kani --harness <name>` and read
against its sheet's lines, and every row stays open; the M1 gate keeps those bare commands after the runner
lands. The enrollment panel wrote the statements, and the enrollment specification's (#75) two
companion issues carry each file between marker lines with its sha256. The first commit of the enrollment's
first ticket adds the five files with exactly those bytes and nothing else, so the tree and the agreed text are
compared byte for byte. An implementer writes only what a sheet leaves open: the harness code around a fixed
block and its covers. A change of a contract file enters only by a ruling of the campaign's lead, in a commit of
its own that names the ruling.

### Two factorings expose the rules of invariants 2 and 6 to the proofs

`OperationId::derive` keeps its signature and its digest. Its encoding moves into `OperationId::encode`, a
`pub(crate)` function that takes the compartment, the task's id, the `serves` value and the kind and destination
as byte slices, and feeds a sink the version byte, then each of the four encoded fields as its length in 8
little-endian bytes and its bytes. `derive` hashes exactly what `encode` feeds, so a proof over the stream
speaks about the digest's input without calling the hash. The unit test `digest_follows_the_recorded_encoding`
pins version 1's bytes at a goal input and a finding input, unchanged.

The fence comparison becomes `FencingToken::passes(self, stored: Option<Self>) -> bool`, in an `impl` block of
its own after the counter macro's invocation: a presented token passes exactly where the task's row stands and
its token equals the presented one, and an absent task fails. The in-memory record store's commit check calls it
with the token of the task's row as it stood before the commit, and with `None` where no task row stands, which
includes a task the same commit inserts. The kernel's own read-side test of the token stays, since it chooses the
error a verb returns; the store's fence is the rule.

Both factorings keep behavior: every test that the gate's default run executes passes unchanged, the record
store's conformance suite among them, and no test file changed. The default filter skips the whole
`integrity_i7_i8` binary, so its four cases, which fail on the base for the reason the reference kernel's entry
above gives, did not run. The findings policy accepts these two factorings ahead of the proofs; any other change of production
code for a proof's sake is a request to the campaign's lead.

### One table scopes the prover's bare command to the core

The root manifest holds `[workspace.metadata.kani.flags]` with the one key `package = ["tod-core"]`. The pinned
Kani reads that table of the manifest where a run starts and turns it into its package flag, and cargo ignores
it, so each judge's command `cargo kani --harness <name>` at the workspace's root builds the core and its
dependencies alone under the prover's toolchain. Without the table each call would build every member, and a
member that fails there would fail all three harnesses. The text `kani` stands in the root manifest on that
header line alone, since a further key can turn a failing run green. The core's manifest holds it in one lint
entry alone, which the next entry states.

The compile probe decided the table over the fallback of no table. On the aarch64 worker, with Kani 0.68.0 and
CBMC 6.11.0, a probe harness of three lines that calls `FencingToken::new` and `successor` ran twice. With the
table, cargo's `Compiling` lines named the core and its dependencies alone (`serde`, `postcard`, `blake3` and
their build and macro crates), the run ended with `VERIFICATION:- SUCCESSFUL` and
`Complete - 1 successfully verified harnesses, 0 failures, 1 total.`, status 0, in 11.5 s of wall time. Without
the table, the run also built `tod`, `tod-kernel` and `tod-sim`, each compiled under the prover's toolchain, and
ended with the same two lines and status 0 in 4.3 s; that run reused the first run's build of the dependencies,
so the two times are not comparable. The core with `serde` and `postcard` compiles under the
prover's toolchain unchanged, so no line was reworded for the prover's build. The probe's harness was never
committed.

### The harness file holds three harnesses around the rows' fixed blocks

All three harnesses stand in `crates/tod-core/src/proofs.rs`, declared by the two lines `#[cfg(kani)]` and
`mod proofs;` at the end of the core's root module, so the ordinary build never compiles the file and
`cfg(kani)` stands in source on that one declaration. The core's manifest holds the one lint entry
`unexpected_cfgs = { level = "warn", check-cfg = ['cfg(kani)'] }`, so clippy accepts the `cfg`. No `kani` crate
is declared and no production crate gains a dependency.

- `kani_i3_wait_settles_once` holds the block of row `i3-wait-settles-once` and its 7 covers. It calls
  `machines::wait` once with both states symbolic, so the rule holds for every pair of states, self-pairs
  included. A refused move returns no new state, so the rule extends to every sequence of calls in which each
  `Ok` result becomes the next call's source state and an `Err` leaves the source state unchanged; that step is
  an inference from the one-call check, which the run itself does not cover. Two settlers that read the same
  stored `Open` wait rely on the version guard of the wait's put, as the row's limits below state.
- `kani_i2_operation_identity`, under `#[kani::unwind(75)]`, holds the blocks of rows `i2-operation-identity` and
  `i2-operation-state`, 6 covers after the first and 2 after the second. The identity part compares two calls of
  `OperationId::encode` against the harness's own statement of one action and never calls the hash.
- `kani_i6_fencing` holds the block of row `i6-fencing` and its 6 covers: the successor of every 64-bit token,
  and `FencingToken::passes` on every pair of tokens, present or absent, and on the old token presented after one
  grant.

The wait and operation-state checks map a symbolic byte to a state themselves, and each harness states its own
predicates, so the prover adds no derive and no predicate to production code and the oracle stays apart from the
code. A harness calls pure functions of
the core and no port and no kernel verb. The file holds two `kani::assume` calls, both on the text lengths of the
identity part, no stub and no should-panic attribute. The proof attribute stands on its own line, and no other
function or module name holds one of the three harness names, since the prover's filter matches by substring.

### The artifact map and the Kani subject list

`verification/artifact-maps.json` is the campaign's default map with the statement ledger moved from `maps` to
`records`, so `reach.py` selects no file for being the source of a quote the ledger cites at a fixed commit, this
decision file among them. It adds three entries: `verification/conformance/*.json` under the kind of model
links, a record entry for the digest record `verification/digests.json`, and a tool entry, `formal runner`, for
`crates/xtask/**` and `.cargo/config.toml`. The map lands whole here, so no later ticket of the enrollment renames
a kind.

`verification/kani/subjects.json` names the harness file and, by harness, the files it proves from the
repository's root: the state machines', the operation id's, the value types', and the files of the state enums,
the ids and the references whose items the harnesses build. The list and the harness file's comments cite by
path only those subjects and name every other file in words, so `reach.py` selects the subjects and no call
site. The formal stage is taken by a change to the harness file or to any listed subject, and by a change to the
model once its lane is enrolled. Before the runner lands, that ticket runs all three bare commands at a head that
holds both changes. Once PR1b's lanes ticket lands the runner, it runs every lane through the runner at such a
head. Once PR1b's records ticket lands the digest record, it also brings that record up to date there; an
updated digest alone is no rerun.

### Tool pins and what a worker needs

The Kani rows are pinned to Kani 0.68.0 with CBMC 6.11.0, the Kani toolchain `nightly-2026-08-21` and the
workspace's Rust 1.100.1. The model's lane pins Quint 0.35.0 and Apalache 0.63.0, and the later link's lane pins
the Quint Rust evaluator v0.8.0 beside them. The `tools` lines of `verification/project.yaml` hold the five tool
pins (Kani, CBMC, Quint, Apalache and the evaluator); the sheets, the bounds of the ledger row `model-code-link`
and the project file's trusted base name them too, so a changed pin of the five tools is a change of contract
files. The sheet of the Kani rows names the Kani toolchain and the workspace's Rust, and no `tools` line holds
either, so a change of either Rust pin is a change of that sheet and enters as a contract change.
`rust-toolchain.toml` holds the workspace's Rust alone, stands outside the contract files and moves only with
the sheet.

Each bare Kani command compiles the whole core and its dependencies under the Kani toolchain, an older nightly
than the workspace's Rust, so a change anywhere in the core, in either manifest or in the lock file must also
build there. The
subject list decides which changes owe the formal stage; whether a change to another file of the core owes a
build under the prover is the campaign's lead's to rule.

By decision 12 of the enrollment specification (#75), a host that runs every lane holds these tools with a
completed Kani 0.68.0 setup and its toolchain `nightly-2026-08-21`, the workspace's Rust, a C compiler, node,
Java 21 and a Quint home directory that already holds that Apalache and, for the link's lane, that evaluator, so
no lane downloads a tool. The three bare Kani commands of this ticket need only the completed Kani setup, CBMC,
the workspace's Rust and a C compiler. Which host holds the tools is the campaign's driver's matter. The lanes run on a worker, outside the
repository's hosted checks, and their lines stand in each pull request.

### Results of the four Kani rows

Each result carries the label `exhaustive-within-bounds`: the prover checked every input inside the row's
bounds, under the row's assumptions, and says nothing outside them. None is a proof of the property in general.
Tools: Kani 0.68.0, CBMC 6.11.0, Kani toolchain `nightly-2026-08-21`, workspace Rust 1.100.1, on the aarch64
worker. Each run is the judge's bare command `cargo kani --harness <name>` at the workspace's root, which exited 0
and printed `VERIFICATION:- SUCCESSFUL`, `Complete - 1 successfully verified harnesses, 0 failures, 1 total.` and
the cover line, with no unwinding failure and no assertion of the harness file reported unreachable.

- **`i3-wait-settles-once`**, `kani_i3_wait_settles_once`: `7 of 7 cover properties satisfied`, 3.7 s of wall
  time. Bounds: two independent symbolic bytes mapped to all 4 × 4 pairs of wait states, self-pairs included;
  one call of `machines::wait`, no setup transitions, no loop or unwind override. Assumptions: no `kani::assume`
  call; the assertion assumes no caller or store behavior. Limits: all three kernel callers pass `Open`, either
  in a wait just built or after a test or filter of the stored wait, and write only on `Ok`, so no caller
  reaches a refused move from a settled state. Two settlers that read the same `Open` row rely on the version
  guard of the put, which the store's suite checks for an ignored wait version; the sealed first-settlement case
  is sequential, and no sealed case exercises that race. The 16-pair unit test already catches the changed
  edges.
- **`i2-operation-identity`** and **`i2-operation-state`**, one invocation of `kani_i2_operation_identity` under
  `#[kani::unwind(75)]`: `8 of 8 cover properties satisfied`, 34.1 s of wall time, 28.9 s of it verification.
  The identity part's label is `exhaustive-within-bounds` for the stream, not the digest.
  Bounds: two calls of `OperationId::encode` over all 128-bit ids, both `serves` tags, each of four text lengths
  0 to 4 and every byte, a stream of at most 74 bytes; and one call of `machines::operation` over all 3 × 5 pairs
  from `Unknown`, `Confirmed` and `Failed`. Assumptions: exactly two `kani::assume` calls, both on the text
  lengths, and neither restricts ids, tags, content, equality or edges; for the digest, `derive` hashes exactly `encode`'s stream and BLAKE3 gives different digests for the
  compared different inputs, a trusted premise and no result of the run. Limits of the identity part: texts
  above 4 bytes stay outside the check (the real bounds are 64 and 256 bytes); no hash call and no real attempt,
  worker or payload, and those last inputs do not enter the signatures; `digest_follows_the_recorded_encoding`
  pins version 1 at two inputs, one goal and one finding, with a 256-byte destination; no claim for longer texts
  or for the kernel's choice of arguments. Limits of the state part: the row starts at a stored source state and sees neither the
  delivery's classification nor the mark. No kernel verb calls `machines::operation` from `Unknown` to
  `Dispatched` or to `Failed`. A receipt or lookup can settle `Unknown` to `Confirmed` through `store_outcome`.
  The mark refuses `Unknown` in its own match; a send again from `Dispatched` after an empty lookup keeps the
  state and makes no machine call. The 25-pair unit test already catches the added resend edge, and a mark that
  sends from `Unknown` failed the sealed takeover case on 12 of 16 seeds tested. The shared invocation carries
  the identity part's encoding limits.
- **`i6-fencing`**, `kani_i6_fencing`: `6 of 6 cover properties satisfied`, 3.8 s of wall time. Bounds: every
  pair of 64-bit tokens, the stored token present or absent, and the presented token's successor as the stored
  token after one grant; one successor and one fence call per path, no loop or unwind override. Assumptions: no
  `kani::assume` call; `FencingToken::new` starts at 0 and accepts every `u64`. Limits: no transaction or commit
  is seen, and the earlier-token check is derived, composing the equality rule with the successor. That the
  store's commit check judges the fence against the stored token before any put rests on the port's suite;
  inside a kernel commit that puts or checks the task, the task's version expectation guards the write too.
  In the enrollment's fault study, dropping the fence of `register_wait` and `mark` alone failed no test; the sealed invariant 6 case caught a bad
  store comparison through a fence-only commit's error, not through an applied stale write. `bind` puts the
  initial token under an absent expectation and later kernel puts keep the token read or store its successor
  under the version read, while an unfenced store put can lower a token.

The run of `kani_i2_operation_identity` also lists nine unreachable checks, each inside the prover's library or
the standard library (pointer offsets, an alignment test, a formatting constructor, `abs_diff`), and three
unsupported-construct checks there (`same_allocation`, `Location::caller` and the non-unwinding panic path), each
with status `SUCCESS`; no check of the harness file is unreachable.

The three first green runs took 41.6 s of wall time in sum. That sum is an estimate of what one full run of the
three Kani lanes costs on this worker: it adds three single bare-command runs, each timed from its start to its
exit, and leaves out the runner's own build and probes, which land with a later ticket. At `04db96b`, the commit
that answers the pre-PR reviews, the three commands printed the same lines in 5.3 s, 34.2 s and 3.8 s, 43.3 s in
sum, and every mutant run below was repeated there with the same verdict.

Each owed mutant ran in a scratch copy of the tree under the row's bare command. Six ended with status 1,
`VERIFICATION:- FAILED` and the row's message among the failed checks: the settled wait that accepts a cancel and
the `Open` arm without `Cancelled` (invariant 3); the omitted field length and the finding's field that takes the
task's id (identity); `Unknown` that accepts `Dispatched` (operation state); `<=` in `passes`, with both
`i6: fence requires present equal token` and `i6: earlier token fails after one grant`. The seventh owed mutant,
`checked_sub(1)` in `successor`, no longer compiles: the task engine port's constant for the first grant
evaluates `FencingToken::INITIAL.successor()` at compile time and panics, and a mutant that breaks the build
counts for nothing. The sheet's two further mutants of the same clause, `Some(self.0.wrapping_add(1))` and the
unchanged grant `Some(self.0)`, each ended with status 1 and `i6: successor is the next value or none at
maximum`, so the clause's assertion turns red under a change that compiles. By the ruling of the campaign's
lead of 2026-12-11, the clause's owed red run is the sheet's next mutant of the same clause, `wrapping_add(1)`,
with `Some(self.0)` beside it, and the first mutant's build failure stands recorded with its cause; no contract
file changes.

### The launcher refuses a bad call and keeps its own checkout

This entry replaces, for `verification/judges/formal.sh` alone, the rule of "The enrollment's statements come
from its companion issues byte for byte" that the five contract files keep the companion issues' bytes. Round 1
of the review panel on the first ticket found three defects of the launcher. C1: for a relative `$0`, its `cd`
followed `CDPATH`, so it could enter another checkout of the same layout and print that path on standard output.
C2: it replaced itself with cargo, so cargo's own statuses, such as 101 for a failed build and 127 for an absent
command, came back outside the launcher's statuses 0, 1 and 2. C3: it dropped every argument after the row id.
By the decision panel's ruling `ask:c9-launcher-bytes` of 2026-12-11, which the campaign's lead carried, the
launcher takes a new text of eleven lines: a call without exactly one nonempty row id ends with status 2; a
failed `dirname` ends the launcher with status 2; the `cd` clears `CDPATH` and discards its output; and the
runner runs as a child, whose statuses 0 and 1 pass through and whose every other status becomes 2. The launcher
no longer replaces itself with the runner, so a caller that limits the run's time signals the process group. Its
sha256 moves from `78186ab5b7b85e4fb13fca5df0ce7b87259a8de6d0fd0cc473f9af159010e220` to
`2c96fca8b2275a90478fd1276d18193c2b391a2184b153c856787522bb4b4547`. The published companion issue keeps the
earlier text, and no other contract file changes. This commit holds the launcher and this entry alone.

### Further controls of the four Kani rows, and the limits they show

A second pass over the four rows at the commit `cd12540` asked of each assertion whether it reaches the inputs
its row names and whether it turns red when its line of the core is wrong. No statement, bound, cover or pin
changed, and no contract file. Tools as above, on the aarch64 worker; each figure is one run, and the three bare
commands ran twice on the unchanged tree first with the same lines (31.4 s and 31.6 s for
`kani_i2_operation_identity`, 1.2 s to 1.4 s for the other two).

- **Reach.** A scratch copy of the harness file with further covers behind the pinned ones had every one
  satisfied: all 16 pairs of wait states; all 15 pairs of the operation's row; for the identity part, equal keys
  of two goal calls and of two finding calls, the shortest stream of 66 bytes, streams of 74 bytes under equal
  and under different keys, and two calls that differ in the scope alone, the tag alone, the subject alone, the
  kind's bytes or length alone, the destination's bytes or length alone, and in one bit of the time part and of
  the draw part of an id; for the fence, equal tokens at 0 and at `u64::MAX`, the first and the last grant, and
  two tokens that differ in one high bit. `#[kani::unwind(74)]` fails the unwinding assertion and a 73-byte
  buffer fails a bounds check, so the run writes and compares a stream of 74 bytes.
- **Controls.** All fifteen mutants of the four sheets ran, the eight further ones included: fourteen end with
  status 1, `VERIFICATION:- FAILED` and their clause's message, and `checked_sub(1)` still fails the build, as
  above. 55 more changes of one or two lines, in `machines::wait`, in the result both machines share, in the arms
  of `machines::operation` for the three source states its row names, in `OperationId::encode` and the id bytes
  it reads, and in
  `FencingToken::passes`, `successor`, `new` and `get` each turn red the clause that speaks about the changed
  line. Each of the eight assertions fails under 4 to 23 of the 69 changes. Three of them pass every test of the
  workspace: a text at the bound that loses its last byte, a successor that skips one value among 2^64, and a
  finding that takes the task's id for one task in 256.
- **What the harnesses pass by their statements.** Eight changes of the encoding's layout keep it injective
  within the bound and pass the identity part: the version byte dropped or changed, the byte order of a length
  and of an id, the order of the two texts, a tag's value, a one-byte length and a length taken modulo 8. The
  tests refuse each, seven of them through `digest_follows_the_recorded_encoding` alone. Three changes of the
  `Intended` and `Dispatched` arms of `machines::operation` and one of `machines::task` pass, since no row names
  them; the unit tests of the machines refuse them. Five changes of how `derive` calls `encode` (no hashing,
  swapped texts, a fixed `serves`) pass the identity part, which never calls `derive`, and fail the unit tests.
  Four changes of how the store's commit check calls `passes` fail the store's suite; no harness calls the
  store. So the prover checks the functions themselves for every input in the bounds, and tests at chosen inputs
  check their two callers.
- **The identity row's bound, shown by a change that nothing refuses.** With the length prefix dropped for texts
  of 8 to 15 bytes, the kinds `abcdefgh` and `abcdefghi` with the destinations `ijklmnopq` and `jklmnopq` share
  one stream and one operation id, and both the bare command and all 313 tests pass. Two more changes of the
  same line pass both (a length of 8 written as 0, a length of 5 written as 4); their collisions need an empty
  destination or a control byte in a kind, values the types refuse. A scratch copy of the harness with texts of
  up to 8 bytes passes on the unchanged tree in 36.3 s of verification and turns all three red; up to 16 bytes
  it takes 64.3 s and up to 32 bytes 155.0 s. The row keeps its bound of 4, a frozen bound: a wider bound and a
  test over longer texts are asked of the campaign's lead for the next freeze. Until then the claim for texts
  above 4 bytes is the sheet's: none.

### The kernel's model is one Quint file

`quint/tod_kernel.qnt` models the kernel's verbs on one task, one wait and one operation across two workers, a
kill and a takeover (decision 6 of the first formal enrollment's specification, issue 75). `module tod_kernel`
holds the fixed lines of the ledger rows `model-i2`, `model-i3` and `model-i6`, the written definitions and the
witness predicates; `module main` holds `import tod_kernel.*` and the directed runs alone. One file gives the
exhaustive check under TLC and, unchanged, traces that name the action and the picks of every step, which the
model-to-code link of a later ticket reads; Quint's type checker and test runner judge the file before the
checker starts. The fallback, weighed and set aside: a TLA+ module under the same TLC with an action variable
kept by hand, which loses the type checker and the named picks.

The model's header cites three core files by path from the repository's root (`crates/tod-core/src/machines.rs`,
`crates/tod-core/src/records/operation.rs` and `crates/tod-core/src/records/values.rs`) and names everything
else in words, since the selection program reads each tracked path in an artifact's text as a file the artifact
names. The statements were written by the enrollment panel of the specification; the model around them was
written by this ticket's implementer, who wrote no statement.

### The model keeps the verbs' commit boundaries, and claim and settle read and then commit

Each of the model's nineteen actions is a direct alternative of `step` with its own picks, and assigns the
verdict. A commit tests its guards and applies its puts as one step; `claim` and `settle` are each a read step
that saves what the verb saw in the worker's pending read and a commit step that applies only where the stored
version is still the one read (decision 8 of issue 75).

| Action (picks) | Kernel item it follows |
|---|---|
| `claimRead` (`w`), `claimCommit` (`w`) | `claim`: its reads, then its put under the version read; a conflict is the retry loop `attempt` |
| `expire`, `kill` (`w`) | no verb: the store's clock passing the expiry; a crash at a commit boundary |
| `renew` (`w`) | `renew` of decision 4 of issue 52; the base holds no such verb |
| `staleCommit` (`w`) | a passed holder's fenced verb: `fenced` and the store's commit check |
| `registerWait` (`w`, `early`) | `register_wait`; `early` is the pending completion of `plan_wait` |
| `park` (`w`), `finish` (`w`) | `commit_step` with `StepEnd::Park` and `StepEnd::Finish` |
| `settleRead` (`w`, `pick`), `settleCommit` (`w`) | `settle_wait`: its reads, then both rows under the versions read |
| `cancelTask`, `cancelWaits` | `cancel_task`: its first commit, then `cancel_open_waits` |
| `requestEffect` (`w`) | `request_effect` |
| `mark` (`w`), `send` (`w`, `got`), `outcome` (`w`) | `dispatch`: the private `mark`, the `deliver` call read by `delivery_outcome`, the private `store_outcome` |
| `reconcile` (`i`), `recordReceipt` (`i`) | `reconcile` and `record_receipt` |

Two kernel commit shapes stand as other model steps. `dispatch`'s confirmation of a write that its lookup finds
for a `Dispatched` row is the model's `reconcile` step. One commit of `commit_step` that registers a wait and
parks is two model steps, `registerWait` then `park`, and `request_effect`'s put of the task is its own step
before a later `park` or `finish`. The split adds intermediate states, so at those steps the invariants are
checked on a superset of the kernel's states.

The picks stand as these names: `w` a worker, `early` a Boolean, `pick` the settlement's target (`Completed` or
`TimedOut`), `got` the send's answer (`delivered`, `lost`, `dropped` or `refused`, the set `ANSWERS`) and `i` an
operation row's id, drawn from the two workers' ids. The verdict takes six words: `Init`, `Ok`, `ClaimConflict`,
`SettleConflict`, `Fenced` and `Refused`. The link that a later ticket builds reads the action names, the picks
and the verdict words by name.

The guards and writes that no sheet fixes, each with the kernel item it follows:

- `kill` sets the flight to `idle`: a crash loses the worker's call state, and a write the destination already
  took stands.
- `renew`'s put clears `expired` and keeps the token (decision 4 of issue 52).
- `registerWait` needs a `Running` task and an absent wait (`register_wait` on a running task's one wait).
- `finish` passes `false` as the open-wait argument of `taskEdge` and tests no operation (`commit_step`). Its
  guard of no open wait is the sheet's, and it is narrower than `commit_step` at this base, which accepts
  `Running` to `Done` whatever the open-wait argument says; issue 58 makes that edge require no open wait too,
  which the model's guard already matches.
- `cancelTask` keeps `holder` and `expired`; `cancelWaits` needs a `Cancelled` task and
  `waitEdge(wait, "Cancelled")` (`cancel_task`, then `cancel_open_waits`).
- `reconcile` and `recordReceipt` are guarded by `opEdge(state, "Confirmed")`, since an edge guards every move.
  Their held-write guard is the sheet's: the model assumes that a receipt belongs to a write held under its id,
  while `record_receipt` takes its caller's receipt on trust and only `reconcile` looks the write up.
- `mark` picks its path by the row's state: a first send from `Intended` also tests `opEdge(state,
  "Dispatched")`, and a send again from `Dispatched` needs an empty lookup (the private `mark` matches `Intended`
  for a first send and `Dispatched` for a send again); both need the row to exist.
- `send` accepts only the four answers of `ANSWERS`, which the step's pick and `outcome`'s guard read too.
- `staleCommit` is enabled in every task state, since the store's fence refuses a stale token whatever the task's
  state.
- `reconcile` and `recordReceipt` draw `i` from the ids the two workers derive (`actionIds`, a `pure val`), and
  `confirmable` tests that the row exists. That set reads no state, so TLC's trace names the action and its pick
  at every step; a pick from the stored rows' ids prints such a step as `step` alone.

Left out beside decision 8's list (time beyond an `expire` action, events beyond the one pick at registration,
scopes, payloads, the destination's unavailable answer, a second task, wait, action or kill, a restart and
overflow): the finish's own test of unsent operations, a guard of `commit_step` that issue 58 changes; a finish
with an open wait, which `commit_step` admits and a later settlement then settles; a request again on an
`Intended` row, where `request_effect` replaces the payload and puts the task and the operation again; a step of
`commit_step` with `StepEnd::Continue`, which puts the task unchanged under its version; and a renewal of a lease
that has not expired, which the sheet of `model-i6` leaves out. In the model's projection the last three would
only raise a version, so they would add version conflicts that apply nothing: a bare `Continue` step puts the
task unchanged, a request again puts the `Intended` row and the task again, and a live renewal keeps an expiry
flag that is already clear. What the projection drops of them stands outside the check: the payload a request
again replaces, the waits, intents and event marks a `Continue` step carries, and the deadline a renewal moves.
Renewal is a verb of the tasks specification that the base does not hold yet.

### The model is checked by TLC on one finite instance

`quint verify quint/tod_kernel.qnt --main main --backend tlc --apalache-version 0.63.0 --invariants i2 i3 i6`
runs the TLC of the pinned Apalache distribution on the model's translation (decision 7). Each `quint` command runs
from a new scratch directory outside the checkout, with `TMPDIR` inside it and the model named by its path in the
checkout, since `verify` writes `_apalache-out/` in its working directory. The check assumes that no other
Apalache server answers at Quint's default endpoint, so the translation comes from the 0.63.0 server that the same
invocation starts; one `quint verify` runs at a time on a host, and isolating the endpoint for each run is the
work of the model's lane in the records ticket. That server listens on every interface at port 8822 while it
translates, so from the strength step's last model commit on each `quint verify` of this ticket runs inside a
network namespace that holds the loopback interface alone (`unshare -r -n`, then `ip link set lo up`), by the
lead's ruling; the runs before it went out on the worker's own network. The instance: two
workers, one task, one wait, one logical action, fencing tokens up to 3 (grants and cancels together), one kill,
one send in flight and one pending read a worker, and a worker starts a verb only with no send of its own in
flight and no read of its own pending (`oneVerb(w)` at `claimRead`, `settleRead`, `staleCommit`, `renew`,
`registerWait`, `park`, `finish`, `requestEffect` and `mark`). That start bound is a limit of the instance: it
leaves out every verb a worker starts while its own send is in flight or its own read is pending, a renewal
that overlaps the same worker's call among them, and it bars neither the other worker's steps nor the commit,
the send or the outcome of a verb already started. Deadlock checking is off, as the bounds of `model-i2` fix:
some states have no successor, such as a `Done` task whose operation has settled with both workers idle, and at
the token's cap no claim read or cancel is enabled. The check claims no deadlock freedom and no progress.

The check ran on the checking host under Quint 0.35.0, Apalache 0.63.0 and Java 21 (`openjdk version "21.0.13.1"
2026-11-17 LTS`), with TLC's 32 search threads (`32 workers` in its own line) on 32 cores and an 8192 MB heap.
On the model of commit `6593a980bc2f` it exited with status 0 and found `<d>` = 5690695 distinct states. Its four
result lines, as the host printed them, all on standard output:

```text
Model checking completed. No error has been found.
28670429 states generated, 5690695 distinct states found, 0 states left on queue.
The depth of the complete state graph search is 34.
[ok] No violation found (17025ms).
```

The checks at commits `aff99a990834` and `307015c35d9f` printed the same first three lines: between `aff99a990834`
and `6593a980bc2f` only the directed runs in `module main` changed, leaving the checked instance unchanged. Earlier
completed checks of the model's previous revisions found the same 5690695 distinct states at printed depths of 34
and 35, and a search of the same translation with TLC's coverage on printed 36: TLC's breadth-first search with
several threads can print another depth in another run, so the distinct-state count is the figure to pin. The
states generated fell from 28811631 to 28670429 when `mark`'s guard changed from a disjunction to a choice by the
row's state: TLC enumerates each disjunct of an action as its own branch, so the old guard generated a successor
twice where both disjuncts held, and the distinct states are the same. The checker's estimates of a missed state
from a fingerprint collision at `6593a980bc2f`: `calculated (optimistic):  val = 7.1E-6` and `based on the actual
fingerprints:  val = 1.0E-6`; the second figure differs between runs of one model.

The result is `exhaustive-within-bounds` on this instance, under decision 8's assumption: a commit tests its
guards and applies its puts as one step, and outside `claim` and `settle` a verb's read and its commit are one
step too, so a fenced verb, the cancel and the outcome commit against a write between their read and their
commit stay outside the model and rest on the store's version test and the port's suite; the sealed cases run the
kernel's verbs one after another and reach no commit inside another running verb. The
three sheets' limits, stated with the result:

- `model-i2`: model only. One task and one action exclude cross-task identity; payload and wording, scopes,
  authority, events, a second kill, real time and a destination that loses its records are outside the model.
  Neither the real destination's behavior nor the kernel's code was checked. The per-worker start restriction is
  a limit of the exhaustive instance, not a guarantee about all kernel callers.
  The set of held writes stands for the destination's contract that it keeps one write per operation id, also
  when deliveries overlap: `oneWrite` checks that the workers derive one key, not that a destination deduplicates,
  and the record store's fence guards the mark, not the delivery. No conjunct observes `mark`'s empty-lookup guard
  on a send again from `Dispatched`; the directed runs `lostKeepsWriteTest` and `droppedAdmitsRetryTest` observe
  it on one schedule.
- `model-i3`: the limits of `model-i2`. Early registration chooses a Boolean; it does not model a pending event.
  `expire` admits every clock; checking a real deadline is outside the instance. Only commits are atomic; the
  interval between a read and its commit is explored.
  Each read step takes its inputs as one snapshot, so the interval explored starts at that snapshot.
- `model-i6`: the limits of `model-i2` and `model-i3`. Ordinary puts can replace a token in the store; only
  modeled kernel actions constrain writes here. No proof of store clock accuracy, completion after a kill or
  actual adapter atomicity. A wrong fence can admit a stale put in the model. An actual kernel transaction also
  guards the task version; dropping only its fence did not suffice to apply such a write in the store checks.

The model-to-code link is no part of this increment (the decision panel's ruling `ask:c9-link-later`), so no
check here shows that the core's functions agree with the model's edge definitions, and no check calls a
kernel verb or a store. The records ticket of the first formal enrollment pins the distinct-state count in the
model's lane and adds the model's digest entries.

### Ten wrong variants and the witnesses

Each wrong variant changes one line of a copy of the model in a new scratch directory, and runs as `timeout
--kill-after=10 300 quint verify <copy> --main main --backend tlc --apalache-version 0.63.0 --invariant <X>`
against its named conjunct alone, against its row's invariant where the ledger's `mutant.expect` or its sheet
names that invariant, and, for the two variants of `model-i3`, against `not(hist.appliedTwice)` alone: sixteen
runs. A variant that violates a named conjunct violates its row's invariant, since the invariant is the
conjunction of its conjuncts.

| Variant, by the definition it changes | Runs against | Clause the trace's last state shows |
|---|---|---|
| `opId` (salt from the worker) | `oneRow`; `i2` | `oneRow`: two rows, one under each worker's id |
| `destinationKey` (key from the worker) | `oneWrite` | two held writes for the action |
| `markSource` (admits `Unknown`) | `noMarkFromUnknown` | `hist.admits` holds `Unknown` |
| `refusedTarget` (always `Failed`) | `noFalseFailure` | a `Failed` row beside its held write: a first send is refused, the other worker's send again lands, then the refused send's outcome commits |
| `uncertainDeliveryTarget` (`Failed`) | `unknownIfUnestablished` | `hist.uncertain` holds `Failed` after a lost answer, beside the held write |
| `settleEligible` (always `true`) | `firstStands`; `i3`; `not(hist.appliedTwice)` | `TimedOut` over a first `Completed`; a second applied settlement |
| `settleWaitVersionOK` (always `true`) | `firstStands`; `i3`; `not(hist.appliedTwice)` | a stale commit's pick over the first settlement; a second applied settlement of one pick |
| `fencePasses` (always `true`) | `fencedPuts`; `i6` | `hist.fenced` holds `(1, 2)` |
| `grantToken` (the read token) | `grantsRise` | `hist.grants` holds `(0, 0)` |
| `claimVersionOK` (always `true`) | `distinctGrants` | both workers hold token 1 |

Each of the sixteen runs printed `Error: Invariant q_inv is violated.` and a line that starts `[violation] Found
an issue`, with status 1, inside its limit. The runs were made again at commits `307015c35d9f` and `6593a980bc2f`
with the same result. With several search threads the checker can report another short trace to the same clause in
another run: for `settleWaitVersionOK` against `firstStands` one run printed two readers with different picks and
another one reader whose commit lands after `cancelWaits`. Under the `markSource` variant a mark from `Unknown`
raises the operation's version without end, so no variant runs with all three invariants or to completion.

Each witness of the three sheets' witness plans is a named `val` of `module tod_kernel`, false at the start. The
checker shows each on its negation, `--invariant "not(<name>)"` in place of the three invariants with a limit of
300 seconds: `wUnknownStored`, `wRetryMark`, `wLateReceipt`, `wFirstRefusal`, `wSupersededRefusal` and
`wMarkableUnknown` (row `model-i2`); `wFirstCompleted`, `wFirstTimedOut`, `wFirstCancelled`, `wResettled` and
`wSettleRace` (row `model-i3`); `wTakeoverAfterKill`, `wStaleRefused`, `wFencedPut`, `wClaimRace` and `wRegrant`
(row `model-i6`). Each printed a line that starts `[violation] Found an issue`, with status 1, at commit
`aff99a990834` and again at commits `307015c35d9f` and `6593a980bc2f`. The sheet's
`wOneRow` and its strict form `wOneRowStrict` are shown by directed run 1, not by a checker run.

Three witnesses are narrower than the sheets' bare predicates, each for a stated reason. `wRetryMark` adds to the
sheet's `hist.admits.contains("Dispatched")` that one worker's first mark is still in flight beside the other
worker's send again, so a state where the first sender was killed or its send was already answered does not
satisfy it. `wStaleRefused` adds a `Running` task and the grants `(0, 1)` and `(1, 2)` to the sheet's
`hist.refused`, because a cancel also refuses a holder (claim, `cancelTask`, `staleCommit`) and the sheet's
schedule is a takeover. In `wRegrant` no holder was refused, and a worker holds a nonzero token only after its own
grant, since `kill` keeps the token and only `staleCommit` drops one: so the other worker's zero token, with no
refusal, shows that one worker took both grants.

Fifty-two directed runs stand in `module main`, each named with the suffix `Test` and selected by `quint test
quint/tod_kernel.qnt --main main`. A run may check a state in its middle with `.expect(...)`, and
`.then(<action>.fail())` checks that an action is disabled. Each run is evidence for its own schedule:

- `takeoverKeepsOneRowTest` (run 1): w1 claims and requests the effect, the lease expires, w2 claims. It expects
  the strict form of `oneRow`, `wOneRowStrict`: the sheet's predicate `wOneRow` and `me("w1").held == 1 and
  hist.grants == Set((0, 1), (1, 2)) and hist.fenced == Set((1, 1))`, which fixes that w1 made the row before
  the takeover. The sheet's predicate alone is also reached by a trace in which w2 makes the row itself after a
  kill. The run goes on with w1's `staleCommit`, which ends in `Fenced`, sets `hist.refused` and leaves the task,
  the wait and the operation row as they stood, and with w2's first mark, after which `hist.fenced` is
  `Set((1, 1), (2, 2))` and `hist.admits` is `Set("Intended")`.
- `settleRaceTest` (run 2): both workers read the `Open` wait at one version with different picks; w1 commits
  and w2's commit ends in `SettleConflict`. It expects `wSettleRace`, and checks both pending reads before the
  commits with `hist.fenced == Set((1, 1))` from the registration, w1's `Completed` with wait version 2 after
  its commit, and the whole task row after each commit. The
  checker's trace for `wSettleRace` read one pick for both workers in one run and different picks in another, so
  this run is the evidence for the sheet's schedule.
- `settleRaceEqualPicksTest` (run 4): the schedule of run 2 with one pick for both workers. It expects
  `not(hist.appliedTwice) and waitV == 2`, `SettleConflict` as the verdict with the first pick standing and the
  task row unchanged. Two further `TimedOut` reads by w2 each return `Refused` and leave the completed wait at
  version 2, including when `hist.resettled` is already true.
- `droppedOutcomeObservationTest`: w2 dies while w1's first send is marked. The dropped send leaves no write.
  After the outcome, the uncertainty history contains the stored row's state and `unknownIfUnestablished` holds.
- `supersededRefusalTest`: the checker's trace for `wSupersededRefusal` (a first send refused after the other
  worker's send again raised the row's version, before that delivery lands), with w1 as the first sender, carried
  on by w1's outcome. It expects the row `Unknown`, no held write, w2's send still in flight and `hist.uncertain`
  equal to `Set("Unknown")`. The witness stops before the outcome because the ghost history keeps no refusal
  flag: after the outcome the state reads the same as a dropped send's, so this run is the evidence for the
  stored `Unknown`.
- `supersededRefusalAfterDeliveryTest`: the same refusal with w2's delivery landing before w1's outcome. It
  expects the row `Unknown` beside the held write.
- `lostKeepsWriteTest` and `droppedAdmitsRetryTest`: one takeover schedule that differs only in w1's answer.
  After `lost` the write is held and w2's send again is disabled while the row is still `Dispatched`; after
  `dropped` no write is held and w2's send again is admitted with no saved version. The second run goes on with
  w2's delivery, `reconcile` confirming the row, w2's own outcome refused by the edge (`Refused`, the row
  `Confirmed` as it stood) and w2's `finish`.
- `takeoverAfterKillTest`: the schedule of `model-i6`'s first witness, w1 killed holding its lease before the
  expiry and before w2's claim read, then w2's grant. It expects `wTakeoverAfterKill`; the checker's trace for
  that witness killed its holder after the expiry and after the successor's read in one run and before both in
  another, so this run is the evidence for the sheet's order. w2's clean first send is then delivered, and its
  outcome stores `Confirmed` with the write held.
- `taskVersionConflictsTest`: conflicts on the task's version alone. w1's `renew` lands between w2's claim read
  and its commit, which ends in `ClaimConflict` with the task row as `renew` left it and `hist.fenced` at
  `Set((1, 1))` from the renewal; w1's `park` lands between
  w2's settle read and its commit, which ends in `SettleConflict` with the wait version unchanged; w2's settle read
  again then commits and wakes the parked task to `Pending`.
- `cancelThenLateReceiptTest`: a lost answer stores `Unknown`, the cancel raises the token to 2, w1's next fenced
  verb ends in `Fenced`, and a receipt after the cancel confirms the row and sets `hist.late`.
- Six runs each end in `.fail()` on a step that a sheet disables, at a state where the step's other guards
  hold. `requestAtLookupHitTest`: w2's `requestEffect` at the state of `wOneRowStrict`, where the row stands
  under w2's derived id. `claimCommitNeedsReadTest` and `settleCommitNeedsReadTest`: a commit by the worker
  that read nothing, after the other worker's claim or settlement. `secondKillTest`: a kill after a kill.
  `confirmNeedsWriteTest`: `reconcile` on a `Dispatched` row whose request was dropped, so no write is held.
  `refusalBesideWriteTest`: a `refused` answer for w2's send again after w1's first send was delivered.
- `earlyRegistrationAndFinishLogFenceTest` and `parkLogsFenceTest` read `hist.fenced` after an early
  registration under token 1 and a `finish` under token 2, and after a `park` under token 2, each the first
  fenced put under its token.
- Thirty-three runs each try one step that one more guard refuses, at a state where the step's other guards hold,
  from two shared starts that `quint test` does not select (`held`: w1 holds token 1; `sending`: w1's marked send
  is in flight). Nine try a start under the start bound, with the worker's own send in flight or its read pending
  (`...WhileSendingTest`, `...WhileReadingTest`); five try a fenced action on a task that is not `Running`
  (`...OffRunningTest`); six try fenced puts by a dead holder whose token still matches, and one tries
  `staleCommit` by a dead holder whose token a takeover superseded (`...ByDeadHolderTest`); nine try an
  `expire` with no holder and on an expired lease, a renewal before the
  expiry, a `staleCommit` by the current holder, a `park` with no open wait, a `finish` beside one, a cancel of a
  `Done` task, `cancelWaits` on a task that is not `Cancelled`, and a claim read under another worker's live
  lease. Three read a put back: what a kill clears of a flight and of a pending read (`killClearsFlightTest`,
  `killClearsReadTest`), and a `finish`'s version raise, which turns a claim read before it into a `ClaimConflict`
  (`finishRaisesVersionTest`). `takeoverAfterKillTest` also reads that an outcome clears the saved version.
- The claim race needs no directed run (run 3): the checker's trace for `wClaimRace` is the two readers'
  schedule, both workers reading version 1 at base token 0, w1's grant, then w2's `ClaimConflict` with no put.

### Each check of the model has a witness and a control, and eight more runs pin what no check rejected

The model's ticket adds three kinds of check: the ten conjuncts of `i2`, `i3` and `i6`, the eighteen witness
`val`s, and the directed runs. Its strength step asked of each one a sentence, a run that reaches the states the
sentence speaks about, and a deliberate change that the check must reject. The ten owed variants are the controls
of the ten conjuncts. Beside them the step tried one-change variants of the written lines, each a copy of the
model in a scratch directory: a guard dropped, a put or a verdict changed, a ghost write dropped, a helper
changed, an action removed from `step`. Each copy ran through `quint test` and through TLC on the translation
that `quint compile --target tlaplus` gives, with the TLC of the pinned Apalache distribution, deadlock checking
off and one `INVARIANT` line a conjunct, so the checker names the conjunct it found violated; the ticket's own
commands gave every figure that an entry above records. A variant counts as rejected by a conjunct, by a directed
run that fails, or by a witness whose negation then holds on the complete graph. A variant that only moves the
distinct-state count is rejected by no check of this ticket; the records ticket pins that count in the model's
lane.

What the variants showed, and what this entry decides:

- **Every conjunct rejects a change at each place it speaks about.** `fencedPuts` rejects the fence dropped from
  each of the six fenced actions, one at a time, so each action's ghost write observes its own put. `firstStands`
  rejects a registration over a standing wait, a cancel of a settled wait, and a settlement whose ghost write or
  version raise is dropped. `noMarkFromUnknown` rejects a mark with no source test. `noFalseFailure` and
  `unknownIfUnestablished` reject a refused answer that leaves a write, a mark that raises no version, a send
  again that saves a version, an outcome that reads its own saved version, and a request that replaces a standing
  row: the new `Intended` row restarts at version 1, so a later first mark can land on the version an earlier
  mark saved. `grantsRise` rejects a cancel that raises no task version, under which a claim read before the
  cancel still commits its grant.
- **A ghost write can go missing with every invariant still true.** With the grant's, the mark's admission, the
  stale refusal's or a fenced put's ghost write dropped, the conjunct that reads that history holds on every
  state because it has nothing to read. The witnesses reject the first three (`wRegrant` and `wClaimRace`,
  `wRetryMark`, `wStaleRefused` become unreachable), which is why a witness run is part of the check. The fence
  history of `renew`, of both registrations, of `park`, of `finish` and of `mark` was read by no run, and the
  two witnesses that read `hist.fenced` are satisfied by another action's put; the runs now read it at the
  first fenced put under a token (`taskVersionConflictsTest`,
  `settleRaceTest`, `earlyRegistrationAndFinishLogFenceTest`, `parkLogsFenceTest` and run 1), and run 1 also
  reads `hist.refused` and `hist.admits`.
- **Two witnesses rested on a guard that nothing rejected.** With `claimCommit` or `settleCommit` enabled for a
  worker that read nothing, `wClaimRace` and `wSettleRace` are reached by one reader, and every invariant and
  run passed. `claimCommitNeedsReadTest` and `settleCommitNeedsReadTest` now reject both variants, so the two
  witnesses' states need two readers.
- **Four sheet rules that no check observed now have a run.** A request at the successor's lookup hit
  (`requestAtLookupHitTest`, at the state of `wOneRowStrict`), a lookup or receipt with no held write
  (`confirmNeedsWriteTest`; `reconcile` and `recordReceipt` share `confirmable`), a refusal beside a held write
  (`refusalBesideWriteTest`) and the bound of one kill (`secondKillTest`).
- **An action missing from `step` fails no directed run,** since a run calls its actions by name. The witnesses
  reject the loss of `claimRead`, `claimCommit`, `expire`, `kill`, `staleCommit`, `registerWait`, `settleRead`,
  `settleCommit`, `cancelTask`, `cancelWaits`, `requestEffect`, `mark`, `send`, `outcome` and `recordReceipt`,
  each of which leaves a witness unreachable; the loss of `renew`, `park`, `finish` or `reconcile` moves only
  the distinct-state count.

The lead then ruled on where further runs stand: the bound of 500 lines is the model's, `module tod_kernel`, which
held 383 lines with the file's header at `6593a980bc2f`; the directed runs of `module main` are the model's tests and count apart,
up to 150 lines, and one run is written for each guard that no check rejected. `module main` now holds 150 lines.
Before the strength step 56 of the 134 variants passed every check and two gave no verdict inside the search
limit; after its first eight runs 45 passed, and after the thirty-three further runs and the clause in
`takeoverAfterKillTest` 13 do. The 13: eight lines that another line implies, which leave the graph as it is and
so can fail no run (`mark`'s test that the task is not `Cancelled`, since the cancel's token raise already fences
the mark; a first mark's edge test; the state a send again writes; the liveness tests of `send` and `outcome`,
since a kill clears the flight; the source states and the edge test of a lookup, which imply each other; the early
registration's edge test, a constant); a start state with its expiry flag set, which passes the checks but has
a different reachable state set (the ordinary model cannot reach an expired task with no holder); and
`renew`, `park`, `finish` or `reconcile` removed from `step`, which no run can see and which need a witness each:
the lead gave those four witnesses to the records ticket, which pins the distinct-state count. The two variants
with no verdict inside the search limit (`claimRead` with no `canReadClaim` test, the start bound dropped at
`mark`) are now rejected by a run.

The core's three edge functions and the model's agree on every input: a scratch test printed `machines::wait`,
`machines::operation` and `machines::task` over all 91 pairs of states (16, 25 and 50 with the open-wait flag),
and a scratch run compared `waitEdge`, `opEdge` and `taskEdge` with that table; the run failed when three entries
were flipped. Neither file is committed, and the comparison is no link: the model's actions, their guards and the
kernel's verbs are compared by no check, as the entry on the check states.

### The uncertainty history observes the stored operation

`outcome` constructs the next operation map once. It assigns that map to the store and reads its row for
`outcomeObserved`. Reading the requested target instead could record `Unknown` when a faulty put actually
stored `Failed`. A dropped request leaves no destination write, so `noFalseFailure` alone cannot detect it.

On the same finite instance, under the assumptions and limits above, TLC again reported
`exhaustive-within-bounds` for `i2`, `i3` and `i6`: 28670429 states generated, 5690695 distinct states,
0 left on the queue, depth 34, status 0. Its fingerprint estimates were `7.1E-6` (optimistic) and `2.7E-6`
(actual fingerprints). The check printed `[ok] No violation found (16713ms).` All 52 directed runs passed;
all 16 negated witnesses and all 16 owed mutant runs produced the expected invariant violation. A separate
wrong-write control stored `Failed` on the dropped send with w2 dead: the history then contained `Failed`
and `unknownIfUnestablished` was false. The model with its header holds 387 lines and the tests hold 150.

## Simulation rig

`tod-sim` is the deterministic simulation rig of milestone M1. A slot is one simulated worker: its own `Kernel`
handle over its own `Ports` value. The entries under this heading are the rig's own decisions; the sub-headings
below hold each later work unit's.

### The rig interposes at the six called ports

Each slot gets a `Ports` value whose six fields are wrappers around the in-memory adapters of one
`InMemoryPorts` value. Every fallible port method of a live slot first asks the engine, through one trait, what
happens, and the engine answers with a grant: the call proceeds, fails before its effect, applies and reports
failure, or the slot crashes. A dead slot's calls take the path of the next entry. The legal grants follow the
port contracts:

| Method | Fail before the effect | Apply and report failure |
|---|---|---|
| store `now`, `get`, `scan` and the four indexed reads; intake `read`, `ack` | yes | no |
| store `commit` | yes | yes: an applied commit returns `Unavailable` |
| `deliver` | only as a dropped request | only as a lost answer |
| `lookup`, blob `put` and `get` | no | no |

A crash grant is legal on every row. `Clock::now` and `Entropy::next_u128` pass through, since they touch no
shared state. A live slot's `deliver` under a proceed, fail-before or apply-and-fail grant reaches the adapter,
so a dropped request and a lost answer both stand in `sends`; a crash grant or a dead slot's `deliver` reaches
no adapter and adds no send. A `Kernel`
handle holds nothing between calls, so every effect on shared state passes a wrapper and the kernel runs
unchanged. `Method::allows` holds this table once: the wrapper asserts each grant against it and panics with a
text that starts with the public constant `ILLEGAL_GRANT` on a grant the table rules out, since such a grant is
a defect of the rig, and the fault plan can draw its grants through the same function.

The engine trait has four methods, all `&self` on a `Send + Sync` value: `before` returns the grant; `after`
receives the status of the adapter's own result, `Done` for a commit that applied under an apply-and-fail
grant, for each fallible call whose adapter returns, a dropped delivery included, and for no call stopped before
the adapter, no adapter panic and no clock or entropy call; `start` marks a verb's start with the verb value and
its lease where the
verb takes one; `end` marks a verb's end with the verb, and for `intake_health` the answer and whether the probe
is judged. A role step nests inside `before` only: `after` and the marks run no role step and call no wrapper.
The engine runs on the rig's one thread and keeps decision 2 of the specification for every slot with a frame
on the call stack: a nested step enters no such slot, and the engine crashes none between verbs and refills
none. The wrappers check the dead flag once, before `before`, so the engine, the unit that schedules slots,
keeps that rule. `Gate` holds the engine as an `Arc`. A cycle forms if the engine retains a strong path back to
the gate through a slot's `Ports`, a `Kernel` over those ports, the `Arc<Gate>` from `slot_ports`, or a queued
step or callback that captures one of them. The engine drops those references when a run ends, on its
normal return and after a caught panic alike. The scripted engine's `release` drops its queued steps and its
watch for the same reason.
The verb value carries the arguments that name records (the source, the task, the event id, the correlation id
or the operation id; for `settle_wait` the core's `Settlement`, a completion's event id or a timeout; for
`commit_step` the handled event ids, the waits' correlation ids and the intents'
destinations). The call descriptor carries the method, from which the port follows, and the call's keys: the
operation's id and destination for `deliver` and `lookup`, the keys of the puts for `commit`, the source for an
intake call. The keys enter no trace record.

One wrapper call runs in this order. A dead slot's fallible call counts toward the bound of 64 and returns the
port's unavailable error with no call on the engine or the adapter; the call that received the crash grant
stands outside the count, and `Clock::now` and `Entropy::next_u128` neither fail nor count. The 65th dead call
panics with the public constant `DEAD_SLOT_PANIC` as its payload, a `&'static str`. Otherwise the wrapper calls
`before` and asserts the grant against `Method::allows`, panicking with a `String` that starts with
`ILLEGAL_GRANT` on a grant the table rules out. On a crash grant it sets the slot's dead flag
and returns unavailable; on a legal fail-before grant of any method but `deliver` it returns unavailable; neither
calls the adapter or `after`. Otherwise it calls the adapter, then `after` once with the adapter's true result,
then returns that result, except that a commit that applied under an apply-and-fail grant returns
`Unavailable`. A commit the store refused under that grant returns its true result.

For `deliver`, a dropped request arms `drop_next_request` and a lost answer arms `lose_next_response` after
`before` has returned and just before the adapter call, so a nested step inside `before` cannot use up the
armed control. The controls are reached through the slot's `InMemoryPorts` value, which `slot_ports` takes.
`slot_ports` builds the `Ports` value field by field, so a port that later joins `Ports` fails to compile until
it has a wrapper.

### A crash is fail-stop at the port layer

A crash grant sets the slot's dead flag. From then on each fallible port call of that slot returns the port's
unavailable error with no call on the adapter or the engine, the verb returns, its result is discarded, and the
slot ends. Its `Clock::now` still answers. The bound of 64 such calls turns a verb that retries without end into
a named failure, `dead-slot-bound`. A refill is a fresh `worker()` value, a fresh worker id and a fresh `Kernel`
over a fresh set of wrappers. The rig never calls `kill_after`, which refuses commits only and would let a dead
worker acknowledge and deliver.

### The wrapper applies every fault, and the adapters gain nothing

The in-memory adapters gain no control, and no existing control changes meaning. A failed source read is the
wrapper's own grant; the rig never arms `fail_next_reads`. A commit that the store refused under an
apply-and-fail grant returns its true result, and the fault counts as one that changed nothing. A late or
repeated answer of the destination is a role action, `record_receipt` after a cancel or a takeover, or a second
time.

### A run is named by commit, case and seed, and its digest covers every decision

A case's name is its full libtest path. The trace holds one fixed-width record for each decision of a run: 16
bytes, four integer fields in little-endian order (`kind` as `u16`, `slot` as `u16`, `call` as `u32`, `value` as
`u64`), with no `usize`, so a debug and a release build and any host give one encoding. `slot` is the number of
the slot the decision belongs to, or `Decision::NO_SLOT` (`u16::MAX`) for a decision of the whole run; `call` is
the count of that slot's port calls that reached `before` ahead of the decision, 0 before its first, and for
`NO_SLOT` the count over every slot of the run. A nested slot's calls count on that slot. The digest is the
core's content hash of the records' bytes in order. Addresses, wall-clock time, minted ids and `Debug` text stay
out of the trace.

The units that push decisions stand side by side, so each keeps to a range of `kind` of its own and defines its
constants in the files it fills, whatever their module: U4, the seed expansion and the fault plan, `0x0100` to
`0x01ff`; U6, the world, the slots and the role core with the pump step, `0x0200` to `0x02ff`; U7, the engine,
its phases and liveness, `0x0300` to `0x03ff`; U8, the probe step and the `burst` scenario, `0x0400` to
`0x04ff`; U9, the host and run steps, the task plan and the `tasks` scenario, `0x0500` to `0x05ff`. A choice
among candidates records the number of candidates in the high 32 bits of `value` and the chosen candidate's plan
ordinal in the low 32 bits, so a run whose count of candidates or whose chosen ordinal changes gives another
digest. A change among the unchosen candidates that keeps their count leaves the record as it is; a unit that
needs the digest to see such a change records the candidates in a decision of its own. `run_case` and `sweep`
check that each report carries its case's name and seed, so the replay commands name the case and the seed that
ran, and both refuse a list that holds two cases of one name. `slot_ports` refuses `NO_SLOT` as a slot number,
so the mark of a decision of the whole run names no slot.

`run_case` and the binary print one report line for each run on a writer their caller passes in: the graded
tests pass standard error and print there any text that `run_case` returns, and the binary writes its report
lines to standard output. `sweep` prints nothing and returns its findings. The
line holds the case, the seed, the digest, the words
whose fault changed an event in the order `crash`, `duplicate`, `reorder`, `delay`, `skew`, the verdict with its
failure id, the counts of witnesses, premises and accepted states by name, and each phase's count of port
calls. The line holds no elapsed time. The failure ids form a closed list: a clause id, an end condition's name
with its clauses, `liveness-bound`, `dead-slot-bound`, `unclassified-error` and `panic`. A clause is text in the
rig, since the clause functions of the core arrive in a unit of their own.

The failure text of a failed run prints the case, the seed, the failure id with its detail, the words, the
digest, the last 16 decisions of the trace, oldest first, and two replay commands:
`TOD_SEED=<seed> cargo test -p tod-sim -- <case> --exact` and
`cargo run --release --locked --bin tod-sim -- --seed <seed> --case <case>`. Sixteen decisions cover the last
few port calls and the fault draws around them and keep the text short enough to read on a failing test's
output; the replay gives the rest.

### The case type and the two functions the graded test files share

A case is a name, which is its full libtest path, the invariant it gives evidence for, and a function from a
seed and an oracle switch to a report. The oracle reads a run and never steers it, so a case whose run meets no
oracle violation gives one trace digest and one set of witness counters with the oracle off and on. A violation
fails the run with the oracle on, which can then stop short of the other run, so its digest and counters can
differ; the sweep still reports each difference beside the failure. A run with the oracle off still fails on a
bound or a panic. Which checks the switch turns off is the engine's entry. Two functions of `tod_sim::report`
stand once for both graded test files.
`run_case` runs the case that a list holds under a given name with the whole oracle on. It takes the seed as
the value its caller read, or the caller's parse error as text, so no other unit imports a type to report a
failed parse. It writes the report line to the caller's writer and returns the report. It returns a text in
place of the report, before it writes anything, where the list holds two cases of one name or none of the given
name, the seed did not parse, or the report names another case or seed; after the line, the failure text where
the case failed; and where the writer fails, for a passing case too, the writer's error with any failure text
behind it. `sweep` runs a list of cases for
seeds 0 to 63 with the oracle off against a list of required witness counters, each with the case prefix it
must occur in, or none for any case of the list. For one seed of each case, which its caller passes, it also
compares the oracle-off and oracle-on runs: the oracle-off run is the loop's own where the seed lies in 0 to 63,
and a run of its own otherwise, whose witnesses count toward no requirement. It compares the digests and the
witness counters of the two runs, and
checks each required premise count on the oracle-on run, which must be one at least in every case under its
prefix. It returns one entry for each requirement that is missing or unequal, one for each failed run, and one
for each report of another case or seed, whose run it leaves out of every comparison. The entry of a failed run
names the case, the seed and the oracle mode; for the oracle-on comparison run, which both replay commands
reproduce, the failure text follows on the next lines. The entry of a report of another identity names the
requested case and seed, the oracle mode, the returned case and seed and any failure id the report carries, and
prints no replay command. A list that holds two cases of one name returns that one line, and no case runs.

### Sweep failures retain the evidence from the run that failed

This replaces the oracle-off failure format in the preceding entry. Either mode includes the failure detail,
fault words, digest and trace tail: a failure with the oracle off can pass when rerun with it on. Only
oracle-on failures include the two replay commands, since both commands enable the oracle.

### The crate's rules

- `tod-sim` depends on `tod-core` and, from the world and slot unit on, on `tod-kernel`, and on nothing else.
  The library sets `doctest = false` and carries `#![forbid(unsafe_code)]`.
- The library lays down its whole module list at once, every module `pub`, one file for each, so units that
  stand side by side edit no common source file. A module that a later unit fills holds its inner doc comment
  alone until then. The library has no module named `sim`, `acceptance` or `bench`, the prefixes the grader
  filters graded cases by.
- One lock helper, `ports::hold`, takes every lock of the rig with `try_lock`, recovers a poisoned lock and
  panics with the lock's name where the lock is held: on the rig's one thread a held lock is a defect of the
  rig. No `.lock()` call stands in `crates/tod-sim/src`. No lock is held across `before`; the slot's dead flag
  and dead-call count are atomics.
- The rig has no `Drop` impl and sets no panic hook; only the binary's `main` ends the process. The one
  `impl Drop` in `crates/tod-sim/src` is `OnDrop`, a capture type of the wrappers' unit tests in the `cfg(test)`
  module of `ports.rs`: the scripted engine is `pub(crate)` under `cfg(test)`, so an integration test under
  `tests/` cannot reach it, and the rule concerns the rig's library code.
- The rig's source holds none of `HashMap`, `HashSet`, `thread_local`, `static mut`, `Instant`, `SystemTime`,
  `std::thread` and `set_hook`, so a run iterates ordered collections, starts no thread, keeps no mutable
  process-wide state and reads no host clock.
- Every item, field and type that another module or a later unit reads is `pub` in the unit that adds it. The
  scripted engine of the wrappers' tests stands under `cfg(test)` as `pub(crate)`, so the unit tests of later
  units inside the crate use it and write no second one; the integration tests under `tests/` reach the library
  alone.
- A draw below a bound, `seed::below`, is the remainder of a stream's next value, where a stream is one value of
  the core's seeded generator type. It takes one value of the stream on every call, for a bound of 1 too, so a
  stream's position after a decision is the same however many candidates stood.

### The store wrapper forwards the four indexed reads

The record store port gained four indexed reads on the base this change merges: `event_by_delivery`,
`pending_event_summary`, `pending_events_by_correlation` and `open_waits_of_task`. The store wrapper forwards
each through the slot's gate as a store read of its own `Method`, with no keys in its call descriptor, so the
grant table treats it as it treats `get` and `scan`: a fail-before grant is legal and an apply-and-fail grant is
not. Of the two units that grew the port and wrapped it, the second to land forwards the new methods, and this
change is the second.

### What the wrappers' and the report's unit tests pin

A probe planted small defects in the wrappers, the report and the draw, one at a time, and the unit tests were
strengthened until they saw each defect that lies inside this unit's claims. Five readings came out of it:

- The unit tests arm `kill_after` and `fail_next_reads` on the in-memory adapters as tripwires: an armed kill
  shows that a commit reaches the store once, and an armed read failure shows that a source read stopped at the
  wrapper. The rig's own code calls neither.
- The same checks apply to failed and passing reports of the requested case and seed. Only oracle-off runs at
  seeds 0 to 63 earn witness credit. At the selected comparison seed, even outside that range, the sweep compares
  both modes' digests and witness counters and checks the oracle-on premises.
- `slot_ports` takes no worker of the adapters' family and draws nothing from its entropy, so building a slot's
  ports shifts no later worker's stream.
- `seed::below` panics at a bound of 0: a decision with no candidate is a defect of the rig.
- The tests judge that a wrapper returns an adapter's error where the in-memory adapter can produce one: a
  source read, a `deliver` and a commit. The in-memory store reads, blob calls, `ack` and `lookup` return no
  error, so no test shows a wrapper forwarding one from them.

### The scripted engine drops what a test supplied outside its registry locks and under `active`

The scripted engine of the wrappers' tests drops a step, a watch or a closure that a test supplied at five
points, and a script whose one capture's `Drop` calls a wrapper or the engine's own registration methods is
safe at each. The engine isolates each script it drops: one step, one watcher handle, one refused closure. Two
captures of one closure that both panic at their drop abort the test process, since the second panics during
the first one's unwind, so a test keeps one such capture to a closure:

- `nest`, `grant` and `watch` drop a refused script after the guard of its map is released, then panic. From a
  watcher they run under `active`, so a capture's wrapper call panics once, before the refusal's own panic.
- `before` runs a step with every engine lock released, so the step's captures drop as a nested call does.
- `release` takes both guards, releases both, then drops each step and the watch in an unwind boundary of its
  own and resumes the first panic after the last drop. Under `active`, two captures in separate steps whose
  wrapper calls panic give one catchable panic.
- `after` runs the watcher in an unwind boundary and drops its handle while `active` is still held, then resumes
  the watcher's panic. A watcher that released itself leaves that handle as the last one, so its captures drop
  under the guard, and a wrapper call from them panics before it takes an ordinal, a step or a grant.
- `release` and `after` keep the first payload their boundaries catch and leak each later one, so a later
  payload whose own `Drop` panics starts no unwind outside a boundary, and every remaining step and the watch
  still drop in their own boundaries. The first payload drops wherever the caller of the resumed panic drops
  it. A callback that aborts the process, or a single destructor that panics inside its own unwind, ends the
  process as it does anywhere.
- The engine's own fields drop when its last handle goes, and a capture that reaches the engine through a slot's
  `Ports` holds a handle, so no capture of a dropping engine reaches it. Dropping the engine's last handle
  without `release` runs ordinary field destruction, with no boundary between scripts.

`unused` and `seen` copy what they read and drop no value a test supplied.

### Seeds and the fault plan

The seed expansion into streams, `TOD_SEED`, and the fault plan as a pure value.

### World, slots and roles

The world, the slot context, the role core and the two call rules.

### Engine

The engine's loop, its nested steps, the oracle after each change, both phases and the verdict.

### Burst scenario, binary and seed list

The `burst` scenario, the command line, the binary and `sim/seeds.txt`.

### Tasks scenario

The `tasks` scenario and its cases.

## Tasks, ledger and gate

### Two general indexed reads and eight index entries

The record store answers the lookups of the task, ledger and gate verbs with two general reads, and no kernel verb
scans a record kind on a serving path. `RecordStore` gains two required methods with no default body, after the
four landed reads: `records_with(entry, after, limit)` returns, in key order, the records of `entry.kind()` whose
`index_entries` hold `entry` and whose key is past `after`; `records_due(index, through, after, limit)` returns the
records of `index.kind()` whose time under the index is at or before `through`, ordered by the pair of that time
and the key, past the pair `after`. The caller passes `through`, the kernel's reading of `RecordStore::now`, and
an adapter reads no clock inside the read, so the suite tests the boundary. A `records_with` cursor of another kind
follows `Key`'s order: an earlier kind starts at the first match and a later kind returns nothing. A `records_due`
cursor is the pair of the last record's `time_of` and its key, and the key's kind breaks ties only at the cursor's
time: after a key of an earlier kind the page starts at the first row at that time, and after a key of a later
kind it starts at the first row of the next time. `records_with` answers
all twelve entries, and for a time entry it returns the records at exactly that time. A record whose time moves
during a walk of `records_due` may be returned twice or not at all; a stopped handle answers both reads as a live
one does.

`IndexEntry` keeps its four variants first and gains eight, and `index_entries` stays the one definition for both
adapters: `OperationTask` (every operation, by its task), `OwnerLinkTo` (a link whose origin is `Owner`, by its
`to`), `ResultOf` (a `Verified` or `Disputed` claim, by its subject), `ChildOf` (a task with a parent),
`PendingEventTask` (a `Pending` event bound to a task), `WaitTask` (every wait, by its task), `ClaimableFrom` (a
`Pending` or `Running` task, at its `created_at` with no stored expiry, else one millisecond past the expiry, and
none at the largest expiry) and `OpenWaitDeadline` (an `Open` wait, at its deadline). `DueIndex` names the two
time-ordered entries, with `kind()` and `time_of(&Record)`, which reads the time out of `index_entries`. Both
enums stay exhaustive, so an adapter that misses a variant fails to build. The second suite function keeps its
parameters and runs the new rules through one rule function it calls, with one builder for the six equality
entries over the landed paged-read rules and a fixture of its own for the two time-ordered entries.

The SQLite adapter gains its second layout step: eight nullable columns, a time as 8 big-endian bytes so byte
order is time order, each with a partial index, written at every put. `open` refuses a store that stands below
layout 2 and holds a record, with the named reason `PopulatedOlderLayout`, before any statement that writes; an
empty older store moves, and a test-only later step still moves a populated store. No store is deployed, and a
read that silently misses the rows of an older store is the failure the refusal excludes. The kernel's six scans
take indexed reads: the dedupe of `intake` reads `event_by_delivery` for each arrival beside its in-batch set,
`intake_health` reads `pending_event_summary`, the matching of a completion to a wait is one helper over
`pending_events_by_correlation`, the park's witness and `cancel_task` read `open_waits_of_task`, and a finish
reads the task's operations through `records_with` over `OperationTask`. `scan` stays on the port for tests and
tools.

On the bundled engine the SQLite reads take three shapes the query plans showed. The two time columns take
partial indexes on `(column, key)`, so `(column, key) > (?, ?)` seeks to the cursor with no sort of a time group;
the six equality columns take single-column partial indexes. `records_with` compares the
cursor's kind as `?kind <= entry kind AND key > ?key`, binding a zero-length key for a cursor of an earlier kind,
since the row-value form `(kind, key) > (?, ?)` walks the entry's rows from the start on every page. `records_due`
maps a cursor of another kind in Rust: an earlier kind starts at the cursor's time with a zero-length key, a later
kind one millisecond past it, and a later kind at the largest time returns an empty page with no statement. The
landed entry of a source's pending events is answered by `records_with` through the landed index on
`(pending_source, pending_since)`, so each page sorts that source's pending events; the verbs read that entry
through `pending_event_summary` alone. A `records_due` cursor of a later kind at the largest time answers an empty page after the
handle's checks, so a closed handle answers `Unavailable` as every other read does.

The second layout step changes `record` and runs only on a store that holds no record, since a populated older
store is refused, so its cost stays independent of history; the measurement against the busy timeout that
"Layout steps under `user_version`" asks of the first step that changes `record` moves to the first layout step
that changes `record` on a store whose record table holds rows.

The tests of this entry stand on three further choices. The kernel's base fixture runs its kernel over the
wrapper whose `scan` panics, so every verb case fails a verb that scans, beside the one case that drives the six
verbs of the moved scans. The hooked store of the kernel's test support answers a queued failure on an indexed
read, runs a hook after one, and repeats a first page on request, each with a count of its runs, so a verb case
shows that a failed or repeated read ends its verb with `Unavailable` and no write. The bounded-restart case's
history grows every kind a later entry reads: every fifth history commit also holds an operation, an owner link,
a verified claim, a finished child and a settled wait under a task and a subject of the commit's own, 35 records
in that commit where "The kill harness and the facts it measured" states 30 for each, and the case reads the
child's waits to the entry's end beside its first page of the current task's waits. With those records in every
commit the acceptance binary took 3.95 to 4.04 seconds on the aarch64 host against 3.34 to 3.49 before them
(five and six runs, taken in turn); with every fifth commit it takes 3.53 to 3.58 seconds over six runs, and a
read that walks its kind still costs several hundred engine operations more on the larger store, against the
bound of 64. A suite walk reads its first page before any
other call on the reading handle and sizes its page budget from the store's rows only once it has read four
times the page bound plus one page, so a handle that serves an indexed read from a view that only a `scan`
refreshes fails its rule.

This entry extends four earlier ones: "The record store has four indexed reads", "One table for all kinds, with
index columns", "Layout steps under `user_version`" and "Index columns from `index_entries`". In the first of
them it replaces the sentence that a deferred read waits for the ticket of the verb that needs it: `records_due`
and every new entry but `OperationTask` land here ahead of the verbs that call them, so that the units that
follow build on one port and one layout step; a finish reads `OperationTask` now. It also replaces, in "The
reference kernel's verb bodies", the sentence on `intake`'s one scan for each chunk and the word "scan" in the
`intake_health` bullet: each plan of a chunk makes one `event_by_delivery` read for each distinct arrival key of
the chunk, and health reads `pending_event_summary`. The SQLite adapter answers that read by an index seek, and
the in-memory adapter filters the event kind, so a measure of intake names its adapter and still states the
stored event count beside its rate. The health consistency checks and the finish refusal rules stay as
recorded. It extends, in the same entry, the sentence on a row of another record variant: the kernel's two paged
walks, the pager over `records_with` and the matching helper, check that each row's key sorts past the key
before it, within a page and across pages, and a row that does not ends the verb with `Unavailable` before any
commit, so a store that repeats a page cannot hold a verb in its loop. It replaces three
published sentences of the record store's specification: one method and one layout step for each read (two
general methods arrive in one step); the bounded backfill for a later projection (a populated older store is
refused, and a backfill waits for the first deployed store); and "an index holds the working set" (five entries,
`OperationTask`, `OwnerLinkTo`, `ResultOf`, `ChildOf` and `WaitTask`, are bounded by one task's or one finding's
records and by no working set). It was weighed against one method for each lookup, which puts eight methods on a
trait that every adapter and every test store implements, and against a default body over `scan`, which lets an adapter that forgets a
read scan in silence.

### Indexed intake, wait registration and refused opens

This entry revises "Two general indexed reads and eight index entries". Intake completes every delivery lookup
for a chunk before putting its first payload. A failed lookup therefore leaves no blob from that attempt. The
in-memory store keeps an ordered set of `(delivery ID, event ID)` pairs alongside its rows. An accepted event
put updates both under the same lock, including when the delivery ID changes. A delivery lookup seeks to the
first event ID for that delivery and reads that row's current version. This avoids a history walk for each new
arrival at the cost of one index entry per event.

Wait registration accepts a first-page match immediately. For a match on a later page it starts again and
requires the same ID and version, since a single peer commit can insert events on both sides of the previous
cursor. While the wait is absent, a matching completion cannot be bound away or handled. The confirmed event
was therefore the first eligible one at the start of the confirming walk. A competing registration still
conflicts on the absent wait. The retry limit also bounds the number of walks.

For the SQLite adapter this replaces the empty-log exception in "A refusal before `FULL` reads back keeps the
close checkpoint off, and a link at the name is refused". A refused connection leaves its close checkpoint off:
the log can gain committed frames between a length check and close. Empty-log cleanup requires an exclusive
main-file lock and a fresh check of the log while that lock is held. If a peer holds the lock or has written
frames, cleanup leaves the files for SQLite.

### Lease renewal, the work queue, the wake context and a cancel that reaches the task tree

The kernel gains three verbs and widens a fourth. This entry extends "Fifteen verbs on one handle, split between
the run and the host" by three rows and "The verbs' types are plain values in `tod_core::verbs`" by three types:

| Module | Verb | Takes | Returns |
|---|---|---|---|
| `leases/` | `renew` | `&Lease` | `Lease` |
| `queue/` | `next_work` | `limit: PageLimit` | `Work` |
| `tasks/` (in `wake.rs`) | `wake_context` | `TaskId` | `WakeContext` |

| Type | Fields |
|---|---|
| `Work` | `claimable: Vec<TaskId>`, `due: Vec<DueWait>` |
| `DueWait` | `correlation_id: CorrelationId`, `offer: Settlement` |
| `WakeContext` | `task: Task`, `goal_versions: Vec<GoalVersion>`, `operations: Vec<Operation>`, `waits: Vec<Wait>`, `pending_events: Vec<EventId>` |

The three types stand beside `Lease`, with its derives, public fields, a `#[must_use] pub fn new` over every field
in field order, and no `#[non_exhaustive]`. `next_work` and `wake_context` are host verbs that take no lease and
commit nothing; `renew` takes the lease, and its commit carries the token. The provisional `WorkQueue` port stays
as it is and is wired to nothing: the first work queue is a kernel verb over the record store.

**The instant of expiry.** #1's decision 10 left open which side of the expiry a lease stands on. A lease is live
for another worker while the store's `now` is at or before the stored `lease_expires_at`, so another worker's
`claim` answers `LeaseHeld` at the expiry and is granted one millisecond past it, and `ClaimableFrom`, which holds
the expiry plus one millisecond, lists the task from that same instant. A worker's clock judges nothing.

**Renewal keeps the grant.** `renew(&lease)` reads the task, then the store's `now`, and commits one fenced put of
the task with the expiry at `now` plus `LEASE_TERM_MS`, under the version the call read; the transaction holds no
check on the task's key beside the put, since the store refuses a check on a key the transaction puts. The token
and the holder field stay as stored, also for a renewal through another worker's handle, so a call in flight
under the lease stays valid, and the call returns the lease with the same task and token and the new expiry. It
refuses in this order: an absent task `NotFound`; a `Cancelled` task `TaskCancelled`, whatever the token; an
unequal token `LeaseLost`, through the store's fence as every fenced verb has it; an equal token with no holder
`NotLeased`; a state other than `Running` `IllegalTransition`; an expiry at or past the largest time
`OutOfRange`. A refused renewal changes nothing. A renewal at an unchanged `now` still commits. A renewal sets the
expiry from a reading of the store's `now` taken after it read the task, and commits under that read's version;
the store's port has every reading of `now` that starts after a commit applied return at least every reading the
committing handle took before that commit, so a renewal never lowers an expiry that `claim` or `renew` wrote. The
verb takes no maximum with the stored expiry, so a row that another writer stored with a later expiry gets the
computed one. These two points qualify decision 4 of the specification, which says a renewal never lowers an
expiry and that a racing claim and renewal commit exactly one of the two: the first holds for expiries the kernel
wrote, and the second holds for each task version, as the next sentences state. A renewal succeeds past the expiry
while the token is current: the fence compares the token alone, and expiry by itself revokes nothing. A claim that
commits between a renewal's reads and its commit raises the token, so the renewal's commit fails the store's
fence, which the store judges before the put, and returns `LeaseLost`, unless a cancel committed after that claim
and the renewal's reread finds the task `Cancelled`. Only one put against one task version commits: where the
renewal commits first, another worker's claim retries and answers `LeaseHeld` while the renewed term is live and
may be granted once it passes, and the holder's own claim is eligible again on its retry under `claim`'s ordinary
rules. A cancel that commits between a renewal's reads and its commit also fails the renewal's fence; the
renewal then reads the task once more and answers `TaskCancelled` where it reads `Cancelled`, so a cancel wins the
answer as it wins the refusal order, and a failed reread keeps the first answer. `dispatch` keeps `LeaseLost` for
a token that was already stale at its task read, since the fence would have refused it at that instant. A
renewal moves the task's store version, so another verb under the same lease whose later check or commit still
guards the earlier version plans again from fresh reads, repeating its reads and any destination lookup, and can
end `Contended` after its attempts; a receipt that `dispatch`'s lookup found is recorded without a check of the
task version. The token the replanned verb holds stays valid. A run issues its verbs under one lease one at a
time, and `renew` alone may overlap another call under that lease, as the specification's decision 4 has it; the
host keeps that order, and the kernel does not enforce it. A renewal that raised the token, the alternative
weighed, would make every call in flight under the lease fail.

**A token-mismatch probe never applies.** Where a lease's token differs from the stored one, the fenced verbs
commit a probe to let the store's fence judge the lease. The probe now carries, after the fence, a check of the
task version that showed the mismatch, so a token that is still unequal answers `LeaseLost` from the fence, and a
token that a racing claim or cancel installed answers `Contended` with no commit applied; `renew` then reads the
task once more and answers `TaskCancelled` where it reads `Cancelled`. This amends the leases bullet of "The
reference kernel's verb bodies", which says such a verb commits the bare fence.

**The work queue is a hint.** `next_work(limit)` reads the store's `now` once and passes it to `records_due` for
both lists, each read with no cursor and bounded by `limit` (1 to 64). `claimable` holds the ids of the tasks of
`DueIndex::ClaimableFrom`, ascending by that time and then by id: a `Pending` or `Running` task with no stored
expiry from its `created_at`, one with a stored expiry from one millisecond past it, so a task woken inside its
last holder's term is listed once that term ends, a `Running` task whose lease expired whatever its waits, and a
`Waiting` task never. `due` holds the `Open` waits of
`DueIndex::OpenWaitDeadline`, ascending by deadline and then by correlation id, each with the settlement to offer
first: `Settlement::Completion` of the pending event that the matching helper finds in one page of `PageLimit::MAX`
of the correlation id's events, whatever `limit` the caller passed, else `Settlement::Timeout`. An eligible
completion behind 64 ineligible events is not listed, and the host then offers the timeout; that is a stated cost
and no safety rule, since `settle_wait` judges each offer. The verb commits nothing and grants nothing: only
`claim` grants a lease and only a settlement or a registration settles a wait.

**The wake context is a projection of the task record.** `wake_context(task)` makes one pass of reads with no
attempt loop and never calls `read`. On the path that serves a context, after its three list reads and directly
ahead of that return, it checks once, through `unchanged`, that every scope of the chain still holds the store
version it read, and answers `Contended` with nothing served where one moved; the task's rows and the lists get no
recheck. So the read sets that admit a served call held together at one instant during it, and a grant moved
between two scope loads cannot admit a read that no single instant allowed. The three `Denied(Read)` answers below
and a port error of a load or a list read return ahead of the check.
This amends decision 3 of the specification and the ticket's "One pass" line, which said the verb makes no second
check of versions, by the lead's ruling after the decision panel's vote. It returns the task; the goal version of
each scope from the task's scope to the root, through `scope_chain`; every operation of the task through
`IndexEntry::OperationTask`, ordered `Unknown`, `Dispatched`, `Intended`, `Failed`, `Confirmed` and by id inside a
state, a rank written out in `tasks/wake.rs` since `OperationState` has no order of its own; every wait through
`IndexEntry::WaitTask`, the `Open` ones first and by correlation id inside each group; and the ids of its pending
events through `IndexEntry::PendingEventTask`, ascending. Each list is paged to the end. The verb answers
`Denied(Read)` for an absent task, a scope chain that cannot be resolved, and a chain with a scope whose read set
lacks the task's compartment. The value equals a filter over the store where no commit to the task's records
completes during the call; a kernel handle keeps no context between calls.

**One cancel reaches the task tree.** `cancel_task` keeps its signature and walks the subtree top down through
`IndexEntry::ChildOf`. For one node the order stays: the task's cancel commit with its token raised, then its open
waits in batches of at most `TRANSACTION_BOUND`, each batch read with no cursor. A node read `Cancelled` gets no
second task write and its waits are swept again; a node read `Done` below the root keeps its state and its waits
and the walk descends through it. A node's children are read after that node's cancel commit applied or after it
was read `Cancelled` or `Done`, so a child that finishes between the walk's read and its cancel commit stays
`Done` and the walk descends. A wait that a timeout or a completion settled before the sweep keeps its settlement,
and no operation changes. Every commit is idempotent: an error keeps the commits made, and a caller that met an
interrupted walk (`Unavailable` or `Contended`) repeats the call on a usable handle, replacing a killed one, until
it returns `Ok`, under the bound on automatic repeats stated below, when every task of the subtree is `Cancelled`
or `Done` and no wait of a cancelled task is `Open`.
That guarantee holds while every writer of a parent link attaches a child under a check of a `Running` parent's
version in the same commit and no writer moves a parent link; a direct store write that attaches or moves a child
during a walk stands outside it. An absent root (`NotFound`) and a `Done` root (`IllegalTransition`, as before)
are refused before any commit, and a repeat answers them the same way. A live node whose token already stands at
the largest value answers `OutOfRange`: that node is left unchanged, the walk stops there, the commits already
made stand, and a repeat gives the same answer until the row is repaired. A row the walk must put whose store
version has no successor in the adapter (`u64::MAX` in memory, `i64::MAX` in SQLite) cannot take its put, and
every repeat answers `Contended` until the row is repaired: a live task row that takes the cancel's put, and each
`Open` wait row of a node the walk reaches, including a node read `Cancelled`, which takes no task put while its
`Open` waits still take theirs. The token reservation keeps a token free and keeps no store version free, and a
fresh handle frees none either. `Contended` names both causes, since `attempt` treats the `Conflict` of a put at
the last version as it treats a peer's commit. So a host bounds its automatic repeats of `Contended`, keeps the root ID, and leaves
the command unacknowledged until `cancel_task` returns `Ok`; `Unavailable`, and a `Contended` that a peer's commit
caused, stay retryable on a usable handle. No verb can
make a parent cycle, so the walk keeps no visited set; the verb that creates a child task brings one, and it
creates the child under a check of a `Running` parent's version in the same commit, since the walk writes no task
row at a node it reads `Cancelled` or `Done`, so that node's version does not move, and reads each node's children
once. The order among siblings is free. This
replaces, in "The reference kernel's verb bodies", the sentence that `cancel_task` commits the task and then its
waits: it does so for each node of the tree.

**A claim leaves the last fencing token to a cancel.** `claim` refuses with `OutOfRange` a grant whose raised token
would be the largest value, so a cancel can always raise the token of a task it cancels. No kernel-created task
reaches that ceiling; the refusal closes the case where a stored token stands one below it. This extends the
paragraph on the variants `KernelError` gains in "The reference kernel's verb bodies", which lists a fencing token
at its largest value among the causes of `OutOfRange`: a claim whose raised token would be the largest value is
one more cause, and a cancel of a live task whose token already stands at the largest value is refused with
`OutOfRange` and writes nothing to that node. `IllegalTransition` also
answers a renewal of a task that is not `Running`. The sentence of that entry's cancel bullet on a `Done` task
now holds for the root alone: a `Done` descendant is passed through unchanged.

**What earlier entries now read.** The kernel holds nineteen verbs, sixteen of them with bodies (`run_tool`,
`ask_person` and `propose_change` stay `NotBuilt`), and the host's side gains `renew`, `next_work` and
`wake_context`. Counting `propose_change`, the verbs stand in seven directory modules, `queue/`
among them, and `wake_context` stands in `tasks/wake.rs`, a file of `tasks/`. `next_work` and `wake_context` are
host verbs; `renew` is a worker verb that takes the lease, so `dispatch` is no longer the only verb of the host's
side of the table that names a lease. "Six asserted refusals and `NotBuilt`" gains `renew`'s `TaskCancelled`,
checked before the fence and again by the reread after a fenced commit, and `LeaseLost`, through the fence, and
`wake_context`'s `Denied(Read)`. `LEASE_TERM_MS` bounds a renewal's term as it bounds a claim's. The sentence of
the leases bullet that bounds a rival's wait after a wake by `LEASE_TERM_MS` after the last claim now reads by the
latest stored expiry: a rival's claim answers `LeaseHeld` at that expiry and is granted one millisecond past it,
and that expiry comes from the last claim or the last renewal before the park, while the holder's own claim is
granted at once.

**The kernel forbids unsafe code.** `crates/tod-kernel/src/lib.rs` carries `#![forbid(unsafe_code)]`, as "The
core forbids unsafe code" promised with the kernel's first code.

**What the probe of the graded cases added.** Planted defects that the five cases let pass led to these choices.
The tree case gives its `Done` node an `Open` wait through a registration under the finishing lease that a hook
places inside the finish's commit, the overlap that the specification's decision 6 names as unseen by a finish, so
no finish is planned over an `Open` wait and the case shows that the walk leaves that wait as it is. Every seed's
tree gives the node that a killed cancel left `Cancelled` two live children, one `Pending` and one parked in seeded
order, and the hooked walk reaches a node three levels down through the child that finishes inside it. The due case
reaches the matching read's one page, which the ticket listed as not reached: with 63 events of another task ahead
of it the eligible completion is offered, and with 64 the timeout. The wake case narrows each scope of the chain in
turn, and moves each scope's row once after both scope loads, which answers `Contended`. The kernel's verb test of
a cancel at the last token adds a live child at that token under a live root: the call answers `OutOfRange` with
the root's commit kept and the child and its own child unchanged. A further verb test fails each indexed read of
`next_work`, `wake_context` and the tree cancel in turn: the call answers `Unavailable`, the two polls leave the
store equal, and the repeat answers `Ok`. The cases place no failed point read and no failed read of the store's
clock inside these verbs, since the shared support holds a fault for indexed reads alone.

**What the mutation runs added.** cargo-mutants over `tod-kernel` whole left four mutants alive, none on a line
of this change: an emptied `Display for KernelError`, the arm `CommitError::Invalid` deleted in `commit_error`,
`!=` read as `==` in `plan_effect`, and the version guard of a repeated `register_wait` read as `true`. Four verb
tests in `crates/tod-kernel/tests/verbs.rs` hold them. One pins the text of each `KernelError`. One parks with
more new waits than the transaction bound holds: the step answers `TooLarge` and writes nothing. One rewords an
operation through `request_effect` and through a step: the later wording replaces the payload while the
operation is `Intended`, and an operation past its dispatch mark keeps its row and its version, with no payload
put for the dropped wording. One repeats a registration inside which a peer's cancel or claim raises the token:
the call checks its lease again and answers `LeaseLost`, as every fenced verb other than `renew` and `dispatch`
answers a cancel that overtook it. The runs take `--test-tool=nextest` on the command line, because this branch
holds no cargo-mutants configuration file and the baseline under `cargo test` is red in `tod-core`'s sealed
binary.

### Pending event IDs of any compartment, the task row in the wake check, and replay of tree cancellation

This entry amends the wake-context rule in "Lease renewal, the work queue, the wake context and a cancel that
reaches the task tree" on two points. First, by the lead's ruling, the pending list holds the id of each pending
event bound to the task, whatever the event's compartment. Intake stores the source cursor's compartment on each
event, a listed id grants no read, and `read` judges the event when the run asks for it. The check of a binding
against the task's compartment belongs to package 2's durable intake, which issue 52 places out of this
increment's scope, so `wake_context` keeps the three causes of `Denied(Read)` and a binding fault leaves the task
wakeable. Second, the one version check also covers the task row whose scope chose the chain, as `read`'s check
covers its actor's task row.

The check runs on one path, the one that serves a context, and stands after the three list reads. The code's
order is: the task's load, which answers `Denied(Read)` for an absent task; the scope chain's loads, which answer
`Denied(Read)` for a chain that cannot be resolved; the grant check over the loaded chain, which answers
`Denied(Read)` for a scope whose read set lacks the task's compartment; the operation, wait and pending-event
lists through `IndexEntry::OperationTask`, `IndexEntry::WaitTask` and `IndexEntry::PendingEventTask`; then one
pass of `unchanged` over the task row and each scope of the chain, which answers `Contended` where a version
moved; then the served context. A port error of a load or a list read returns where it meets the call. So the
three `Denied(Read)` answers and every port error return ahead of the check: a denial rests on the rows as each
load read them, and a repeat judges the rows as they then stand. On the serving path, a commit to the task row or
to a scope of the chain that lands between that row's load and its recheck (a renewal, a claim, a step, a write
that moves the task to another scope, or a put that only raises the store version) answers `Contended` with
nothing served, and the caller repeats the call. Matching versions show that those rows held their loaded
versions together at one instant during the call, since every load precedes every recheck; a commit that lands
after a row's recheck stays outside the answer, and the lists get no recheck. This entry holds the rule in full,
since the method's rustdoc is withdrawn. The earlier entry's words "the task's rows and the lists get no recheck" now read "the lists get no recheck".

The same entry's cancellation guarantee requires the caller to retain the root ID and replay the command after an
interruption. `next_work` reports claimable tasks and due waits; it does not discover unfinished cancellation
commands. A host that acknowledges durable cancellation requests must retain the command until `cancel_task`
returns `Ok`, and keeps it retained and unacknowledged when its automatic repeats stop at their bound, as for an
`Open` wait row or a task row at the store's last version. Resuming from the ordinary work queue alone does not
provide that guarantee.

The tree case supersedes the earlier fixture description: it finishes the task under its lease, then places the
open wait directly in the store. The case checks how cancellation treats that stored state without requiring two
overlapping calls under the same lease.
