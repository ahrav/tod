# The ids, the run and the payload of an entry a verb writes
Area: Records

The entries that `bind` and an outcome's commit write ("The verbs write a task's first trace entry and an
outcome's entries", `205-the-verbs-write-a-task-s-first-trace-entry-and-an-outcome-s.md`) take every field from
one private module of the kernel, `entries`. Its ids are derived, so any kernel handle computes the key of the
first entry that an outcome's entries cite from the operation's `task`, and a later build's handle must compute
the same keys. This entry fixes the framing. It is F3, F4 and F7 of specification #196.

## The derived ids

The id of an entry a verb writes is `TraceId::mint(t, d)`:

- `t` is the time part of the entry's task id: the first six bytes of `TaskId::to_bytes` as big-endian
  milliseconds.
- `d` is the first 16 bytes, read as one big-endian number, of the BLAKE3 digest (the core's `ContentHasher`) of
  the version byte `1` and then three fields, each as its length in 8 little-endian bytes and its bytes: the
  role's text, the task id's 16 bytes, and the operation id's 32 bytes, which are empty for a task's first entry.
  `mint` keeps the low 80 bits of `d`, as the alert's note id reads its digest.

The roles are a closed set of five, each with its text: a task's first entry `first`, a receipt `receipt`, an
operation that entered `Unknown` `unknown`, one that entered `Failed` `failed`, and an attempt left open
`left-open`. A code is no input of an id. Each role's move happens at most once in an operation's life, and an
operation's task is fixed once it is marked, so one stored fact has one proposed key and no history of the verbs
puts one fact's key twice. Two distinct facts propose one key only where the 80 digest bits an id keeps collide
at the task's millisecond. A run picks the effect kinds of its task's operations, so a search of about 2^40 kinds
finds, with fair odds, some pair of that task's operations whose entries share a key; it gives no means to reach
a chosen key of another task faster than the odds of an 80-bit match. The second outcome over such a key ends
`Contended`, as W8 of the entry on the verbs' commits states for a filled key, for as long as that outcome keeps
proposing it. The function, `entry_id` over the helper `derive` in the kernel's module `entries`, is private to
the kernel and adds no public name.

**The host run.** `run` on each such entry is the task's host run, `host_run` of the same module: `RunId::mint(t,
d)` over the same framing with the role text `host-run`, the task id's 16 bytes and an empty third field. Every
kernel step of one task holds one run value. A model run's id is minted by the host from entropy, and both share
one `RunId` space: they differ by that minting, and `begin_run` takes the run id its caller gives. Each entry that
`bind` and an outcome's commit write holds the task's host run as `run`, and the entries of the model path hold
their model run. That sentence, what `payload_ref` and `trace` hold on these entries and the payload rule stand in
this entry alone, under "The other fields" below, and the rustdoc of `TraceEntry` keeps W1 to W7 in the words of
ticket 190.

**Known answers.** For the task id `01a3185c500000000000000000007a5c` (`TaskId::mint` at 1,800,000,000,000 ms
with the draw `0x7a5c`) and the operation id `OperationId::derive` of the compartment of the scope
`ScopeId::mint(1,800,000,000,000 ms, 0x5c0e)`, that task, `Serves::Goal`, the effect kind `comment` and the
destination `tracker`, the unit case `entries::tests::the_derived_ids_keep_their_known_answers` holds:

| Role | Id |
|---|---|
| `first` | `01a3185c500093a93fd61d6bdaf3a12b` |
| `receipt` | `01a3185c50000cc0fd5f46dc2cb18499` |
| `unknown` | `01a3185c50005ecdcc38cafd5450e997` |
| `failed` | `01a3185c5000851cc8f19fa0f07c06d4` |
| `left-open` | `01a3185c50009a516a56db7a2232ae86` |
| `host-run` (a `RunId`) | `01a3185c50000bfcf2aae1b8b866141e` |

The digest input of the `first` role is the 46 bytes `01`, `05 00 00 00 00 00 00 00`, `66 69 72 73 74`
("first"), `10 00 00 00 00 00 00 00`, `01 a3 18 5c 50 00 00 00 00 00 00 00 00 00 7a 5c` and
`00 00 00 00 00 00 00 00`. Each id's first twelve digits are the task id's. The same unit case hashes these 46
bytes and compares the digest's bytes 6 to 15 with the `first` id's, and it reads the ids and the runs of the
entries that `put_first` and `put_outcome` put for every answer and for an attempt left open against the table.

**Beside the run entries of the model path.** The core's `trace::run_entry_id` (ticket 80) derives the id of a
run's entry in the same framing: the version byte `1`, then the label's text, the run id's 16 bytes and the
position as 8 little-endian bytes, each behind its 8-byte length. Its third field holds 8 bytes; the third field
here holds 32 bytes or none. So the two derivations never hash the same bytes, as long as the two version bytes
stay paired with their framings; their ids share one `TraceId` space and meet only where 80 digest bits collide at
one millisecond. The two functions share no code: the core's trace file and the kernel's trace module
keep every line. This answers, for the entries a verb writes, the question that "A model request is a trace
entry whose payload is a manifest" (`39-a-model-request-is-a-trace-entry-whose-payload-is-a-manifest.md`) left
open on whether an entry's id is a function of its content: a verb's entry is keyed by its role, its task and
its operation.

## The other fields

| Field | Value |
|---|---|
| `task`, `scope`, `compartment` | the new task's on a first entry; the operation's own on an outcome's entry |
| `run` | the task's host run |
| `kind` | `bind`, `receipt` or `send` |
| `payload_ref` | `Stored` with the hash of no bytes |
| `created_at` | the store's clock: the reading `bind` already takes for the task; one reading in each planning pass of an outcome's commit |
| `cost` | zero |
| `cause` | the event's key on a first entry; the key of the task's first entry on an outcome's entry |
| `inputs` | none on a first entry; the operation's key on an outcome's entry |
| `outcome` | `Completed`, or `Failed` with a class and a code |
| `trace`, `started_at`, `ended_at`, `component`, `model_version`, `instruction_version` | absent |

**The payload rule.** A `Stored` payload reference names a blob that stands in the entry's compartment. For these
entries that blob is the blob of no bytes. Whoever sets up a compartment, by storing its first scope or source
cursor, stores that blob there once, before a verb writes an entry in it; no verb puts it, so no verb gains a port
call. The workspace holds no host that serves a run yet, so in this increment the case
`a_model_request_over_a_verb_s_entries_needs_the_blob_of_no_bytes` of `crates/tod-kernel/tests/verbs.rs` makes
the put through the test support's blob store handle, the wired world of the runner adapter's
tests (`World::new` of `crates/tod-runner-child/tests/support/world.rs`) makes it behind its two
fixture rows, and the first deployment's ticket owes it beside its call
of the connections writer of #189. The limit until then: a store whose compartments were set up without the blob
refuses a model request whose manifest lists a verb's entry as a part (`TraceError::MissingPart`), and refuses
nothing else. The package's measure drivers, its `pause` command and the fixtures of the sealed files and of the
test of invariant 11 set up compartments, put no such blob and stay as they are; nothing there reads an entry's
payload.

No entry holds an operation's payload hash or its event's. For an operation sent to `owner` the stored hash
names the envelope that "The message rule" (`137-the-message-rule.md`) defines, which a run must not learn
through a view, so an entry that held it would carry that hash into every manifest that lists the entry.

## The clock of `started_at` and `ended_at`

`started_at` and `ended_at` read the record store's clock, the clock of `created_at`, of a lease's expiry and of
a wait's deadline. "What the level 2 fields of Event and TraceEntry mean"
(`190-what-the-level-2-fields-of-event-and-traceentry-mean.md`) left their clock to be fixed before the first
writer sets one; this fixes it. No writer of this increment sets either, and a worker's clock dates no entry.

## How this increment reads W1 to W7

W1 to W7 stand as the entry of ticket 190 above states them. Where they leave a choice, this increment reads them
so:

- W2 and W3 bind the entries that verbs write. The two host calls of the kernel's trace module and the model
  call path of ticket 80 are no verbs in that sense.
- An entry cites a record that an earlier commit stored, or, for a first entry, the event its own commit puts
  again.
- W3 gives way for a task that no verb made: its outcomes' entries cite a first entry that is not stored. An
  entry that a put outside the verbs stores at that key proves no provenance.
- W6 asks one entry for each fact, so an operation left `Dispatched` that a send again turns `Unknown` has two:
  the entry of its unknown outcome and the entry of the attempt left open.
- Any stored outcome settles an attempt left open, `Unknown` among them.
- "The operation's task" is the operation's `task` when the outcome commits.
