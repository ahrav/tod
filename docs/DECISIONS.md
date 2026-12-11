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

`PortError` stands in `crates/tod-core/src/port_error.rs`, beside `records`. Every port method returns it except
the record store's commit, whose result the record store ticket defines; the record store's reads return it,
so it precedes every port. It holds a `PortErrorKind` and a detail for a person to read. Each kind is defined
by what the adapter knows of the call's effect: `Unavailable`, the adapter knows the call took no effect,
because the port was not reached or declined it on a condition that can pass, such as a rate limit; `Refused`,
the adapter knows the call took no effect, because the port rejected it definitively; `OutcomeUnknown`, the
request may have left and no valid answer came back, as after a lost response, a dropped request, a timeout or
reset after sending, or a response that fails validation. On a read, `OutcomeUnknown` is a failed read. The
kind is `#[non_exhaustive]`, so the core can add a kind without breaking a match in another crate. A caller
outside the core that acts on a failed call treats a kind it does not know as `OutcomeUnknown` on a call that
writes, which keeps an unknown kind out of `Failed` (I2), and as a failed read on a read; a test that expects
one exact kind may still fail on any other.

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

## Ports

## Kernel verbs

## Invariant tests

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
