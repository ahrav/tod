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
the store's clock. `mint` returns `Option`: a time past the 48-bit range (after the year 10889) has no prefix
that keeps the order, so it gives `None` and every id that exists sorts by its time. `to_bytes` gives the 16
bytes most significant first, so byte order equals id order. `CompartmentId` holds the id of the scope that
bounds it.

### Small values: time, money, counters and positions

The small value types hold a private number and are ordered where a later ticket compares them: `Timestamp`
(milliseconds since the epoch), `Cost` (billionths of a dollar), `Budget` (a cap in `Cost`), the three counters
`FencingToken` (from 0, before the first grant), `GoalVersion` (from 1) and `SchemaVersion` (from 1), and
`Position` (opaque to the kernel). The counters share one definition: `INITIAL` is the first value, `new`
refuses a value below it, and `successor` returns `None` at the largest value instead of wrapping, so a
successor is always greater. `FencingToken::new` therefore accepts every value; the shared `Option` keeps one
definition for the three. The type keeps no history: a stored counter rises because the writers that the
specification names (claim and cancel for the token, revocation for the goal version) store the successor
under the version they read. `Position::START` stands before the first delivery and alone holds 0, and
`Position::new` refuses 0, so an adapter numbers its deliveries from 1 and no delivery can equal the start; a
store that reads back the number 0 decodes it as `START`.

### Labels are short lowercase names; text types are opaque bounded text

The five kind labels (`EventKind`, `TraceKind`, `SubjectKind`, `LinkKind`, `EffectKind`) are open sets behind one
definition in `crates/tod-core/src/records/text.rs`. `Kind::new(text)` accepts 1 to 64 bytes, each a lowercase
ASCII letter, a digit, `_`, `-` or `.`, and refuses anything else with `TextError::Empty`, `TooLong` or
`BadLabelByte`. Keeping labels to ASCII makes the lowercase rule exact, with no case or Unicode variants of one
label. Labels compare byte for byte, so `add-comment` and `add_comment` are two labels with two operation ids.
64 bytes holds a dotted name such as `ci.build_failed` with room to spare.

The bounded text types stand behind a second definition. Each is opaque UTF-8 text of 1 to `MAX_LEN` bytes,
compared byte for byte with no normalization; `new` refuses empty text and text over the bound. A
`DestinationId` or a `SourceId` is therefore matched by its exact bytes: `tracker` and `Tracker` are two
destinations with two operation ids, and an adapter resolves the exact text it is given. Empty text is
refused because every one of them names or states something, and an empty name is a defect upstream. The
bounds, in bytes: 256 for the names and versions (`SourceId`, `DeliveryKey`, `DestinationId`, `ModelVersion`,
`InstructionVersion`, `CommitId`, `Alias`), which holds a commit hash, a model name or a short key; 1,024 for a
`Receipt`, a destination's own reference; 2,048 for a `Locator`, the address of bytes that can be fetched again,
which holds a long URL; 4,096 for a `Statement`, a claim's text. A longer value is refused. An adapter whose
native key or reference can exceed its bound maps it to a value within the bound, keeps distinct native values
distinct and uses the same mapping for delivery and lookup; it never truncates, since a cut would merge distinct
deliveries under `DeliveryId` dedupe. The mapping is the adapter ticket's to choose. Two types join the ticket's
list: `DeliveryKey`, the source's own key that `DeliveryId` pairs with its `SourceId`, and `Locator`, the pointer
half of `PayloadRef`.

### The state enums stay closed

The closed enums `WaitState`, `OperationState`, `ClaimState`, `TaskState`, `EventStatus` and `Origin`, and the
one-variant `Trigger` (`CompletionEvent`) and `CancelRule` (`WithTask`), stay exhaustive, so a new state fails
every match that does not handle it.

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
existing id, and while the operation is `Intended` it replaces its payload. A caller that means a second action
on the same destination names it with a distinct `EffectKind`. `Serves::Goal` carries no scope, as the
specification fixes it, so the tasks of every scope inside one compartment that serve the goal share one id for
each kind and destination; a child scope inside its parent's compartment acts on the destination as one with its
parent. `digest_follows_the_recorded_encoding` pins that rule: the `Goal` field is the tag byte 0 alone, and no
scope id enters the digest beside the compartment's. Whether goal actions should be
apart per scope is a question for the lead, since it needs a fifth input. A later encoding version lands only
with a rule that finds the operations stored under version 1 ids, since a new version gives every action a new
id and a resend under it would bypass the destination's dedupe.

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

`PortError` stands in `crates/tod-core/src/port_error.rs`, beside `records`, because every port returns it, the
record store's reads included, so it precedes every port. It holds a `PortErrorKind` and a detail for a person
to read. Each kind is defined by the call's effect: `Unavailable`, the call took no effect because the port was
not reached or declined it on a condition that can pass, such as a rate limit; `Refused`, the port rejected the
call definitively and it took no effect; `OutcomeUnknown`, the call may or may not have taken effect, as after a
lost response, a dropped request or a response that fails validation. The kind is `#[non_exhaustive]`, so the
core can add a kind without breaking a match in another crate. A caller outside the core treats a kind it does
not know as `OutcomeUnknown` on a call that writes, which keeps an unknown kind out of `Failed` (I2), and as a
failed read on a read. `PortError::new` keeps a detail of up to 1,024 bytes whole and cuts a longer one at a
character boundary, ending it with `\u{2026}` within the bound, so the failure an intake cursor stores stays
bounded, a reader sees the cut, and the constructor never fails. `Display` writes the kind as a phrase
(`unavailable`, `refused`, `outcome unknown`), then `": "` and the detail where the detail is not empty, with the
detail's control characters escaped; `detail()` returns the detail as kept.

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

## Kernel verbs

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
one. The ticket that builds a measure's path names the budget it replaces and makes a measurement that is no
worse than that budget an acceptance line. A budget only tightens: a change may raise a higher-is-better budget
or lower a lower-is-better one, and no entry here moves a budget the other way.
