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
`rustversion`), and 9 across every target (`cpufeatures` and `libc` join on others). Each is licensed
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
the more significant part; inside one millisecond the order is the draw's. A time past the 48-bit range (after
the year 10889) takes the largest prefix rather than wrapping, so the order never runs backwards. `to_bytes`
gives the 16 bytes most significant first, so byte order equals id order. `CompartmentId` holds the id of the
scope that bounds it.

The small value types hold a private number and are ordered where a later ticket compares them: `Timestamp`
(milliseconds since the epoch), `Cost` (billionths of a dollar), `Budget` (a cap in `Cost`), the three counters
`FencingToken` (from 0, before the first grant), `GoalVersion` (from 1) and `SchemaVersion` (from 1), and
`Position` (opaque to the kernel). The counters share one definition: `INITIAL` is the first value, `new`
refuses a value below it, and `successor` returns `None` at the largest value instead of wrapping, so a
successor is always greater. `Position::START` stands before the first delivery and alone holds 0, and
`Position::new` refuses 0, so an adapter numbers its deliveries from 1 and no delivery can equal the start.

### Labels are short lowercase names; text types are opaque bounded text

The five kind labels (`EventKind`, `TraceKind`, `SubjectKind`, `LinkKind`, `EffectKind`) are open sets behind one
definition in `crates/tod-core/src/records/text.rs`. `Kind::new(text)` accepts 1 to 64 bytes, each a lowercase
ASCII letter, a digit, `_`, `-` or `.`, and refuses anything else with `TextError::Empty`, `TooLong` or
`BadLabelByte`. Keeping labels to ASCII makes the lowercase rule exact and leaves no two spellings of one label.
64 bytes holds a dotted name such as `ci.build_failed` with room to spare.

The bounded text types stand behind a second definition. Each is opaque UTF-8 text of 1 to `MAX_LEN` bytes,
compared byte for byte with no normalization; `new` refuses empty text and text over the bound. A
`DestinationId` or a `SourceId` is therefore matched by its exact bytes: `tracker` and `Tracker` are two
destinations with two operation ids, and an adapter resolves the exact text it is given. Empty text is
refused because every one of them names or states something, and an empty name is a defect upstream. The
bounds, in bytes: 256 for the names and versions (`SourceId`, `DeliveryKey`, `DestinationId`, `ModelVersion`,
`InstructionVersion`, `CommitId`, `Alias`), which holds any commit hash, model name or path-like key; 1,024 for a
`Receipt`, a destination's own reference; 2,048 for a `Locator`, the address of bytes that can be fetched again,
which holds a long URL; 4,096 for a `Statement`, a claim's text. Two types join the ticket's list: `DeliveryKey`, the
source's own key that `DeliveryId` pairs with its `SourceId`, and `Locator`, the pointer half of `PayloadRef`.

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

### What the other supporting values hold

`Serves` is `Goal` or `Finding(SubjectId)`. `EvidenceRef` is an `Event`, a `Trace` entry or a `Blob` by hash.
`PayloadRef` is `Stored(ContentHash)`, a blob of the blob store, or `Fetchable { locator, hash }`, bytes held
elsewhere with the hash that a fetch is checked against. `Authority` holds a read set of compartments and a
publish set of destinations as ordered sets, built from `Authority::empty()` by `with_read` and `with_publish`
and read by `can_read` and `can_publish`. `IntakeFailure` holds the store's time of a failed read and the
`PortError` the read returned.

### One port error, in its own module

`PortError` stands in `crates/tod-core/src/port_error.rs`, beside `records`, because every port returns it, the
record store's reads included, so it precedes every port. It holds a `PortErrorKind` (`Unavailable`, `Refused`,
`OutcomeUnknown`, marked `#[non_exhaustive]` so an adapter's new kind is an addition) and a detail for a person
to read. `PortError::new` cuts a detail longer than 1,024 bytes at the last character boundary within the bound,
so the failure an intake cursor stores stays bounded and the constructor never fails.

### The nine records keep one plain form, frozen at the seal

`Scope`, `Event`, `Task`, `Wait`, `Operation`, `TraceEntry`, `Subject`, `Link` and `Claim` stand once each, in
`crates/tod-core/src/records/day_one.rs`, in one plain form: `pub struct Name {` on one line with no generic
parameter and no where clause, each field as `pub name: Type,` on a line of its own, nothing else inside the body,
and the derives (`Debug`, `Clone`, `PartialEq`, `Eq`) above the struct line. A field's type text is a bare type
name of the workspace, with `bool`, `Option<..>` and `Vec<..>` as the only std types, and no comma, module path or
alias. The campaign's grader reads the structs by text pattern and seals the name and the type text of every
field; after the seal a field changes only by a decision panel's ruling, and a record may gain a field only with
a default that every existing constructor assigns. Because a body holds no comment, the words on the records
stand in this file and in the specification's decision 2; the struct docs stay short. Every record holds the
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

Two records stand beside the nine, in `crates/tod-core/src/records/auxiliary.rs`, in the same plain form and
with the four common fields. `SourceCursor` (`source`, `position`, `checked_at`, `last_failure`,
`stale_after_ms`) is one record for each source: it registers the source, gives the source's events their scope
and compartment, and carries the evidence of intake health, the store's time of the last good read, the last
failed read and the staleness bound in milliseconds. `Note` (`id`, `subjects`, `sources`, `body`) is a derived,
rebuildable record that lists the records it cites by key and holds the hash of its text; it authorizes nothing
by itself, and a read of it is checked against every record it cites. The grader does not seal them; the sealed
test file freezes what it uses of them.

`Key`, in `records/key.rs`, has one variant for each of the eleven records, in the order of the nine and then
the two, and each variant holds the record's identity: its id, a `Wait`'s correlation id, and a
`SourceCursor`'s source, since a source has one cursor. `Key` derives `Ord`, so keys order by record kind in the
order of the variants and then by identity, a total order the store's scans follow. It carries no
`#[non_exhaustive]`, so a new record kind fails every match that does not handle it. A new record kind takes a new
variant at the end, so the order of the existing kinds stays as it is. It stands here because
`Note.sources` names it; `Record` and `RecordKind` come with the record store.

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
`#[allow(clippy::too_many_arguments)]`; a parameter struct would add a type for each of them that the sealed
file would also freeze. A field added later gets a default that every existing constructor assigns, so no
parameter list changes. The constructors are plain functions, not `const fn`, so such a default may be a value that only a
runtime call builds, such as a checked label. `Scope::new` builds a root scope; a delegated scope is built by
the same call and then given its `parent`, the delegator's scope, through the public field. `Claim::new` takes
`untrusted_origin` as the `bool` the field holds, `true` for a claim drawn from untrusted input.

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
an exhaustive match on `RecordKind`, so a new kind fails to build until the suite writes it.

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
suite, `conformance(first, second)`, takes two adapters built from one seed and asserts that they give one
sequence of 64 draws, with no draw repeated; the core's case also pins the published outputs for seed 0 and
shows two seeds giving two sequences.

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
and consumes nothing, so a repeated read returns the same batch. A `Batch` holds the read's `Arrival` values in
push order and the position the read reached: the last arrival's, or the position the read started after when it
returned none, so an empty read keeps the position. The kernel acknowledges through that one position, so a
batch carries no position for each arrival. An adapter crate builds its batch with `Batch::new(arrivals,
position)`, and a reader takes `arrivals()` and `position()`. `ack` is idempotent and moves the
acknowledged position only forward; an ack past the last delivery is accepted too, so the kernel acknowledges
only positions a read returned. An `Arrival` carries the source's delivery key, a kind, subjects, the raw
payload bytes and, where the source knows them, a correlation id and a task; it is built by `Arrival::new(key,
kind, subjects, payload)` with `with_correlation_id` and `with_task`, and read through accessors, so the sealed
test file builds one without a struct literal. The kernel stores the payload by its hash and never parses it.
`COMMIT_BOUND` (30) is the most events one intake commit holds; it is its own constant, apart from the store's
transaction bound, because a chunk takes one put for each event and one for the cursor, and 30 keeps a chunk
under half of 64.

`InMemoryIntake` keeps a log for each source. A source needs no registration at the adapter: one with no push
reads as an empty log at `Position::START`, and `acked` returns the start for it, since the kernel registers a
source by a store commit of its cursor. `push(source, arrival)` appends a delivery and returns its position,
numbered from 1; a repeat is a second push under the same key and a second delivery. `fail_next_reads(source,
n)` makes the next `n` reads of that source fail as `Unavailable` and change nothing. `acked(source)` gives the
highest acknowledged position and `delivered_through(source, position)` the delivery keys at or before a
position, in push order. The adapter models no failed acknowledgement. The suite, `conformance(intake, push,
run)`, pushes five arrivals and a repeat through the caller's `push` into a source it names from `run`, and
asserts the four rules of the port: reads after a position in order, an empty read that keeps the position, an
acknowledged delivery that is not returned again, and, with the ways around them, the bound `max`, a read that
consumes nothing and an earlier ack that moves nothing back. A failed read needs the in-memory control, so the
core's case asserts that it changes nothing, with the three controls and an unregistered source.

### The destination is keyed by the operation id

`Destination`, in `crates/tod-core/src/ports/destination.rs`, has `deliver(&Operation, payload)`, which returns
the write's `Receipt`, and `lookup(&Operation)`, which returns the receipt of the write held under the
operation's id or `None`. Both key on `Operation.id`, the digest of what the action is and where it goes, so a
resend after a crash, a lost response or a takeover lands on the same key as the first send: a destination holds
at most one write for each id, and a second delivery returns the first write's receipt (I2). `lookup` lets a
successor learn whether a write landed before it sends again, from the operation record alone. `deliver`
receives the whole record so that an adapter reads the destination's name and the id together.

`InMemoryDestination` serves every `DestinationId`: it keeps the first write for each id with its payload bytes
and its receipt, and names the `n`-th write it holds `receipt-<n>`, so a receipt depends only on the writes held,
and never on a clock or on entropy. `lose_next_response()` and `drop_next_request()` each arm one shot that the
next `deliver` call consumes, both together when both are armed. A lost response keeps the write; a dropped
request keeps nothing and wins over a lost response armed beside it. Both return the same error, kind
`OutcomeUnknown` with one detail, so the kernel cannot tell them apart, and `lookup` is never affected.
`sends(destination)` lists the operation id of every `deliver` call to that destination in call order, lost and
dropped ones included, and no `lookup`; `writes(destination)` lists the `Write` values it holds, one for each id,
in the order they landed, each read through `operation_id()`, `payload()` and `receipt()`. The adapter models no
failed lookup, definite refusal or double delivery. The suite, `conformance(destination, to, run)`, delivers to
the caller's destination `to` under ids it derives from `run`, each operation carrying the hash of the bytes it
delivers, and asserts the port's rules: one key delivered twice holds one write and one receipt, lookup finds
it, an unsent key is absent, and two keys hold two receipts. A lost response needs the in-memory control, so the
core's case asserts that it still holds the write, with the dropped request, both shots at once, a shot on an id
that already holds a write, `lookup` with a shot armed, and the two lists.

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
  `WorkerId` and nothing else, so a handle has no place to keep a grant, a lease or a cursor between calls, and
  two workers share the store and nothing else (I4, I6).

A worker's entropy stream is a function of the seed and the ordinal of its `worker()` call: the `n`-th call on
any value built from one `new` (the first worker is ordinal 0) seeds SplitMix64 with `seed + n * S` modulo
2^64, where `S` is SplitMix64's increment `g` times 2^32. The `j`-th state of stream `n` is then
`seed + g * (n * 2^32 + j)`; `g` is odd, so multiplying by it is a bijection modulo 2^64, and two streams never
share a state while each takes fewer than 2^32 steps (2^31 draws) and fewer than 2^32 workers exist. SplitMix64's
output is a bijection of its state, and a minted id keeps the low 80 bits of a draw, the draw's second output
whole among them, so two workers that mint in one millisecond mint different ids within those bounds, for
certain. The wiring names the increment as `SPLIT_MIX_INCREMENT`, a copy of the one `InMemoryEntropy` adds, and a
unit test ties the two: a seed two increments ahead gives the second draw of the first seed. The ordinals are counted on the shared
family, so one seed and one order of `worker()` calls replay every worker's ids.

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
carries its token; the host's verbs take none, so a receipt, a reconcile, a settlement, intake, `bind` and a
cancel land whoever holds the task. A verb takes a lease by reference and a request by value, and a kernel
handle keeps nothing between calls. `read` returns the record without its store version, because the gate
admits a record and the version is the store's concern.

At M0 every body returns `KernelError::NotBuilt` and writes nothing; a unit test of `tod-kernel` calls all
fifteen on the in-memory ports and finds the store empty, no commit counted and no send. The bodies read neither
field of `Kernel` nor any parameter, so the struct carries `#[expect(dead_code)]` and each module's `impl` block
`#[expect(unused_variables)]`, each with its reason. An `expect` warns once its lint no longer fires, so the
reference kernel removes each one as its bodies read the fields and the parameters.
`tod-kernel` depends on `tod-core` alone, and no file under `crates/tod-core/src/` names the kernel (C2).

### Six asserted refusals and `NotBuilt`

`KernelError` holds `NotBuilt` and the six variants the sealed invariant file asserts: `Denied(DenialKind)`, with
`DenialKind::Read` or `Publish`, `LeaseLost`, `LeaseHeld`, `TaskCancelled`, `OutcomeUnknown` and
`SourceUnreadable`. Each is a unit variant but `Denied`, so the sealed file compares a result with `assert_eq!`
against the exact variant. Both enums derive `Debug`, `Clone`, `PartialEq` and `Eq` and carry
`#[non_exhaustive]`, so the reference kernel adds the variants its bodies need for other failures, such as a
store that is unavailable, as additions. `KernelError` implements `Display` and `std::error::Error`.
`NotBuilt` satisfies no assertion of the sealed file, which asserts exact refusals, so every case fails by an
assertion at M0.

### `bind` returns an optional task id

The table of decision 8 gives `bind` a task id, and the text under it has an event that stays unbound: an event
with a correlation id and no registered wait stays `Pending` and starts no task. `Option<TaskId>` states both:
`Some` for the task the event is bound to, `None` for an event that stays unbound.

### The verbs' types are plain values in `tod_core::verbs`

The request and outcome types stand in `crates/tod-core/src/verbs.rs`, declared in the crate root, since the
kernel and every later crate build them and the sealed file reads them. Each is a plain struct or enum with
public fields, as the records are; each struct has `new`, which takes every field in field order, `Lease`
included, so the sealed file builds a value without a struct literal, and a field added later gets a default
that `new` assigns. All derive `Debug`, `Clone`, `PartialEq` and `Eq`. `HealthState` and `SettleOutcome` carry
`#[non_exhaustive]`; the others stay exhaustive.

| Type | Fields or variants |
|---|---|
| `Lease` | `task: TaskId`, `token: FencingToken`, `expires_at: Timestamp` |
| `Step` | `handled: Vec<EventId>`, `waits: Vec<WaitRequest>`, `effects: Vec<EffectRequest>`, `then: StepEnd` |
| `StepEnd` | `Continue`, `Park` (into `Waiting`), `Finish` (as `Done`) |
| `WaitRequest` | `correlation_id`, `trigger`, `deadline: Timestamp`, `cancel_rule`, the `Wait` record's fields beyond the task |
| `Settlement` | `Completion(EventId)`, `Timeout` |
| `SettleOutcome` | `Settled`, `AlreadySettled(WaitState)` with the stored state, `NotRegistered` |
| `ToolRequest` | `input: Vec<u8>` |
| `EffectRequest` | `kind: EffectKind`, `destination: DestinationId`, `payload: Vec<u8>` |
| `Question` | `text: Statement` |
| `IntakeHealth` | `state: HealthState`, `position`, `checked_at`, `last_failure`, `pending: usize`, `oldest_pending_at` |
| `HealthState` | `Stale`, `Unreadable`, `Busy`, `Quiet` |
| `IntakeOutcome` | `stored: Vec<EventId>`, `duplicates: usize`, `position: Position` |

`IntakeHealth` carries the five values of evidence of decision 8: the stored position, the store time of the last
good check, the last failed read, the count of the source's pending events and the oldest `created_at` among them.
`IntakeOutcome` lists the events one call stored, counts the deliveries it found already stored and gives the
position its last commit stored. The two counts are `usize`, as `max`, the length of `stored` and the bounds are,
so a case compares them with no conversion. `commit_step` returns `()`, as decision 8's table gives it: the ids of
the waits and operations a step creates are read through the store, scanned by task. `Settlement` is the second
input of `settle_wait`, a completion event or the deadline; the timeout is judged by the store's clock, so it
carries no time. A `ToolRequest` carries the tool call as bytes in the runner's own encoding, as an arrival carries
its payload, and a `Question` its text as a `Statement`, the core's bounded text of 4,096 bytes; both verbs stay
`NotBuilt` through the reference kernel, and a later package that builds them adds the fields it needs with
defaults.

The module also holds two of the four bounds of decision 6, each a public constant the sealed file reads:
`LEASE_TERM_MS` (30,000, the lease term in milliseconds of the store's clock) and `NOTE_CHAIN_DEPTH` (8, the
citations a read follows from the note it reads). The other two stand with their ports, `TRANSACTION_BOUND` in
the record store's file and `COMMIT_BOUND` in the intake's. The lease term is a count of milliseconds, as
`SourceCursor.stale_after_ms` is, because every stored time is a `Timestamp` in milliseconds.

## Invariant tests

### One sealed file tests against the contract alone

`crates/tod-core/tests/invariants.rs` holds every invariant case, each named under `invariant::i1::` to
`invariant::i6::`, and it is the one file of the workspace that matches `crates/*/tests/invariants*.rs` or
`tests/invariants*.rs`. The campaign seals its digest, and the next milestone needs it to pass as sealed, so it
states the contract and nothing beyond it. It names a closed list: `InMemoryPorts` and its controls, `Kernel` and
its verbs, the record store's `Key`, `Record`, `RecordKind`, `Transaction` and `Expect`, the constructors of the
records it may build (scopes, source cursors, subjects, arrivals), the `Authority` builders, the request and
outcome types, the four bound constants and six refusals of `KernelError`. It builds no event, wait, operation or
task; tasks come from `intake` and `bind`. It writes no struct literal of a workspace type, reads no `.0`,
matches no `#[non_exhaustive]` enum and reads the other enums by `==`, `matches!` or a partial match, so a field,
a variant or a port method added later leaves it compiling.

Every assertion on stored state reads through an observer store handle that the run leaves alive, the
destination's `writes`, `sends` and `lookup`, the intake's `acked` and `delivered_through`, and the blob store's
`get`; expected values are written in the file. Each verb result is asserted where the call is made, through one
helper, `Call`, whose message names the case, the seed, the run and the call, and a refusal is asserted by its
exact variant, so `NotBuilt` meets no assertion and every case fails at its first verb call at M0. `intake` is
judged against what each call consumed, read through `delivered_through`: one stored event for each delivery key
the call consumed that no earlier event holds, and every other delivery it consumed counted as a duplicate.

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
verb result, its end state and at least one commit for each writing verb call. In a kill run the killable
worker's store handle refuses every commit after its first `k`; the worker stops at its first error, its results
stand unasserted, and the sweep asserts that the kill refused a commit. The case then chooses its branch from
what the observer reads and hands a fresh worker with a fresh kernel only ids the observer read. A kill run's end
state is compared by fixture keys with values written in the file. Every takeover goes through one helper: where
the task has a holder, the store's clock moves one millisecond past the stored expiry, and the successor claims.
The sweep covers every commit boundary the store's kill models, and choosing the branch by observation keeps the
file independent of how many commits a kernel makes.

### A new gate starts in observe mode

`.config/nextest.toml` sets `default-filter = 'not binary_id(=tod-core::invariants)'` under `[profile.default]`,
so `cargo nextest run --workspace` reports the cases of the `invariants` test binary as skipped and the local
gate passes at M0. `cargo test -p tod-core` builds and runs every case, and the campaign's grader reads them that
way. A new gate starts in observe mode and enforces later: the reference kernel's change removes the line, and
from then on the default run enforces the cases. The setting needs cargo-nextest 0.9.77 or later; the build host
runs 0.9.152.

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
