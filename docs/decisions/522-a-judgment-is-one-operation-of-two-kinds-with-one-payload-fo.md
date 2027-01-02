# A judgment is one operation of two kinds with one payload form
Area: Triage

Decisions B3, B7, B20 and B21 of the specification in issue 517. A judgment is the one operation that a triage task
requests. It goes to the one private destination.

| Kind | Words | One for each |
|---|---|---|
| `report` | `new` | finding |
| `verdict.<32 hex digits of the task's id>` | `repeat`, `quiet` | task |

The second kind holds the task's id because the operation id of a finding's task leaves the task out. Without it, two
suppressions of one finding would share one id.

**The payload** is one JSON object with no white space. `Judgment` in `crates/tod/src/triage/judgment.rs` is one enum of
three variants with a derived `Serialize`, and `to_vec` writes it. No code joins text into it. It never passes through
the JSON library's value type, which would sort the members by name.

| Member | In | Value |
|---|---|---|
| `verdict` | all | `new`, `repeat` or `quiet` |
| `v` | all | the number 1 |
| `delivery` | all | `key`, the delivery key; `event`, the stored event's id; `payload`, the payload's hash |
| `ground` | `repeat`, `quiet` | `same-key`; `empty` or `judged` |
| `finding` | `new`, `repeat` | the finding's id |
| `repeats` | `repeat` | `finding`, the task's own finding; `operation`, the id of the row that the exact rule read |
| `observed` | `new` | `build`, `seed` as an integer, `invariant` |
| `reproduction` | `new` | `null` |
| `suspected_cause` | `new` | `null`, or the session's text |

The members stand in this order. An id is 32 lowercase hex digits. A hash and an operation id are 64. A `quiet` names no
finding. `reproduction` has no other form yet: the ticket that runs a replay brings it.

**Each part of a report has one authority.** `observed` comes from the typed bundle, `reproduction` from host code, and
`suspected_cause` is the session's claim, which the member's name says. The delivery key, the build and the invariant are
a sender's text. The JSON writer escapes them, so neither a sender nor a session can add or change another member. The
payload names no artifact: `delivery` names the stored event, whose payload holds the bundle whole.

**The document's act `new`.** `check` in `crates/tod/src/peer/document.rs` admits three documents behind the stop reason
`end_turn`: `{"act":"new"}`, `{"act":"new","cause":"<text>"}` and `{"act":"quiet"}`. It judges in this order, and a
document that breaks two rules reads the first:

| Refusal | When |
|---|---|
| `Turn` | the turn's end is not `end_turn` |
| `Form` | no UTF-8, not one JSON object, no member `act`, a member other than `act` and `cause`, a member twice, or a member that is no text, `null` among them |
| `Act` | a word other than `new` and `quiet` |
| `Parts` | a `cause` beside an act other than `new` |
| `Text` | a cause that `Statement::new` refuses, or one with a control character other than a line feed and a tab |

The bound of a cause is `Statement::MAX_LEN`, 4,096 bytes of the decoded text. A cause can hold other hidden characters,
such as a bidirectional control, so a reader that shows one to a person escapes it. Under `Plain` a `new` ends the
session with no step, as an unknown act did.

**The published sentences that this decision ends,** for the act `new` and the member `cause`:

- #509: "The one admitted act is `quiet` (ruling 7; KTD16)."
- #509: "The form is `{"act":"quiet"}`."
- #509's companion: "The one document that passes is `{"act":"quiet"}`, with or without JSON white space around and inside
  it."
- #509's companion, on `Form`: "the bytes are not UTF-8, not one JSON object, not exactly the member `act`, hold a member
  twice, or hold an `act` that is no text."
- `512-a-session-s-result-is-one-document-read-inside-and-checked-o.md`: "The form is `{"act":"quiet"}`, with or without
  JSON white space around and inside it." Its row on `Form` equals the companion's, and its row on `Act` says "the act is
  another word than `quiet`, compared with regard to case".

#509's rule that a document counts behind the stop reason `end_turn` alone stands.
