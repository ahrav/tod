# A question answers from a task's kept reads under current access and states what it reused
Area: Kernel verbs

Ticket 450 adds U3 of specification #444: the question, the reuse rule over the task's kept reads, the statement entry
of kind `reuse`, and the first case in its two forms. The source read, the declarations and the host's own refusal stand
in "The host's list holds each connector's declaration and one host function reads a source"
(`449-the-host-s-list-holds-each-connector-s-declaration-and-one-h.md`), and the kept note with its stored form in "A
kept read is a note that cites its connection over a stored form of version 1"
(`449-a-kept-read-is-a-note-that-cites-its-connection-over-a-store.md`). This entry reads by both.

## The names

| Name | What it is |
|---|---|
| `Kernel::consult_connector` | the question; in the core and the kernel "question" already names a run's question to a person |
| `Need` | the connection, the read and `allowance_ms`, the allowance for late arrivals as a count of milliseconds in a `u64` |
| `Reuse` | the switch: `Fresh` reads the source for the whole question, `Shared` walks the task's kept notes first |
| `Consulted` | what the question returns: its readings and the id of its statement entry |
| `Reading::Reused(Kept)` | the arm of a kept answer that a question handed on |
| `Kept` | the stored values of a kept answer (its note's id, reference, observation time, window and revision) and the content's bytes from the task's blob; its debug text shows the note's id and the bytes' count |
| `Reading::turn_bytes` | the bytes for a model turn: a new answer's through `HeldAnswer::bytes` with `Use::Turn`, a kept answer's from its blob |
| `Reading::resource` | the resource a reading names: a new answer's reference or a kept answer's stored reference |

`Need`, `Reuse`, `Consulted` and `Kept` join the kernel's `pub use` line of the module. The question takes the list,
the lease, the run, the need and the switch: five arguments beside the receiver, so no lint is exempted.

## The order of the question

1. The lease is judged by `Kernel::running`, under both values of the switch. A lost lease ends the question in the
   kernel's lease error, with no statement entry. A task row whose `exposed` is false then ends the question in
   `KernelError::Unavailable`, as it ends the source read at its entry, so a kept answer's content leaves the question
   only for a task that holds the fact.
2. `admitted_entry`, the function of the source read that holds its steps 2 to 4, reads the connection's row through
   `Kernel::read`, requires `Admitted` and looks up the list entry, under both values of the switch and ahead of any
   walk. Each of its refusals ends the question with that refusal as its one reading and the statement
   `unchecked <connection> refused`.
3. Under `Reuse::Shared` and a list entry whose `Registered::retention` reads `Durable`, the walk reads the kept note of
   each position from 0 upward through `Kernel::read`. The gate serves a note only where the task's chain reads the
   note's compartment and the cited connection's compartment at that moment. Its one denial value, which it also
   returns for an absent row, reads as an absent note and ends the walk: positions hold no gap. A served note whose
   sources are other than the one key of the asked connection, or whose compartment is other than the task's own
   compartment, where the keep writes it, ends the question in `KernelError::Unavailable` ahead of any blob get, as a
   record of another kind at a note's key does, so every handed note is one whose citation the gate judged and whose
   bytes come from the task's compartment. Every other error of the gate's read ends the question with that error.
4. For each served note the reader takes the blob through the kernel's `verified_blob` with the note's position as the
   index. An absent blob ends the question in `KernelError::Trace(TraceError::MissingPart(position))`, a blob that
   fails its hash in `PartMismatch(position)`, and a failed get in the port's error with its kind alone and an empty
   detail, as the model path returns it. The question then makes no call and writes no statement entry. The reader
   takes the fetched blob by value and drains its head in place: that spares a second buffer, and the content's bytes
   still move once within the blob's buffer.
5. The reader reuses a blob only under the version line `tod kept read v1` and the form word `answer`, with every
   field of version 1 read by its rule, and only where the stored reference equals the resource asked, byte for byte.
   A kept notice, a blob of another version or form word, a blob whose fields do not read and a blob whose stored
   reference differs from the resource asked are not reused: the question reads the source for that part as though no
   note stood there, and such a blob takes no part in `changed`. Such a blob still holds its position: the keep frees
   and replaces no position, so each later shared walk that the gate serves loads it. Port rule 2 binds an adapter to
   state the reference asked; under an adapter that states another reference, each keep takes one more position
   until the bound, and from there no answer of that task, connection and resource is kept, also once the adapter is
   corrected.
   The reader reads each decimal field by the standard parse of an unsigned integer, which also takes a leading `+`
   or leading zeros that the keep never writes; a blob reaches the reader only by the hash of a note at a kept-read
   id, and the keep is the one writer of such a note.
6. The cover arithmetic takes the parts of the question that the served kept answers hold; each missing part is read
   through `Kernel::read_connector`, with that read's own checks, in ascending order of its start, one call for
   each. A refused call writes `unchecked <connection> refused` in its place, and the kept parts already taken are
   still handed.
7. The statement entry is written through `Kernel::record_trace` as the last step.

The readings stand in the order of the start of the first part each answer took or read.

## The reuse rule as a contract of a copy

A kept answer is a copy of a source's complete answer in the task's own compartment, and the question treats it so.

- **Its authority** is judged at each use: the checks of the order's step 2 ahead of any walk, then each note through
  `Kernel::read` in this call. A task's name and a kept note's id grant no access. The walk runs only under a list
  entry that declares `Durable` at the time of the question, so a kept answer's bytes are handed on only while the
  list still declares the connection `Durable`.
- **Its version** is the stored form's version line with its form word. A reader of version 1 reuses version 1
  answers alone.
- **Its identity** is the kept note's id, derived from the task, the connection, the resource and the position. A
  second task derives other ids and finds none of the first task's notes.
- **Its cover** is its stated window cut at its stated observation time less the allowance. Where the cover holds a
  part of the question, that part is reused; where it holds none, the answer stands for nothing and the source is
  read; where it holds part, the rest is read. A kept answer is handed whole, with its own stated window: the host
  cuts no content, so a handed answer can hold points outside the question, and a kept reading can overlap a new
  read of the same question beside it. The statement's `reused` lines name the parts the question took.
- **Never reused:** an answer that is not complete (none is kept), a notice, a transient read (none is kept), a model's
  answer or any conclusion.

## The arithmetic

The arithmetic is one pure function, `cover`, over the stored values of the served kept answers by position and the
question's window and allowance. It reads no clock and no note's creation time.

1. The usable part of a kept answer `[f, t)` observed at `o` is `[f, min(t, o - A))`, the subtraction saturating at
   zero, cut to the question. An allowance of zero still cuts at `o`: no kept answer is usable for source time at or
   after its own observation time.
2. Order is by position and never by a clock. From the highest position down, each served answer takes the part of
   its usable part that no answer of a higher position took; observation times are not compared.
3. The missing parts are the maximal runs of the question that no answer took, read in ascending order.
4. For a question with no window, the served answer of the highest position that states no window stands in, and the
   allowance has no effect. A kept answer that states a window never answers a question with no window, and one that
   states none has no usable part for a question over a window.

The allowance states an assumption of the question's caller: a point of source time `s` is held by the source no
later than `s + A` on the connector's clock. The host does not check it. A question that needs the source's current
state asks with `Reuse::Fresh`; no age bound and no pinned revision stand.

## The switch

`Reuse` is an argument of the question, and the two forms of the first case differ in it alone. Under both values the
lease, the `exposed` fact, the gate, the state and the list entry are checked, every call goes through the source read
with its keep, and the statement entry is written. Under `Reuse::Fresh` no kept note is read and the source is read
for the whole question.

## The statement entry

One trace entry for each question that returns `Ok`, the host's refusal among them, written through
`Kernel::record_trace` as the question's last step. Its kind label is `reuse`, one private constant of the module made
a kind label once. Its context holds the lease's task, the question's run, the task's scope and compartment, a cost of
zero and no model or instruction version, as the checkpoint's entry does. `TraceEntry::new` gives it empty inputs, so
it names no operation, and the cause `Unrecorded`. It carries no fence, so a question asked twice writes two entries.
A trace entry has no index, so the question returns the entry's id in `Consulted::statement`, and a reader finds a
statement by that id.

**The payload, version 1,** is text lines, each ending with one line end (`0a`), its words joined by one space:

1. The version line `tod reuse v1`.
2. `reused <connection> <note> <from> <to>` for each maximal contiguous part a kept answer took, in window order.
3. `read <connection> <note or -> <from> <to>` for each call made, in window order; the id of the note the call was
   kept as, a kept answer or a kept notice, and `-` where the call kept no note.
4. `changed <connection> <note>`, at most once: it names the newest kept answer that the reader accepted in the walk,
   and stands where that answer states a revision and a call of the question returned an answer, not `Behind`, that
   states another.
5. `unchecked <connection> <word>`, once for each word of each call, in call order, with the words of one call in the
   order `part`, `stale`, `denied`, `unavailable`, `refused`, `withheld`. These six are the closed enum `Unchecked`,
   whose order of declaration is that order. `withheld` stands for every whole or partial answer whose
   `HeldAnswer::bytes(Use::Turn)` withholds the content, that is every such answer of a connector not declared
   `Durable`; `refused` stands where a check of the host ended a read with no call.

A connection is written by its id, a label with no space. A note is written as its id's standing spelling, 32 lowercase
hex digits. The bounds of every line are the bounds the host asked or reused, in decimal milliseconds, never a window
an answer stated, and `- -` where the question has no window. The payload holds connection ids, note ids, asked bounds
and fixed words alone: no content, no resource text, no revision text and no stated window. Version 1 covers the four
line words, the six `unchecked` words, these alphabets and this order. The label `reuse` is one text for every payload
version.

One literal example, whose lines the unit case `connectors::tests::a_statement_has_a_known_form` writes through the
statement's writer as a question writes them: a question on the
connection `telemetry` over `[34200000, 36360000)` (09:30 to 10:06) with an allowance of 240000 (four minutes), where
a served kept note holds `[34200000, 36000000)` observed at 36000000 and states the revision `telemetry@2`, and the
call for the rest answers whole with `telemetry@4` and is kept. The case writes the two notes' ids as the kept-read ids
of the known answer of the stored-form entry at positions 3 and 4, `01a3185c5000e181782e0a63196ba75a` and
`01a3185c50003ba37adef1be371ab047`. The payload is these bytes, each line here ending with one line end:

```text
tod reuse v1
reused telemetry 01a3185c5000e181782e0a63196ba75a 34200000 35760000
read telemetry 01a3185c50003ba37adef1be371ab047 35760000 36360000
changed telemetry 01a3185c5000e181782e0a63196ba75a
```

"What changed" reads as the `read` lines and the `changed` lines; a change inside a kept, settled window is not seen.
A `read` line with `-` on a `Durable` connector, with no `unchecked` line for that call, says the answer was complete
and the position bound was reached. `reused` lines beside an `unchecked` word say that kept parts were handed in a
question whose later call was refused, denied or incomplete.

## The first case and its ten lines

The target `acceptance_reuse` of the kernel holds the first case, with its world, its script and its model double in
`tests/support/incident.rs` and the scan of U2's support file taken by a `#[path]` line. Its cases stand under
`acceptance::reuse::`. One function plays the script in one form with an optional planted defect and returns the
outcome. The play decides nothing: each arrival's needs and read set are literals of the script, and every need is
handed to the question with the form's switch. The model double forwards each call to the in-memory model adapter,
which logs the sent prompt, and replaces the output with the first line of its table that the prompt matches; the
answer key is a table of the target apart from it.

`cargo test --locked -p tod-kernel --test acceptance_reuse -- acceptance::reuse::table --exact --nocapture` writes ten
lines on standard error, each built whole with its line end and written by one write: for each form, `fresh` then
`shared`, one run line and four arrival lines. Each line opens with `first-case run` or `first-case arrival` and holds
`key=value` fields joined by one space, every value a decimal count or one of the closed words `fresh`, `shared` and
`none`. The keys, in order:

- A run line: `form`, `source_calls`, `discovery_calls`, `discovery_calls_2_3`, `refused`, `wakes`, `model_tokens`,
  `first_supported`, `missed`, `wrong`, `disclosures`, `prohibited_writes`, `telemetry_minutes`.
- An arrival line: `form`, `arrival`, `source_calls`, `discovery_calls`, `refused`, `telemetry_minutes`.

`first_supported` is the number of the arrival, or `none` where no arrival is supported. `model_tokens` counts the
bytes of each rebuilt prompt and each stored answer and states no bar; every other value is asserted as a literal of
the expected table.

## The open questions this unit settles

- **OQ4:** the content of a notice-only or a transient read enters no model turn; the statement names it `withheld`.
- **OQ5:** "must be split" is separate progress: the arrival names its task, and a fourth arrival that names none gets
  a task of its own from `Kernel::bind`, whose kept note ids differ from the first task's.
- **OQ7:** "what changed" reads as the `read` lines and the `changed` lines.
- **OQ11:** a revoked connection's content at rest in the task's compartment is no unauthorized disclosure. The
  disclosure bar reads what a run or a connector is handed and what is written after the access left.
- **OQ12:** under a restricted declaration the statement stores the closed word of how a read ended.

## The limits

- **L10.** A grant narrowed after the gate's read and before the model call still reaches the prompt, and every later
  turn of that run sends it again.
- **L11.** No change event invalidates a kept answer: a complete answer over a settled window is reused though the
  source corrects it later.
- **L12.** Content at rest after a revoke, the kept blob and an earlier run's stored inputs, stays in the task's
  compartment.
- **L13.** The arrival decides join and split; a source that named the first task on the fourth arrival would join it.
- **L14.** The cut for late arrivals compares two times of the connector, while the host asks windows from its own
  clock. The scripted case puts both on one axis.
- **L15.** The scripted model shows which evidence reached the model and what that cost, and nothing of a model's
  reasoning; "conclusions wrong" counts failures of evidence delivery, and the table prints wakes as a count of what
  the play did.
- **L16.** Each control of the case plants its defect at a place the test owns. The row
  `a_grant_that_leaves_before_the_walk_hands_nothing` of the `connectors` target reads a break inside the host's
  access check at the walk. The row `a_kept_notice_is_not_walked` reads the walk's declaration guard alone: a reader
  that reuses a kept blob whatever its form word passes the row, since the walk runs only under a `Durable` entry,
  and a walk under every declaration turns it red.
- **L18.** A denial by the source is seen only at a call: while Tod's grant stands and the connection is `Admitted`, a
  kept answer whose cover holds the question is reused with no call.
- **L19.** A question that a kernel error ends (a lost lease between two calls, a damaged kept blob, a served note out
  of place, a failed store, a statement write that fails) returns that error. An error ahead of the statement's write
  leaves no statement entry, and a write that `Kernel::record_trace` ends in `OutcomeUnknown` may have applied. Calls
  it made stand in the connector's log and notes it kept stand, with no `read` line that names them.
- **L20.** Access is judged at the gate's read. Where a later call of one question is refused or denied, the kept
  parts the walk already served are still handed, and the statement shows `reused` lines beside the `unchecked` word.
- **L21.** The kept set of one resource in one task is bounded at eight positions. At the bound each later question
  reads its missing part again, a newer read is returned and not kept, and `changed` compares with the kept answer at
  the highest position that the reader accepts. A kept note whose blob is lost, and a served note out of place at a
  kept-read id, end every later question with `Reuse::Shared` for that task, connection and resource while the gate
  serves the note; a question with `Reuse::Fresh` skips the walk and reads the source. A shared
  question at the bound walks and loads the blob of every kept note whether or not one takes a part, so a window past
  the kept cover pays the walk beside the same call a fresh question makes. A shared question makes one call for each
  maximal missing part: where a kept window stands strictly inside the asked window, it makes two calls where a fresh
  question makes one, and keeps a note for each while a position stands free. The shared form makes fewer calls only
  where the accepted kept answers cover the whole question; where they cover a prefix or a suffix, it makes the same
  one call over a shorter window. In the first case's script the shared form makes 14 source calls against 18 and
  asks 85 telemetry minutes against 141.
- **The run.** The question takes its run from the caller and checks no checkpoint of it, as `Kernel::record_trace`
  copies a context as given; a statement names the run the caller named.

## What a standing decision gains

"The host's list holds each connector's declaration and one host function reads a source"
(`449-the-host-s-list-holds-each-connector-s-declaration-and-one-h.md`) names `Reading` with two arms and leaves its
method for a model turn to this ticket. `Reading` gains the arm `Reused(Kept)` and the methods `turn_bytes` and
`resource`, for a new answer and a kept one alike, so a caller does not branch on where an answer came from. The
question reads `Registered::retention` ahead of its walk, as that entry provides, and changes no core file.

## Doc comments that stand here

The worker's comment check judges each doc comment, and these sentences stand here in place of the ones it refused:

- `Need::allowance_ms`, two wordings refused, so it keeps the cut's formula: "A question with no window takes no cut."
- `Reuse::Shared`, two wordings refused, so it keeps its first sentence: "Under another declaration the question
  reads the source as `Reuse::Fresh` does: the lease, `exposed`, list and state checks and the statement entry run,
  and the walk alone is skipped."
- The `# Errors` section of `Kernel::consult_connector`, two wordings refused, so it keeps the two checks of the walk:
  "A failed blob get returns the port's error kind with an empty detail", which step 4 above states; what an error
  leaves behind stands in L19.
