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
private, so no builder in code sets one directly. A case gives its addresses and no bytes: the pin check is the
one reader of the bytes.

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

**The pin check (D4).** `pin` is one total function over a case with three answers: `Replayable` with the
inputs' bytes in input order, `Refused` with the address of the first input whose bytes hash to another
address, or `Unreplayable` with the addresses of every expired input. A changed input comes ahead of an expired
one wherever each stands. A pin holds over decoded bytes, never over a file's text or its hex digits. The case's
state is computed at each call and stored nowhere. The pinned value, `Pinned`, is the one thing a version under
test receives of a case: it holds the inputs' bytes in order and no reference to the case, and it has no public
constructor, field, default or conversion; its read of the bytes, `Pinned::inputs`, is `pub`.

**The recorder (D5).** `recorder::record` takes the record store and blob store ports, a task id, and the
case's id, split, label and project, which its caller gives. It reads the task row, the events bound to the task
whose status is `Handled`, and their payload blobs, and it writes nothing. It refuses, each by its own reason, a
task id with no row, a task that is not `Done`, and a finished task with no handled event. Each input's address
is the event's `payload_hash` as the record holds it, never a hash of the bytes read, so wrong bytes cannot
certify themselves. An absent blob gives an input with no bytes; bytes that hash to another address end the
call with that address, or with the adapter's own refusal where the adapter checks, as the local blob store
does. The inputs stand in the order of the events' `created_at`, then of the address, then of the bytes read,
an input with no bytes ahead of one with bytes; the order reads no event key and no scan order, since an
event's id takes its time from the worker's clock and its low bits from a draw. The recorder reads every blob
before it orders the inputs and checks each input's bytes in that order, so where two blobs hash to another
address it names the first in input order, as the pin check does. The recorder records no verdict, since no stored record states one before the triage agent, so a
recorded case's `did` is `{}`.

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
- The new events of one intake chunk share one `created_at`, a reading of the record store's clock, and no
  record holds the order of two arrivals inside it, so those stand in address order, and the first input is
  not always the event that made the task.
- Two events of equal payload give two equal inputs.
- The reads of the task row, the events and the blobs are not one snapshot.

**A change of the form.** The form at `"v": 1` is closed: a change of its keys takes another `v`, and a reader
of that form judges it by its own `v`.
