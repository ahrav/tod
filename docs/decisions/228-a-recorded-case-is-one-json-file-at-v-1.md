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
bytes hash to another address is built and reaches the pin check, which names that address. A case's fields are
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
the last insert. The refusal `Refusal` names the broken rule and the key or part it concerns, and its text is
its derived `Debug` form, which quotes any content of the file in Rust's debug form; ticket 1b prints it to
standard error, where no line but a verdict line starts with `tod-verdict `.

The walk sees each value as `serde_json::Value` holds it, so two of `serde_json`'s features would change what it
accepts: under `arbitrary_precision` or `raw_value`, an object whose first key is the feature's private marker
becomes a number or the value it wraps, and `v` could then read as 1. The declaration stays `default-features =
false, features = ["alloc"]`, and two rows of the reader's unit table, an object under each marker as `v`, are
refused as a wrong version in that build and turn red where a build of the workspace turns either feature on.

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

**A third limit, of the reader's library.** `serde_json` refuses three texts that the grader's library takes: a
number beyond the range of an `f64` such as `1e400`, an escape of an unpaired surrogate such as `\ud800`, and
nesting deeper than 128 levels. `read` gives `Json` for each, ahead of every rule of F1, so the last value of a
key written twice and the precedence of `v` hold for texts that `serde_json` parses: a superseded `1e400` and a
file with `"v": 2` beside `1e400` read as `Json`. The reader's unit table holds a row for each of the three.
The writer's files hold none of them.

**The size of a case.** F1 sets no bound on a file's length, on a case's count of inputs or on their bytes, so
`read`, `Case::new` and `pin` take a case of any size. `Limits` is a caller's bound, apart from F1's rules:
`Limits::text` refuses a text longer than its figure from the length alone, before any parse and with no
judgment of `v`, and `Limits::inputs` refuses a list of more inputs, or of more bytes together, than its
figures, each expired and each repeated input counted. A caller that reads a file sets `text` with room for the
written form of `bytes`, which takes up to six bytes of text for a byte (`\u00` and two digits). The recorder
takes a `Limits` and charges each handled event against `inputs` before its first blob read and each blob's
bytes against `bytes` as it reads them; the bound covers the bytes the recording holds, and the allocation of one
blob read is the adapter's.

**The pin check (D4).** `pin` is one total function over a case with three answers: `Replayable` with the
inputs' bytes in input order, `Refused` with the address of the first input whose bytes hash to another
address, or `Unreplayable` with the addresses of every expired input. A changed input comes ahead of an expired
one wherever each stands. A pin holds over decoded bytes, never over a file's text or its hex digits. The case's
state is computed at each call and stored nowhere. The pinned value, `Pinned`, is the one thing a version under
test receives of a case: it holds the inputs' bytes in order and no reference to the case, and it has no public
constructor, field, default or conversion; its read of the bytes, `Pinned::inputs`, is `pub`.

**The recorder (D5).** `recorder::record` takes the record store and blob store ports, a task id, the case's
id, split, label and project, which its caller gives, and the recording's `Limits`. The caller selects both
stores; a blob store of another world and one that lost the blob each give an input with no bytes. It reads
the task row, the events bound to the task whose status is `Handled`, and
their payload blobs, and it writes nothing through the ports: it calls `get` and `scan` of the record store and
`get` of the blob store, and no `commit` or `put`. What an adapter does on disk inside a read, such as a
write-ahead log that a first read opens, is the adapter's. It refuses, each by its own reason, a task id with
no row, a task that is not `Done`, and a finished task with no handled event. It judges the project by the
rule of a project before its first read, so a refused project ends the call as `Case(Value("project"))` ahead
of every other refusal. A store that answers a row of another kind under the task's key or in the scan of
events, or a task row whose id is another task's or whose lease fields are not both set or both empty, ends
the call as `BadRow`; that check finds rows that disagree with themselves or with the read, and it
authenticates no `Done` transition. Each input's address is the event's `payload_hash` as the record holds it,
never a hash of the bytes read, so wrong bytes cannot certify themselves. An absent blob gives an input with
no bytes; bytes that hash to another address end the call with that address, or with the adapter's own
refusal where the adapter checks, as the local blob store does. The inputs stand in the order of the events'
`created_at`, then of the address, then of the bytes read, an input with no bytes ahead of one with bytes;
the order reads no event key and no scan order, since an event's id takes its time from the worker's clock
and its low bits from a draw. The recorder orders the events by `created_at`, address and compartment before
its first blob read and reads and checks each blob in that order, so the first input in input order whose read
fails or whose bytes hash to another address ends the call, and no later blob is read; where two blobs hash to
another address it names the first in input order, as the pin check does. The recorder records no verdict,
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
- Each call scans every event of the store, so its time and memory grow with the store's whole history of
  events, and a row of any task that the store cannot read ends the call. A recorder of many tasks that shares
  one scan keeps this order of inputs and reads no scan across two live calls, since a late completion can
  become `Handled` after a task's finish.

**A change of the form.** The form at `"v": 1` is closed: a change of its keys takes another `v`, and a reader
of that form judges it by its own `v`.
