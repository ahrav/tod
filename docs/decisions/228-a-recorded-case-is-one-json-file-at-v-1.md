# A recorded case is one JSON file at v 1
Area: Eval rig

Ticket 228, ticket 1a of the eval and replay rig (#212), adds `crates/tod-sim/src/eval/case.rs` and
`crates/tod-sim/src/eval/recorder.rs`. This entry records the case's form F1 and decisions D3 to D5 of the
specification as the code holds them.

**The value.** A case holds its id, its split, its label, its project, its inputs in order and the verdict its
run stated or none. Split (`dev`, `holdout`, `probe`), label (`distinct`, `duplicate`, `quiet`) and verdict
(`new`, `repeat`, `quiet`) are closed enums, each with its word as text. The id is a type of its own, `CaseId`,
made by its checked constructor alone, so ticket 1b's verdict line takes a checked id and no text reaches that
line unchecked. An id is 1 to 64 of `a` to `z`, `0` to `9` and `-`, with a letter or a digit first, and other
than `memory`, the name of the grader's memory file; a project keeps the same rule, where `memory` is allowed.
An input is its address and its decoded bytes, or its address alone, where the input is expired; the value
keeps no trace of which key of the file carried the bytes. An address is text, 64 lowercase hex digits, under
the one checked constructor `Case::new`, because the core's `ContentHash` has no public maker from text.

`Case::new` builds every case: the reader's, the recorder's and each builder's in code. It keeps F1's rules (an
id, a project, one or more inputs, each address of 64 lowercase hex digits) and checks no pin, so a case whose
bytes hash to another address is built and reaches the pin check, which names the input's own address. A case's fields are
private, so no builder in code sets one directly. A case gives its addresses and no bytes, and `pin` is the one
maker of `Pinned`, the value a version under test receives. `render` and the case's derived `Debug` form show
the bytes as the case holds them, whether or not they hash to their address.

**The file (F1).** One JSON object at `"v": 1` with exactly the keys `v`, `id`, `split`, `label`, `project`,
`inputs` and `did`. `inputs` is a list of one or more objects, each with `address` and at most one of `text`
and `hex`; `did` is an object with the one optional key `verdict`, and `{}` where the run stated none. No other
key stands at any level.

| `text` | `hex` | The reader gives | The writer emits it for |
|---|---|---|---|
| a string | absent | the string's UTF-8 bytes; `""` is the empty bytes | bytes that are all ASCII, the empty bytes among them |
| absent | an even count of `0-9a-f` | the decoded bytes | bytes that hold a byte beyond ASCII |
| absent | absent | no bytes: the input is expired | an input with no bytes |
| present | present | refused, also where both spell the same bytes | never |

A key whose value is `null` is a present key, so `null` in either bytes key is refused, as are an odd count of
hex digits and a digit outside `0-9a-f`. The reader is a walk over `serde_json::Value` that requires an object
at each level. It judges `v` first, read as an unsigned integer equal to 1 (`Value::as_u64() == Some(1)`), so
`1.0`, `1e0`, `-0` and `2` are refused as a wrong version ahead of every other rule, an unknown key among them.
A key written twice reads by its last value, as the grader's library reads it, since `serde_json`'s map keeps
the last insert. Behind `v` and the closed keys, the reader judges the fields in this order: `id`, `split`,
`label`, `project` with the rule of a project, `inputs` as a list, each input in list order with its form and
its address ahead of its bytes, then `did`, and last, through `Case::new`, the rule that the list holds one
input or more. The refusal `Refusal` names the broken rule and the key or part it concerns, and its text is
its derived `Debug` form, which quotes any content of the file in Rust's debug form; ticket 1b prints it to
standard error, where no line but a verdict line starts with `tod-verdict `.

The walk sees each value as `serde_json::Value` holds it, so two of `serde_json`'s features would change what it
accepts: under `arbitrary_precision` an object of the one member `"$serde_json::private::Number"` whose string
the feature parses as a number becomes that number, and under `raw_value` an object of the one member
`"$serde_json::private::RawValue"` becomes the value its string holds; `v` could then read as 1, and a wrapped
string or list could pass a check of its type. The declaration stays `default-features = false, features =
["alloc"]`. `read` parses both marker objects first and refuses every text as `Library` where either parses to
another value than an object, so a build whose `serde_json` turns either feature on reads no case. That guard
reads the `serde_json` that the rig's own code links; a feature turned on only for a build dependency or a
host tool touches another instance. Two rows of the reader's unit table, an object under each marker as `v`,
are refused as a wrong version in the declared build; with either feature turned on for `tod-sim`'s tests
(`cargo test -p tod-sim --features serde_json/arbitrary_precision`, and the same with `raw_value`), the reader's
unit tables turn red on `Library`.

**The written form.** `render` is a function of the case value alone: one line of ASCII with no line end and
no space outside a text value, the keys of each object in the order of their bytes, and in a text value `"` and
`\` written `\"` and `\\`, the bytes 08, 09, 0a, 0c and 0d as `\b`, `\t`, `\n`, `\f` and `\r`, every other
byte below 20 as `\u00` and two lowercase hex digits, and every other byte as itself. `serde_json::to_string`
of a `Value` under the default map, which keeps its keys in byte order, gives these bytes, and the written
forms of the companion's examples A, B and C (#211) reproduce byte for byte. `render` inserts each object's
keys in their byte order, so the bytes stay the same where a build turns on `serde_json`'s `preserve_order`. The companion writes the six-byte
text of CA-3 as `"a\n\"\\\t\^@"`; F1's rule gives the byte 00 as `\u0000`, and the specification governs, so
the unit table holds `"a\n\"\\\t\u0000"`.

One function, `case::hex`, gives the lowercase hex of bytes. It serves the writer's `hex` key, the pin check,
the recorder, ticket 3's `cases=` value and the tests, and it is `pub`. The private `hex` of
`crates/tod-sim/src/report.rs` keeps its bytes; one hex function for the crate waits until that file has no
open pull request on it.

**The set and its digest.** A `CaseSet` holds one or more cases and each id once, and gives its cases in the
order of the ids' bytes, the one order of a directory, a suite and the digest. Its digest is the content hash
of each case's written form followed by one line feed, in that order, taken piece by piece through the core's
`ContentHasher`, so the set builds no joined copy. The digest is no hash of a directory's bytes.

**The three laws.** `read(render(case)) == case`; `render` is a function of the case value alone; and a text
that is a case reads to an equal case, with an equal pin answer and digest, after the grader's rewrite (one
line, a space behind each `,` and `:`, a character beyond ASCII as an escape). The writer's bytes are no fixed
point of that rewrite.

**The two limits.** The grader reads a hand-written file with a raw byte beyond ASCII as its host's locale
decodes it, and the input then reads as changed or the grader's run ends; the writer's files and the fixtures
hold none. The grader merges two source files of one id, which the directory replay's name rule catches only
where the set is replayed from its source directory.

**A third limit, of the reader's library.** `serde_json` refuses texts that the grader's library takes: a
number beyond the range of an `f64` such as `1e400`, the bare words `NaN`, `Infinity` and `-Infinity`, an
escape of an unpaired surrogate such as `\ud800`, and 128 open arrays or objects at once, the case's own object
counted, where 127 parse. `read` gives `Json` for each, ahead of every rule of F1, so the last value of a key
written twice and the precedence of `v` hold for texts that `serde_json` parses: a superseded `1e400` and a
file with `"v": 2` beside `1e400` read as `Json`. The reader's unit table holds a row for each, and a row of
126 arrays under a superseded key, which reads to A. The writer's files hold none of them.

**The size of a case.** F1 sets no bound on a file's length, on a case's count of inputs or on their bytes, so
`read`, `Case::new` and `pin` take a case of any size. `Limits` is a caller's bound, apart from F1's rules, with
three figures: `text`, the bytes of a case file's text; `inputs`, the count of a case's inputs, each expired and
each repeated input counted; and `bytes`, the decoded bytes of a case's inputs together, an expired input
charging none. `Limits::count` refuses more inputs than `inputs` and gives the byte budget, and
`Limits::charge` takes one input's bytes from it; the bounded reader and the recorder apply the same two.
`Limits::read` is the bounded reader: it refuses a text longer than `text` from the length alone, before any
parse and with no judgment of `v`, then runs F1's walk, which counts the inputs before it decodes the first and
charges each `text` value's decoded length, and half the digits of each `hex` value once they hold, before it
holds that input's bytes; its refusal `Bounded` holds an `Oversize` or a `Refusal`. The figures bound lengths, not memory: the parse into `serde_json::Value`
takes a multiple of the text's length that the shape of the text decides, and the caller's own copy of the text
stands outside them.

A caller that wants a written case to pass its own `text` figure sets it from the other two: 233 bytes for the
longest envelope (an id and a project of 64 characters, `holdout`, `duplicate` and the verdict `repeat`), 88
bytes for each input with an empty `text` (78 for an expired one), one byte for each comma between two inputs,
and six bytes for each byte of `bytes`, the width of `\u00` and two digits, the widest spelling of a byte the
writer emits. The grader's rewrite adds one space behind each `,` and `:` outside a string: 14 for the
envelope, 3 for the first input and 4 for each input after it.

`record`'s `&Limits` argument and its refusals `Oversize(Inputs)` and `Oversize(Bytes)` extend D5 of the
specification: they depart from D5's sentence that the caller gives the case's id, split, label and project,
since the caller gives the bound as well, and from D5's list of three refusals. Review round 1's findings C3, C4
and C5 asked for the bound, and the lead's ruling of 15 December keeps it. `record` reads `inputs` and `bytes`
and never reads `text`. It counts the task's handled events during its scan
and holds at most `inputs` of them, refuses `Oversize(Inputs)` after the scan and before its first blob read,
and charges each blob's length once the blob store returns it, ahead of its hash and of the next blob read. So
a blob past what is left of `bytes` ends the call as `Oversize(Bytes)` and is not hashed. Where its bytes
also hash to another address, the call names no address: a third departure from D5, whose sentence ends a call
on such bytes with their address. The decision panel's hold on review round 2's finding C22 asked for that
order, and the lead's ruling of 16 December takes it. The bound covers the bytes the recording holds: the event
scan and the allocation of one blob read are the adapter's, and the last two of the recorder's limits below
state each.

**The pin check (D4).** `pin` is one total function over a case with three answers: `Replayable` with the
inputs' bytes in input order, `Refused` with the recorded address of the first input whose bytes hash to another
address, or `Unreplayable` with the addresses of every expired input. A changed input comes ahead of an expired
one wherever each stands. A pin holds over decoded bytes, never over a file's text or its hex digits. The case's
state is computed at each call and stored nowhere. The pinned value, `Pinned`, is the one thing a version under
test receives of a case: it holds the inputs' bytes in order and no reference to the case, and it has no public
constructor, field, default or conversion; its read of the bytes, `Pinned::inputs`, is `pub`.

**The recorder (D5).** `recorder::record` takes the record store and blob store ports, a task id, the case's
id, split, label and project, which its caller gives, and the recording's `Limits`. The caller selects both
stores, and the recorder checks no pairing of the two: a successful lookup that finds no blob under the event's
compartment and address gives an input with no bytes, and returned bytes that hash to another address end the
call. It reads
the task row, the events bound to the task whose status is `Handled`, and
their payload blobs, and it writes nothing through the ports: it calls `get` and `scan` of the record store and
`get` of the blob store, and no `commit` or `put`. What an adapter does on disk inside a read, such as a
write-ahead log that a first read opens, is the adapter's. It refuses, each by its own reason, a task id with
no row, a task that is not `Done`, and a finished task with no handled event. It judges the project by the
rule of a project before its first read, so a refused project ends the call as `Case(Value("project"))` ahead
of every other refusal. A store that answers a row of another kind under the task's key or in the scan of
events, a task row whose id is another task's or whose lease fields are not both set or both empty, or a scan
of events whose ids do not rise from row to row, a repeated row among them, ends the call as `BadRow`; that
check finds rows that disagree with themselves or with the read, and it authenticates no `Done` transition and
no history of events, since a scan that leaves out an event is well formed. `BadRow` is a refusal beyond D5's
three, a departure from D5's list that review round 1's finding C16 and round 2's C28 asked for and the lead's
ruling of 15 December keeps. Each input's address is the event's `payload_hash` as the record holds it,
never a hash of the bytes read, so wrong bytes cannot certify themselves. An absent blob gives an input with
no bytes; bytes inside the budget that hash to another address end the call with the event's recorded
`payload_hash`, or with the adapter's own
refusal where the adapter checks, as the local blob store does. The inputs stand in the order of the events'
`created_at`, then of the address, then of the bytes read, an input with no bytes ahead of one with bytes;
the order reads no event key and no scan order, since an event's id takes its time from the worker's clock
and its low bits from a draw. The recorder reads the blobs in an order of its own: by `created_at`, then
address, then compartment, set before its first blob read. It differs from the input order only among events of
one `created_at` and one address, which the input order sets by the bytes read. Each blob read ends the call at
the first of three: the adapter's refusal, bytes past what is left of `bytes`, or bytes that hash to another
address; no later blob is read. So where two blobs of different addresses hash to another address, a call that
ends as `Changed` names the first in input order, as the pin check does. The recorder records no verdict,
since no stored record states one before the triage agent, so a recorded case's `did` is `{}`.

The recorder's limits, for which the module's documentation names this entry:

- No record holds the claims and notes a run read, so a case holds none of them.
- A task's runs may have stored trace entries of the model call path, their blobs and charges on the scope's
  spend row. The recorder reads none of them, nor any of the six kinds of trace entry (`checkpoint`, `input`,
  `request`, `output`, `late-output` and `fault`), so a case holds no instruction text, model version,
  appended bytes, answer or cost, and it does not say whether its run called a model.
- An event the run saw and never handled is left out. A completion offered to a wait already settled is
  `Handled` and kept, and so is a `Handled` event in a compartment the task's scope chain cannot read.
- A case is what the stores hold at the call: a completion offered to a settled wait of the task after the
  finish is stored `Handled` and bound to the task, so it becomes an input of a later recording.
- The new events of one intake chunk share one `created_at`, a reading of the record store's clock, and two
  intake calls can read one clock value too, since the store's clock promises only nondecreasing readings. No
  record holds the order of two arrivals of one `created_at`, so those stand in address order, and the first
  input is not always the event that made the task.
- Two events of equal payload give two inputs at one address. The two are equal where both blob reads give the
  same answer; a blob missing from one event's compartment, or removed between the two reads, gives one input
  with bytes and one without.
- The reads of the task row, the events and the blobs are not one snapshot.
- A call that passes its project check and finds a `Done` task row scans every event of the store, and a row of
  any task that the store cannot read ends the call before any blob read. A refused project, a failed or absent
  task read, a `BadRow` task row and a task that is not `Done` end the call before the scan. A recorder of many
  tasks that shares one scan keeps this order of inputs and reads no scan across two live calls, since a late
  completion can become `Handled` after a task's finish.
- `record` asks the record store for the whole event kind and counts the task's handled events against `Limits`
  behind that read, so the time and the memory of one `record` call grow with the count of events in the store,
  on a store that the kernel alone wrote too; a bound ahead of the read needs a port read of one task's handled
  events, which is a later change of the record store's port and no part of this ticket (review round 2's
  finding C25).
- `record` takes each blob whole from the blob store and charges its length behind that read and ahead of its
  hash, so one blob over the budget is allocated before it is refused, and it is not hashed; a bound ahead of
  the read needs a size-aware read on the blob store's port, which is a later change of that port and no part of
  this ticket (review round 2's finding C22).

**A change of the form.** The form at `"v": 1` is closed: a change of its keys takes another `v`, and a reader
of that form judges it by its own `v`.
