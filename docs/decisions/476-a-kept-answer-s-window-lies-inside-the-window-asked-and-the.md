# A kept answer's window lies inside the window asked, and the statement names one that reaches outside
Area: Kernel verbs

Ticket 476 adds one rule to the connector's keep and one word to the question's statement, behind the three units of
specification #444 (tickets 448, 449 and 450). A kept answer's window is the window that the answer states where that
window lies inside the window asked, and the window asked where the answer states none. An answer whose stated window
reaches outside the window asked is returned to the caller and not kept. For each whole answer of that last kind the
statement writes a seventh word of `unchecked`, `window`.

This entry amends by name the closed set of six words of "A question answers from a task's kept reads under current
access and states what it reused" (`450-a-question-answers-from-a-task-s-kept-reads-under-current-ac.md`). It also
narrows sentences of that entry and of the two entries of ticket 449. "The landed sentences" below quotes each with
what holds now, and those files keep their bytes.

## The reason

The keep stored the window that the answer stated and compared it with nothing. An independent measurement on the
default branch, which ticket 476 reports, found two wrong connectors that the port's suite passes and whose kept answer
a later question reused with no call:

- One answers a windowed read whole and states no window. Its answer was kept as `window none`, and it answered a
  later question with no window, which asks the whole resource.
- One states a window wider than the window asked. A later question inside the wider window was answered from bytes
  that no read covered.

A stated window is the connector's claim. Rule 5 in "The connector port answers a read with five ends as values"
(`448-the-connector-port-answers-a-read-with-five-ends-as-values.md`) asks a whole answer over a window to state that
window, and nothing held an adapter to it at the keep. The window asked is the host's own fact of the call, so the host
can bound the claim by it with no further request.

## The rule

One private function of the module, `kept_window(asked, stated)`, answers one of three: keep under a window, keep with
no window, or do not keep.

| Window asked | Window stated | The rule's answer |
|---|---|---|
| `[a, b)` | none | keep under `[a, b)` |
| `[a, b)` | inside `[a, b)`, equal to it among them | keep under the stated window |
| `[a, b)` | reaches outside `[a, b)` at either end | do not keep |
| none | `[f, t)` | keep under `[f, t)`, since a read with no window asks everything |
| none | none | keep with no window |

The window asked is `Read::window`, which for a call of a question is the missing part's bounds and not the question's
whole window. The comparison is `Window::holds` of the core's port file, whose unit case reads both bounds, and the
module writes no comparison of its own.

## The keep

The keep takes the read where it took the resource. Its order is now: the answer is complete; the one function is asked
for the bytes with `Use::Keep`; the rule is asked; the probe finds the first free position; the blob is put; the note
is committed.

- **Behind the request for the bytes**, so a reading of a `ReferenceOnly` connector holds its `Withheld` where its
  notice is not kept. Under `Transient` the `Withheld` ends the keep ahead of the rule, as before.
- **Ahead of the probe**, so an answer that the rule does not keep takes no position. Such a keep returns no note id
  and the `Withheld` that it met, and it makes no probe, no put and no commit.

The notice follows the rule as the answer does, since it holds a window line too.

**The stored form** writes the rule's window in its window line, for an answer and for a notice. Each line, word, order
and alphabet of version 1 stays, and so does the version line `tod kept read v1`. `Kept::window`, which the arithmetic
reads, is that window line. What the line says changes:

- `window none` said that the answer states no window. It now says that the read asked none too: an answer that states
  no window to a read that asked one is stored under the window asked, where it was stored as `window none`.
- Two bounds were the window that the answer states, compared with nothing. They are now the rule's window, which lies
  inside the window asked where the read asked one.

A reader cannot tell a blob of this rule from one that the keep wrote before it, and it may conclude something else from
each. This is a change of meaning, by the test in the section on the version line. The version line stays for one
reason: no product code registers a connector, so no store holds an earlier blob. Once one is registered, a build from
before this rule may not write to a store that a later build reads.

## The word

`Unchecked` gains `Window`, declared last. The statement's writer writes it `window`, so a line reads
`unchecked <connection> window`. `words` takes the window asked beside the held answer, adds the word where a whole
answer's stated window is one that the rule does not keep, and pushes it last, behind `withheld`.

- The word is defined by the stated window and not by the keep's outcome. It stands for a lagging answer as for a
  complete one, and under each of the three declarations, also where the keep ends ahead of the rule.
- A part, a denial and an outage never carry it.
- The word names no bound, so the payload still holds no stated window.
- The `changed` line is written as before: a whole answer under the word that is not `Behind` and that states another
  revision still names the newest kept answer as changed.

## The version line stays `tod reuse v1`

Two reasons. No statement stands in a store behind a reader: `Kernel::consult_connector` writes the statement, no
product code calls it, and no production code reads a statement. A second version line would also change the first line
of every statement literal of the landed cases. The one parser of its lines in the repository, the comparison of the
first case in `crates/tod-kernel/tests/acceptance_reuse.rs`, takes any word behind `unchecked`. Its rule 4 then compares
the words with the script's own, and no connector of that script brings the new word.

From the first connector that product code registers, a change of a line word, of an `unchecked` word, of their order or
of an alphabet takes a new number, and `tod reuse v2` is the next one.

For the statement this rule starts at the first product code that calls `Kernel::consult_connector`, where that comes
ahead of the first registered connector: a question that the host refuses stores a statement with the word `refused`,
and needs no connector registered. For the stored form the rule starts at the first registered connector, since the
keep runs behind a registered entry alone.

From the same two starts, a change of what a value of a line or the absence of a line means takes a new number too,
though each line, word, order and alphabet stays. This holds for each form on its own: `tod kept read v2` for the
stored form and `tod reuse v2` for the statement. The entry of a change of meaning says how its reader takes what
stands under version 1, and that reader gives a version 1 blob no guarantee that its writer did not give.

The test of a change of meaning is what a reader may conclude from the same bytes, written by the build before the
change and by the build after it. Where the two conclusions differ, the change is one of meaning, also where the writer
alone changes. Where they are equal, as for a change that writes another value and leaves every guarantee as it was,
the version stays.

By that test this ticket changes a meaning in each form:

- In the stored form, the window line, as "The keep" says.
- In the statement, the absence of the new word. A whole answer's call with no `unchecked <connection> window` now says
  that the answer states no window that reaches outside the window asked. It said nothing on that before.

Both forms stay at version 1 because no store holds a blob of an earlier build. That reason ends for each form where its
rule starts: a change of meaning from there on takes a new number.

## The landed sentences

Each sentence is quoted whole.

### `450-a-question-answers-from-a-task-s-kept-reads-under-current-ac.md`

Lines 136 to 138, the words, their order and the closed enum:

> `unchecked <connection> <word>`, once for each word of each call, in call order, with the words of one call in the
> order `part`, `stale`, `denied`, `unavailable`, `refused`, `withheld`. These six are the closed enum `Unchecked`,
> whose order of declaration is that order.

Amended: the words of one call stand in the order `part`, `stale`, `denied`, `unavailable`, `refused`, `withheld`,
`window`. These seven are the closed enum `Unchecked`, whose order of declaration is that order.

Lines 145 to 146, what version 1 of the payload covers:

> Version 1 covers the four line words, the six `unchecked` words, these alphabets and this order.

Restated: version 1 covers the four line words, the seven `unchecked` words, these alphabets and this order.

Lines 165 to 167, how a reader takes the lines:

> A `read` line with `-` on a `Durable` connector, with no `unchecked` line for that call, says the answer was complete
> and the position bound was reached. `reused` lines beside an `unchecked` word say that kept parts were handed in a
> question whose later call was refused, denied or incomplete.

The first sentence stays true by the word: a complete answer that the rule does not keep has its `unchecked` line. The
second gains one case: the later call's answer may also be complete and not kept, where the word is `window`.

Lines 83 to 87, the cover of a kept answer:

> **Its cover** is its stated window cut at its stated observation time less the allowance. Where the cover holds a
> part of the question, that part is reused; where it holds none, the answer stands for nothing and the source is
> read; where it holds part, the rest is read. A kept answer is handed whole, with its own stated window: the host
> cuts no content, so a handed answer can hold points outside the question, and a kept reading can overlap a new
> read of the same question beside it.

The cover is the window of the stored form cut at the stated observation time less the allowance, and a kept answer is
handed with that window. It is the stated window where that lies inside the window asked, and the window asked where the
answer states none.

Lines 102 to 104, a question with no window:

> For a question with no window, the served answer of the highest position that states no window stands in, and the
> allowance has no effect. A kept answer that states a window never answers a question with no window, and one that
> states none has no usable part for a question over a window.

"States" reads as the stored form's window line, which is the reader's side of that line's change of meaning. An answer
kept as `window none` stands in for a question with no window. An answer that stated no window to a windowed read is
kept under the window asked: it never answers a question with no window, and it can have a usable part for a question
over a window.

Lines 88 to 89, what is never reused:

> **Never reused:** an answer that is not complete (none is kept), a notice, a transient read (none is kept), a model's
> answer or any conclusion.

The list gains a complete answer whose stated window reaches outside the window asked (none is kept).

Lines 236 to 238, the notes of a question that makes two calls (L21):

> A shared question makes one call for each
> maximal missing part: where a kept window stands strictly inside the asked window, it makes two calls where a fresh
> question makes one, and keeps a note for each while a position stands free.

It keeps a note for each complete answer that the rule keeps, while a position stands free.

### `449-a-kept-read-is-a-note-that-cites-its-connection-over-a-store.md`

Lines 79 to 80, the window line of the stored form:

> `window ` and the window's `from` and `to` in decimal milliseconds, with one space between, or `window none` for an
> answer that states no window.

`window none` stands only where the read asked no window and the answer states none. Every other kept answer or notice
has its two bounds, by the rule above. This is a change of meaning, which stays at version 1 for the reason that "The
keep" gives.

Lines 11 to 17, the keep's order and what is not kept:

> The keep runs behind the connector's call, in this order: the answer is complete; the one function is asked for the
> bytes with `Use::Keep`; the probe finds the first free position; the blob is put; the note is committed. It stores one
> projection of the answer, by the declaration: the answer whole under `Durable`, the notice under `ReferenceOnly`, and
> nothing under `Transient`, where the `Withheld` of the one function ends the keep before any put. Under
> `ReferenceOnly` the notice is built with no byte of the content at hand. An answer that is not complete (a part, a
> stale view, a denial, an outage) is returned and not kept under any declaration. Each call is kept as at most one note:
> the keep writes no second note for one call and updates no note.

The rule stands between the request for the bytes and the probe. A complete answer whose stated window reaches outside
the window asked is returned and not kept under any declaration, as an answer that is not complete is. The other
sentences stand.

Lines 124 to 126, what takes a new number:

> Version 1's bytes stay fixed for every blob written
> under it, since no port deletes a blob: a change of a line, a word, their order or an alphabet is a form of a new
> number, and a reader of a later version reads version 1 too.

The sentence stands. From the first connector that product code registers, a change of what a value means is a form of a
new number too, as the section on the version line says. This ticket's change of the window line comes ahead of that
connector, so it stays at version 1.

### `449-the-host-s-list-holds-each-connector-s-declaration-and-one-h.md`

Lines 9 to 14, which answer is kept:

> One host function,
> `Kernel::read_connector`, reads a source behind the task's lease, the read gate, the connection row's state and the list
> entry, in that order, and keeps a complete answer by the entry's declaration: the answer whole under `Durable`, its
> notice alone under `ReferenceOnly`, nothing under `Transient`. A complete answer is one whose cover is
> `Whole(Unstated)`. The keep takes the first free of eight positions of the task, the connection and the resource asked,
> and a complete answer read while all eight are taken is returned and not kept.

The function keeps a complete answer by the entry's declaration only where the rule says to keep it. A complete answer
whose stated window reaches outside the window asked is returned, takes no position and is not kept.

Lines 119 to 120, when a reading holds `Withheld` alone:

> Under `ReferenceOnly` a complete answer's reading holds `Withheld`, and the notice's note id where the read
> committed the notice; a read while the eight positions are taken holds `Withheld` alone.

Under `ReferenceOnly` a read whose complete answer the rule does not keep holds `Withheld` alone too.

Lines 178 to 180, the sentence that stands in place of the keep's doc:

> Keeps a `Whole(Unstated)` answer
> at the first free position: it asks the one function with `Use::Keep`, puts the stored form as a blob of the task's
> compartment, then commits the note under the lease's fence with `Expect::Absent`.

It asks `kept_window` behind the one function, and keeps the answer only under the window or the absence that the rule
answers.

Lines 187 to 190, the sentence that stands in place of the doc of the field `kept`:

> `kept` holds the id of the
> note this read committed: a `Whole(Unstated)` answer under `Durable` or `ReferenceOnly` is kept at the lowest free
> position of positions 0 to 7, so `kept` is `None` for an answer of another cover, under `Transient`, and where the
> eight positions are taken.

`kept` is `None` also for a complete answer whose stated window reaches outside the window asked.

## The companion's sentences

The specification's companion, its property catalog, stands on a branch of its own that this ticket does not change.
This entry narrows these parts of it:

- Section 2.7: "the window or a word for its absence", and the keep's order.
- Section 2.10, rules 2, 6 and 7: a kept answer's "stated window"; rule 5: "keeps each complete answer at the lowest
  free position at that moment"; and rule 8, what is never reused.
- Section 2.11: "Words of `unchecked`", "Reading it" and "Version 1".

Each reads as the landed sentence above that states the same.

## Limits

- When a whole answer states a window wider than the one asked, the caller receives the reading. Under `Durable`,
  `turn_bytes()` returns the full content, including any bytes outside the requested window. Under `ReferenceOnly` and
  `Transient`, it returns `Withheld`. The keep stores nothing, and a question's statement includes `window`.
- The rule judges what an answer states and not what it holds. An answer that states the window asked, or none, is kept
  under the window asked, whether its connector read more than that or less. Where it read less, a later question takes
  the gap as read.
- The observation time is the connector's claim too, and the keep compares it with no clock of the host. A read with no
  window is kept under any window that its answer states, and that time is then the one cut on what a later question
  reuses.
- A whole answer whose stated window lies strictly inside the window asked contributes no `window` word. Its `read`
  line names the window asked; `stale` and `withheld` still apply by freshness and declaration. A later shared question
  can reuse the usable part of a kept `Durable` answer and reads any gaps left by all eligible notes. A `ReferenceOnly`
  notice supplies no coverage, and a question on a `ReferenceOnly` or `Transient` connection reads the full request.
- A part whose stated window reaches outside the window asked is judged by neither the keep nor the statement. A part
  is never kept and never carries the word `window`: its statement says `part`, then `stale` where the part is behind
  and `withheld` where its bytes are withheld from the turn. No case of the kernel reads such a part. The port's suite
  refuses an adapter that states one in its staged partial answer, which is no check of the host.
- Where a question makes two calls, the `unchecked` words stand in call order and name no call.
- No case holds the rule's place ahead of the probe, or that the word takes the call's bounds and not the question's
  window.
- No case reads a `changed` line beside the word.
- No product code registers a connector and no run reaches one, so nothing is exposed today. None is registered ahead
  of this ticket's landing, and none ahead of the suite rows that fail the wrong connectors whose answer the keep
  stores as complete.

## What waits

No line of this ticket builds these:

- a named refusal, for the source read and the question, of a task that lacks the fact that content left the host;
- the suite rows for the wrong connectors, with the first real connector;
- the review of the port's sentences that `448-the-connector-port-answers-a-read-with-five-ends-as-values.md` owes
  before one lands;
- a word or a check of the host for a part whose stated window reaches outside the window asked.

## Doc comments that stand here

The worker's comment check judges each doc comment, and these sentences stand here in place of the ones it refused:

- The field `window` of `Kept`, three wordings refused: "`window` is the window line of the stored form." The field's
  landed line, "`window` records the stored answer's stated bounds", is false for an answer that states no window and is
  kept under the window asked, so the field carries no doc.
- The module's head comment, three wordings refused, so it does not name this entry: "This entry specifies
  the window of a kept answer and the word `window` of the statement entry."
- `kept_window`, two wordings refused, so its doc is the check's own suggestion. "The rule" above states each answer.
