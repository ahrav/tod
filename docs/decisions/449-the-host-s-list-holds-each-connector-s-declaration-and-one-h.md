# The host's list holds each connector's declaration and one host function reads a source
Area: Ports

Ticket 449 adds the retention rule of the connector port, U2 of specification #444. Each connector in the host's list
has one declaration, which host code states when it registers the connector's adapter: `Durable`, `ReferenceOnly` or
`Transient` (`tod_core::retention::Retention`, with the words of #401). The declaration is an upper bound on what the
host keeps of the connector's answers; a reader may keep less. The core binds it to every answer read through that
registration, and
one function of the held answer hands a content's bytes on under `Durable` alone. One host function,
`Kernel::read_connector`, reads a source behind the task's lease, the read gate, the connection row's state and the list
entry, in that order, and keeps a complete answer by the entry's declaration: the answer whole under `Durable`, its
notice alone under `ReferenceOnly`, nothing under `Transient`. A complete answer is one whose cover is
`Whole(Unstated)`. The keep takes the first free of eight positions of the task, the connection and the resource asked,
and a complete answer read while all eight are taken is returned and not kept. The kept note and its bytes stand in "A
kept read is a note that cites its connection over a stored form of version 1"
(`449-a-kept-read-is-a-note-that-cites-its-connection-over-a-store.md`).

## The names

| Name | What it is |
|---|---|
| `Retention` | the declaration: `Durable`, `ReferenceOnly`, `Transient`; a closed enum of the core in every build |
| `Use` | where host code takes a content's bytes: `Keep`, the keep of a complete answer, and `Turn`, a model turn |
| `Withheld` | what the one function returns in place of bytes, with the public fields `declaration` and `asked` |
| `Registered` | the value made at registration: an `Arc<dyn Connector>` with its declaration, which `retention()` reads and no method changes |
| `HeldAnswer` | the answer that `Registered::read` returns, with the declaration in a private field; its readings are the answer's reference, observation time, cover, window and revision and the content's length, and it hands out no `Answer` and no `Content` |
| `HeldAnswer::bytes` | the one function |
| `Connectors` | the host's list: an ordered map from a `ConnectionId` to a `Registered` |
| `Kernel::read_connector` | the source read; "source" in the kernel's public names already means an intake source |
| `Reading` | what the source read returns: `Refused(HostRefusal)` or `Answered { held, kept, withheld }` |
| `HostRefusal` | the host's own refusal: `Gate`, `State`, `Unlisted` |

## The one function

`HeldAnswer::bytes(asked)` returns `Option<Result<&[u8], Withheld>>`: `Some(Ok(bytes))` under `Durable`,
`Some(Err(Withheld { declaration, asked }))` under `ReferenceOnly` and `Transient`, and `None` for an answer under
`Denied` or `Unavailable`, which holds no content. The three outcomes are one optional result. The debug text of
`Withheld` names the declaration and the use.

The content's bytes are a private field of `Content` in `crates/tod-core/src/retention.rs`, and the fields of
`HeldAnswer` and of `Registered` are private there too. No code outside that file builds a held answer from a
declaration and an answer, changes a bound declaration, or reads a content's bytes but through `bytes`, and no public
function of the core takes a declaration and a content from a caller. Six doc tests of the file show the six programs
that do not compile: a write of `Registered`'s `retention` field and a read of its `connector` field (E0616 each), a
struct literal of `HeldAnswer` (E0451), a write of its `retention` field and a read of its `answer` field (E0616
each), and a read of `Content.0` (E0616). Each fence names its code, as the failing blocks of
the core's identity file do, as a reader's note of the error the compiler gives: no stable toolchain checks the code on
a `compile_fail` fence, and the pinned rustdoc passes such a block on any compile error. The codes were read from
the compiler: each program, built as a binary against the core, fails with that one error alone. The pin is the twin:
each block stands beside a program that compiles and differs in the one forbidden line, in the form of the identity
file's doc tests and of RT-5, so a change elsewhere in the program that broke its compile turns the twin red; the
two field blocks of `HeldAnswer` share one twin, a read of the cover, and the two blocks of `Registered` share one, a
read of `retention()`. The
lead's reading of 21 December puts the twin in the place of the ticket's sentence that a block "is pinned once, by its
error code on its fence".

`HeldAnswer` hands out no `Answer`. `Answer` and `Content` derive `Clone` and `Connector` is a public trait, so a
reading of the whole answer would let code that holds a restricted reading clone its answer, return the clone from an
adapter of its own and register that adapter as `Durable`, which pairs a declaration with a restricted content outside
the retention file. The held answer's readings are the answer's values but its content, and the content's length,
which a case reads and which tells an empty answer from one with bytes. A content's bytes leave the held answer
through `bytes` alone. Host code that registers an adapter still states that adapter's declaration, and the control
`a_transient_connector_registered_as_durable_turns_the_scan_red` plants a wrong declaration there.

`Registered` and `HeldAnswer` write `Debug` by hand. A port's trait has no `Debug` bound, so `Registered` shows its
adapter as the fixed text `dyn Connector`; `HeldAnswer` shows the answer, whose content shows its length alone, and the
declaration. The port's `Answer` carries no declaration and the port gains no method: a `declares()` method on the port
would let an adapter state a weaker class at run time than the one registered. The core's retention file and the
port's file import from each other, as the run file and the ports already do.

The keep reads no `Registered::retention`: it learns the declaration from the `Withheld` that `bytes(Use::Keep)`
returns. The reading stands for the next ticket's question, which reads it ahead of its walk, so that ticket changes no
core file.

## The list and the wiring

`Connectors` stands beside the kernel as an argument of the host's functions, so `Kernel` keeps its two fields and its
constructor and `Ports` keeps nine fields. Two standing rules speak to the wiring. "Six ports are called at M0 and
thirteen are provisional" (`6-six-ports-are-called-at-m0-and-thirteen-are-provisional.md`) says that a provisional port
joins the wiring when a verb first calls it; #401 treats a tenth field of `Ports` as a stop. This entry follows the
second. The rule of the first speaks of a verb, and the connector port is called by a host function that no run
reaches. A connector is one value for each connection, which one field of `Ports` cannot hold, and a tenth field would
change ten full literals of `Ports` in files that feed measures. The list is one process's state (L9). With an empty
list nothing is called, and no Cargo feature surrounds the module.

`Connectors::register(id, registered)` returns whether it took the entry. A second entry under an id that the list
holds is refused where the list is built: the first entry stays, and the refusal is the return value, with no error
type. `register` is `#[must_use]`, so a caller that drops the refusal, and with it a second declaration it meant to
hold, meets the compiler's warning.

## The source read

`Kernel::read_connector(connectors, lease, connection, read)` returns `Result<Reading, KernelError>`, and the host's own
refusal stands inside `Ok`, as `model_call` returns its outcome. `KernelError` keeps its variants. The steps, in order:

1. The lease is judged once, as the read begins, by `Kernel::running`, whose errors pass through as they are: a stale
   token gives `LeaseLost`. A task row whose `exposed` is false then ends the read in `KernelError::Unavailable`, ahead
   of the gate read.
2. The connection's row is read through `Kernel::read`, which judges the task's chain against the row's compartment and
   commits the facts the read owes. Its one denial value, which it also returns for an absent row, maps to
   `HostRefusal::Gate`; every other error passes through unchanged. A record of another kind under the connection's key
   ends the read in `KernelError::Unavailable`, as the kernel's private load does for a row of another kind.
3. The row's state must be `Admitted`; any other state ends the read in `HostRefusal::State`.
4. The list entry is looked up; an id with no entry ends the read in `HostRefusal::Unlisted`.
5. The connector is called once, through `Registered::read`.
6. The keep, as the entry on the kept read states it.

Steps 2 to 4 stand as one private function of the module, `admitted_entry`, which the next ticket's question calls too.
A read that one of the three checks ends makes no call and returns no `Answer`. `HostRefusal` is a closed enum with no
field, so a refusal holds no reference, time, window, revision or content of a source. An `Answer` stands only where a
connector returned one, and `Denied` and `Unavailable` stay ends that a connector states. A kernel error behind the call
returns no reading: the connector's reply is dropped, and its log holds a request that no reading names. That error is
`LeaseLost` where the fence refuses the note's commit, `Contended` where the note's key holds a row by the commit (a
second keep of the same task, connection and resource under one lease took the position, and the read makes no second
attempt), and `Unavailable` for a failed probe read, blob put, store clock read or commit; after an `Unavailable`
commit the note may stand at its derived id, where a later probe finds it.

`Reading::Answered` holds the held answer, the kept note's id where a note was written, and the `Withheld` that the keep
met. Under `ReferenceOnly` a complete answer's reading holds `Withheld`, and the notice's note id where the read
committed the notice; a read while the eight positions are taken holds `Withheld` alone. Its debug text
shows no byte of a content. The method of `Reading` that hands the bytes on for a model turn is the next ticket's.

The source read is a host function and no verb, and it is the first code that reads a connection's state. This adds to
"Connection is the thirteenth record kind with the code 13"
(`192-connection-is-the-thirteenth-record-kind-with-the-code-13.md`), whose sentence "No kernel verb puts a connection"
stands: the source read reads a connection row through the gate, puts none, and calls a connector only for a row in
`Admitted`.

The source read commits no task fact of its own and puts no task row. `Kernel::bind`, the one writer of a new task row
in the kernel's sources, stores every task it creates with `exposed` set, and the gate's read commits `read_private`
where the connection's compartment differs from the task's. `Kernel::bind`, the one production writer of a new task
row, stores the row with `exposed` set; the source read checks `exposed` at its entry and refuses a task that lacks it,
since a valid lease does not show that `bind` made the row, so a content leaves the source read only for a task that
holds the fact, and the comment on `Task` that lists the fact's writers stays true. The check rests on the standing rule
that no kernel commit lowers the fact, and it does not guard against a writer that clears the fact behind the check.

## What a restriction costs

The host's report is two closed values and no free text: the declaration and the use in each `Withheld`, and, from the
next ticket on, the `withheld` word of a question's statement entry.

| Step | What the code does | What a notice or transient use costs |
|---|---|---|
| A model turn, and every later turn of the run | stores every input ahead of the send and sends rebuilt bytes | the content is no prompt part; the turn runs without it |
| `Kernel::rebuild_prompt` | rebuilds a sent prompt from stored parts | the rebuilt prompt equals the sent one, since the content was in neither; the read itself cannot be replayed |
| A takeover, a restart, a resumed wait | a new run starts from the task row, its operations, its waits and its pending events | content held in the first worker's memory is gone; the next run reads the source again under the access it then has |
| A handoff to the next arrival's run | the next run reads kept notes through the gate | nothing of a restricted read is handed; the next run reads again |
| Reuse without a new read | a kept answer stands in for a call | shared state cannot lower the source calls of a restricted connector |

## Limits

L1 to L9 are the places where a restriction cannot be held in this increment, and L22 is a limit of the declaration.

| # | Limit | What it would take |
|---|---|---|
| L1 | the relay stores a run's model call bytes whole and cannot tell which derive from an earlier reply | a mark on the run in the relay, set when a restricted reply is handed over; no run reaches a connector |
| L2 | a model turn over restricted content | a manifest part that states a length and no bytes, and a new manifest format |
| L3 | intake of a provider's event stores the payload whole, and an arrival names no connection | the declaration known at the producer and a step that reduces the body to the notice ahead of the append |
| L4 | a read made as a tool job | L1 and L3 together; the read stays a port call of host code |
| L5 | a scan finds copies and exact digests, and no encoding, paraphrase, compressed form or split; a revision that is itself a digest of content is not knowable to the host. The reference is the resource asked (port rule 2, which the suite's row S1 reads): the keep names the note by the resource asked and stores the reference the connector stated, and the next ticket's reader compares the two before it reuses a kept answer | nothing a scan can add; the restricted cases assert the exact set of writes, and an adapter states no revision derived from content |
| L6 | the standing verbs stay open to raw bytes, and an answer's reference, revision and window, and its content's length, are plain readings that a caller could store | typed inputs on six verbs |
| L7 | the on-disk adapters are not scanned; the cases run over the in-memory ports | a byte scan of the store files in a case of the package `tod` |
| L8 | bytes outside Tod's stores cannot be called back | nothing |
| L9 | the list and its declarations are one process's state: a second process with another list reads under another declaration. Registration is trusted: one adapter registered under two ids, or in two lists, answers under each registration's own declaration, and the guarantee of the one function holds for an answer read through one registration | a declaration in a stored record that every worker reads |
| L22 | content kept while a connection was declared `Durable` stays at rest where a later list declares it otherwise | a declaration in a stored record (L9) |

A record of another kind under the connection's key that the gate denies ends the read in `HostRefusal::Gate`, and one
the gate returns ends it in `KernelError::Unavailable`, since the module reads a row's kind only from a record the gate
returns; in both answers no connector is called and the source read puts no blob and commits no note.

## Doc comments that stand here

The worker's comment check judges each doc comment, and these sentences stand here in place of the ones it refused:

- `HeldAnswer::bytes`, three wordings refused, so the function carries no doc: "The content's bytes under `Durable`,
  `Withheld` with the use asked under `ReferenceOnly` and `Transient`, and `None` for an answer under `Denied` or
  `Unavailable`."
- The private keep of the source read, three wordings refused, so it carries no doc: "Keeps a `Whole(Unstated)` answer
  at the first free position: it asks the one function with `Use::Keep`, puts the stored form as a blob of the task's
  compartment, then commits the note under the lease's fence with `Expect::Absent`."
- The module doc of `retention.rs`, two wordings refused, so it keeps its first line: "`Registered::read` holds each
  answer with its registration's `Retention`, and `HeldAnswer::bytes` hands a content's bytes on under
  `Retention::Durable` alone."
- `HostRefusal::Gate`: the clause "or the row is absent", which step 2 above states, after two refused wordings.
- The `# Errors` section of `Kernel::read_connector`, three wordings refused, so it keeps the check's own suggestion,
  the mapping of `commit_error`; the section "The source read" above states every error behind the call.
- The field `kept` of `Reading::Answered`, three wordings refused, so it carries no doc: "`kept` holds the id of the
  note this read committed: a `Whole(Unstated)` answer under `Durable` or `ReferenceOnly` is kept at the lowest free
  position of positions 0 to 7, so `kept` is `None` for an answer of another cover, under `Transient`, and where the
  eight positions are taken."
- `Reading` and its variant `Answered`, one wording refused each, so they carry no doc, and the second sentence of the
  field `withheld` is the check's own suggestion: "A `Refused` reading ends the read at a check of the host, before the
  connector call; an `Answered` reading holds the connector's answer, which may itself state `Denied` or `Unavailable`;
  and a kernel error returns no reading. `withheld` is `None` under `Durable` and for every cover but
  `Whole(Unstated)`, and a `None` grants no use: `HeldAnswer::bytes` still withholds a restricted content of a part or
  a lagging answer. For a complete answer under `ReferenceOnly` or `Transient` it is `Some`, also at the position bound
  where no note is kept."
- The doc line of `derive` in the kernel's `entries` module that names its third field, three wordings refused, so it
  keeps its base wording: "`role.as_bytes()`, `task.to_bytes()` and `operation`". The third field is
  an operation id's bytes or an empty field for the verbs' entries, and the framed connection, resource and position
  for the kept note.
