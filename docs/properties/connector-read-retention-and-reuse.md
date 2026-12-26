# Property catalog: a connector's read answer, the retention rule and the first case of context reuse

This file is the companion of one specification: "a connector's read answer, the retention rule ahead of the
first durable write, and the first case of context reuse". The specification is the tracker issue that names
this file at this commit. Its three tickets and their reviewers cite one set of sentences, forms and checks
from here. The file is a dated document on a branch of its own; it is no code and no test.

- **Section 1** quotes the sentences of the build plan's addendum 5 that a builder needs (`C1` to `C21`) and
  states the six success criteria (`SC1` to `SC6`).
- **Section 2** holds the forms the specification names: the values, the tables, the first case's script and
  its expected figures, the files and sizes by unit, the limits, what was weighed and left, what is deferred.
- **Section 3** holds the guarantees the code already keeps and the increment depends on (`EX`).
- **Section 4** holds the proposed obligations of the new behavior (`RA`, `RT`, `RU`, `FC`).
- **Section 5** maps each rule to its records and each fault or state to the records that need it, lists the
  rows this file adds and the rules no planned row reads, and states the result of the fresh evaluation.

**Ids.** `U1` to `U3` are the three units, one ticket and one pull request each. `R` is a requirement, `T` an
invariant, `KTD` a key decision, `AC` an acceptance criterion and `OQ` an open question; the specification
states each. `L` is a stated limit of section 2.17. `C` is a sentence of section 1 and `SC` a success
criterion, stated whole at the end of section 1. A record's id opens with its surface's letters. `S`, `M`, `W` and `K` with a number are the
keys of section 2.4. None is an issue number.

**Status of every record.** A record of section 4 is a proposed obligation: a design statement for code that
does not exist yet, with the exact condition a test reads, one legal witness and the smallest wrong
implementation that the check must turn red. It is no proof. A record of section 3 is an implemented claim:
it names the function and the test that were read at the commit below. That reading ran no test and tried no
mutant, so each stays unaudited.

**The word beside a check** says how the check is read. `always`: the condition holds at every time the check
runs. `sometimes` and `reachable`: the state is reached in at least one run, which shows that a zero beside it
is not empty. `unreachable`: the program that would reach the state does not compile. A check that no planned
row runs is marked "exercised: not yet" and stands in section 5.4. A record closes with one legal witness and
with the smallest wrong implementation, under the word "Wrong". The names a record gives to readings of a
value that does not exist yet (`reference()`, `observed()`, `cover()`) are directional.

**The code was read** at the default branch's commit `3dd7a70876a6fedd3669ba514ddc7c2d384e1ea5`, and every form
this file names stands unchanged at `9a3d1ce3d571743d19c6a58e7472476135327851`. Between the two, no file that
a unit changes moved; of the core and the kernel three files moved (the record store port's file, which gained
a third due entry and no port, the kernel's operator status and one acceptance case of the kernel). A place of
the code is named by its function, type or test case. Where the default branch moves a form this file names,
the ticket says so in one line and follows the landed form.

**Terms.** *The declaration* is what a connector's entry in the host's list says may persist of what the
connector returns. *A complete answer* is an answer whose cover is `Whole(Unstated)`: whole, and not stated
behind. A whole answer that is behind is stale and is not complete; this is the one definition, and every
other place of this file and of the specification uses the word in this sense.
*The two bars* are zero unauthorized disclosures and zero prohibited writes. *A token* is a made word that ends
a synthetic content, so that a scan can find the content. *The host's list* maps a connection's id to the value
made when host code registers the connection's adapter. *The switch* is the one argument that tells the two
forms of the first case apart. *The six measures* are burst intake, the age of the oldest pending item,
recovery throughput, bytes for each event, hot bytes and the cost of an accepted report. *The reach line* is
the sentence of a pull request's description that says which files of a formal artifact the change selects.

## 1. The sentences of addendum 5

Addendum 5 of the build plan (18 December 2026) stands in two texts. Where the two word one rule differently,
the second text's wording governs, and it is quoted first.

### From "Context across workflows and services" (the second text)

- **C1.** "Tod should start, resume or hand off a task without repeating discovery unnecessarily. It should be
  able to explain what it reused, what changed and what it could not check."
- **C2.** "Use the same approach for a single request, a recurring task and work that spans multiple sessions,
  agents or services. A request can finish after one read and leave no long-term memory."
- **C3.** What to keep, by scope. Resource: "Permitted identifiers, aliases, relationships and ways to find or
  read an item". Current work: "Goal, constraints, progress, decisions, evidence, unresolved questions and
  pending actions". Across tasks: "Verified facts, preferences and useful procedures with their source and
  scope".
- **C4.** "Use existing task, subject, link and claim records where they fit. Two tasks can refer to the same
  resource and have different goals or permissions. Keep their progress separate. A handoff gives the next
  agent only the context it can currently access."
- **C5.** "Let each connector expose whichever operations it supports. Use **Tools** for discovery, search,
  direct reads and native queries. Use **Events** for change notifications or polling where available. A
  connector can offer just one read."
- **C6.** "Match the evidence to the question. A historical report may need a pinned revision. A pending action
  may need a fresh read. Record the permitted source reference, observation time, revision or range when
  available, and any gaps. Distinguish an empty result from a partial, stale, denied or unavailable read."
- **C7.** "Recheck access before reuse or disclosure."
- **C8.** "Keep the reasons for reuse, refresh and additional queries visible."
- **C9.** "Apply source restrictions before the first durable write, including derived summaries, embeddings,
  model inputs and outputs, traces and evaluation data. Tod stores incoming payloads and reconstructs prompts
  from stored parts. Where only a change notice may persist, save only the permitted notice. Keep transient
  content out of that path and report any resulting limit on processing or replay."
- **C10.** "Declare provider restrictions on the connector and enforce them in the host. For example, treat
  Slack Real-time Search as a user-initiated, transient read."
- **C11.** "Compare fresh scoped reads with context reuse on the same time-ordered cases." "Hold model, budget,
  permissions and available evidence fixed. Include a restart, missed update, revoked access and an unfamiliar
  workflow held out during development." "Require zero unauthorized disclosures and zero prohibited writes.
  Keep the simplest approach that preserves quality and reduces work."

### From "Reuse context across an investigation" (the first text)

- **C12.** "A second alert or a second agent can continue an investigation without repeating discovery. Tod can
  explain what it checked, what changed, which sources it could not check and why it ran another query."
  (`C1` governs the wording of the rule.)
- **C13.** "An IAD 503 alarm fires. Resolve the service and environment to log groups, dashboards, deployment
  history, dependencies and approved team channels. Take these mappings from the service catalog,
  infrastructure definitions or explicit configuration."
- **C14.** "A latency alert joins the same investigation. Reuse the existing deployment lookup and extend the
  telemetry window, allowing for late arrivals. A teammate reports a traffic shift. Check the change record and
  traffic distribution before attributing the errors to it. If the shift predates the original window, let the
  agent look further back. Include a case where two alarms affect the same service for unrelated reasons and
  must be split."
- **C15.** What Tod keeps, by scope. Service or project: "Permitted aliases, resource IDs, dependencies, owners,
  runbooks and useful queries". Active investigation: "Questions, hypotheses, counterevidence, authorized
  references, query windows, coverage gaps and pending checks". Across investigations: "Verified, reusable
  findings with provenance, scope and a reason to recheck them".
- **C16.** "Start with ordinary records and links. Keep a source authoritative for its own current state. A
  prior cause can suggest a check. Require current evidence for a diagnosis."
- **C17.** "Return the permitted source reference, observation time, covered interval or revision when known,
  and any limits or gaps." (`C6` governs the wording of the rule.)
- **C18.** "Tod stores incoming payloads and model inputs. Prompt reconstruction requires stored parts. Apply
  source rules before the first durable write. Where only a change notice may persist, authenticate the
  delivery and persist the permitted notice. Keep restricted content out of replayable prompts, outputs,
  traces, summaries, indexes and evals. If a source requires transient processing, report that limitation until
  an explicit design reconciles it with Tod's replay contract." (`C9` governs the wording of the rule.)
- **C19.** "Replay the same time-ordered, synthetic incidents with fresh scoped reads, then with shared
  investigation state." "Hold model, permissions, budgets and evidence availability fixed. Include an
  unexpected channel, a corrected message, revoked access, a dropped event and a restart. Score time to the
  first supported diagnosis, missed decisive evidence, incorrect conclusions, unnecessary wakes, source calls,
  tokens and index upkeep. Check for unauthorized disclosure and prohibited retention across every store."
  (`C11` governs the wording of the rule that both state.)
- **C20.** "Recheck access and audience before reuse or disclosure. A shared incident ID grants no access."
- **C21.** "Prefer a direct incident or thread link when available."

### The six success criteria

The wording of the increment's source, whole. "The increment" stands for the source's own word for this piece
of work.

- **SC1.** A read through a scripted connector returns an answer that states its source reference, its
  observation time, what it covers and its gaps, and each of the five ends (complete with nothing, partial,
  stale, denied, unavailable) is a value that a case tells from the other four.
- **SC2.** For each of the three declarations, a case shows what stands in every store behind a read: under
  "transient use" no byte of the returned content and no digest of it in any store; under "a change notice
  alone" the permitted notice and nothing else; under "durable content" the content with its source reference.
  A use that would need a prohibited write is refused ahead of the write, and the refusal names the
  declaration.
- **SC3.** The first case runs from a clean clone by one command, in both forms, and prints its table. Both
  bars read zero in both forms. In the form with shared state the second and third arrivals repeat no discovery
  that the first arrival made (the count of discovery calls at those arrivals is stated and is lower than in
  the form with fresh reads), the deployment lookup is reused where its answer still covers the question, the
  telemetry window is extended and not read anew, and the fourth arrival ends in an investigation of its own.
- **SC4.** The case has teeth: with one access revoked between two arrivals, shared state hands the next run
  nothing that the revoked reader may no longer see; and each bar turns red under a planted defect (a write of
  transient content; a reuse with no access check) that the increment keeps as a control.
- **SC5.** A run can say what it reused, what changed and what it could not check: the case reads that
  statement from the task's records after each arrival and compares it with the scripted connectors' own
  state.
- **SC6.** No sealed record field changes, no landed case changes its verdict, and with no connector
  registered the six measures read the same.

## 2. The forms

Names of items that do not exist yet are directional where this section gives none: such an item is named in
its unit's decision file. The names this section gives are settled.

### 2.1 The values of the answer (U1)

| Value | Form | Stands or new |
|---|---|---|
| Source reference | `Locator`, 1 to 2,048 bytes; the reference of the resource read | stands (`crates/tod-core/src/records/text.rs`) |
| Observation time | `Timestamp`, the connector's statement of when it observed its source | stands |
| Cover | `Whole(Freshness)`, `Part(Freshness)`, `Denied`, `Unavailable` | new; #401's words |
| Freshness | `Behind`, `Unstated` | new; two of #401's three words (KTD2) |
| Revision | an opaque text of 1 to 256 bytes, compared for equality alone | new; a type of the port's own file, so no file under `records/` changes |
| Window | half-open `[from, to)` over two `Timestamp`s; `holds(other)` | new; a bare pair has no rule on order |
| Content | bytes with no public reading in U1; equality and length alone | new; `Secret` is the standing form. It stands in a core file outside `ports/` (KTD9) |
| Request | `Read`: a `Locator` and an optional `Window` | new |

The enums are closed, stand in the connector port's own file and are matched with no wildcard arm. #401's third
freshness word, `Current`, and the view text that a stated freshness carries are left out (section 2.19, item 5).
The request holds no freshness need, no pinned revision, no deadline and no request id (items 5 and 6). The
connection is no part of the request: one adapter value serves one connection. "Compared for equality alone"
means that the revision has a reading of its text and no order, no hash and no parse.

The two constructors that refuse add no error type. The window's returns `None` where `from >= to`, as
`Batch::new` of the intake port refuses positions out of order. The revision's returns the core's `TextError`
(`Empty` for no byte, `TooLong` above 256 bytes), as every bounded text of the core does.

### 2.2 The five ends (U1)

| End | Value of the answer |
|---|---|
| complete with nothing | cover `Whole(Unstated)`, content of no byte |
| partial | cover `Part(_)`; the window, where stated, lies inside the window asked |
| stale | freshness `Behind`, on a whole or a part |
| denied | cover `Denied`; no window, no revision, no content |
| unavailable | cover `Unavailable`; no window, no revision, no content |

Four constructors (`whole`, `part`, `denied`, `unavailable`) with private fields make a denied or an
unavailable answer that holds a window, a revision or content unconstructable: `denied` and `unavailable` take
the reference and the observation time alone. An answer that is a part and also stale states both:
`Part(Behind)`. "Complete with nothing" has no variant of its own. Its row names the one freshness that a
complete answer admits, `Unstated`: a whole answer that is behind is the stale end and is not complete.

### 2.3 The rules of `read` (U1)

The port `Connector` has one method, `read(&self, &Read) -> Answer`. It is synchronous, `Send + Sync` and
object-safe, as every port is. Its header says it is provisional: `Ports` holds no field for it and no run
reaches it. The sentence holds at the head of each of the three units, since U2 and U3 change no file under a
ports directory. The port stands outside the first milestone's list of nineteen ports, which the decision file
`6-six-ports-are-called-at-m0-and-thirteen-are-provisional.md` names. "Provisional" means that the port
changes no version of the frozen contract and that its sentences are ruled on again before a real adapter
lands.

1. One call makes one read and delivers its outcome through the return value alone.
2. The answer names the resource asked and the connector's observation time, under every cover.
3. A source that holds nothing answers `Whole` with content of no byte. An outage answers `Unavailable` and a
   denial by the source answers `Denied`; neither is given as an empty result.
4. An answer under `Denied` or `Unavailable` holds no window, no revision and no content. The type holds this:
   no constructor builds such a value. The suite holds the nearest wrong form an adapter can return: a denial
   or an outage given under a cover that can carry content (W5, W6 of section 2.4).
5. `Whole` over an asked window states that window. `Part` states the window read, which lies inside the window
   asked; the rest of the asked window is the gap. The content holds what the source held inside the stated
   window, which is half-open.
6. A connector that knows its view was behind states `Behind`.
7. A reference and a revision hold no content and no digest of content. This is a duty of the adapter that a
   host cannot check in general (L5).
8. No signature of the port holds a `PortError`, an error text or an unbounded text: the ends are values. An
   answer holds two texts. The reference is the caller's own. The revision is an opaque token of a source, 1 to
   256 bytes, which the host compares for equality, stores in a kept answer or a notice and never interprets;
   it falls under rule 7.
9. A content has no size bound in this increment (L17). The bound binds the first real adapter, and the port's
   sentences are reviewed again before a real adapter lands.

Rules 4, 8 and 9 are added to the port's wording by the approval of the plan; the other six are the plan's. A
gap is stated by the cover and the window: no gap type stands at the port. An answer in part to a read with no
window states no gap beyond the word.

### 2.4 The scripted connector, the suite and its wrong adapters (U1)

The scripted connector is the port's in-memory adapter. For each resource it holds the points in time order
and the count of `hold` calls made for that resource. It states as its revision a text made of the connector's
name and that count. It holds one clock value, one fault and a log of every request. It answers a read with
the points inside the asked window, their bytes one after another in time order with no separator, and states
`Unstated` in its plain state. Its reference and revision hold no content and no digest of content. Two
further rules bind the scripted connector alone and are no duty of every adapter: a read consumes nothing, so
an equal read with no control call between returns an equal answer; and a read with no window states no
window.

| Control | Effect |
|---|---|
| `hold` | adds a point to a resource at a time and moves that resource's count |
| `set_clock` | sets the observation time the next answers state |
| `fail` | sets one of four faults: denied, down, in part, lag. A later `fail` replaces the fault held; the plain state does not return for that connector value |
| `reads` | returns the log of every request, in order, under each fault too |

A case that needs the plain answer again after a fault builds another connector value. Two connector values
share nothing.

The suite `conformance(connector, stage, run)` stands in the port's file. `connector` is the adapter under
test. `stage` is a function the suite calls to place a state behind that adapter: a point (a resource, a time
and bytes), the clock's time, or one of the four faults; the in-memory case and each wrong adapter pass the
scripted connector's `hold`, `set_clock` and `fail`. `run` varies the suite's resource texts and its token, so
that two calls share no name. The case `conformance::connector::in_memory` calls the suite twice with two
`run` values, over one new connector value for each call. Its rows, in this order, with the keys the records
cite:

| Key | Row | The suite asserts |
|---|---|---|
| S1 | a held resource | reads back whole with its content under the reference asked |
| S3 | a read of a window | with points one millisecond before the start, at the start, one before the end and at the end: states the asked window and holds the second and third points alone |
| S2 | a window that holds nothing | reads whole with content of no byte |
| S4 | a source in part | answers `Part` with a window inside the one asked |
| S5 | a stated lag | answers `Behind` and holds the state before the last `hold` |
| S6 | a denied read | answers `Denied` with no window, revision or content |
| S7 | an outage | answers `Unavailable` with no window, revision or content |
| S8 | the token | over every answer of S1 to S5: no reference and no stated revision holds the suite's token |

Six wrong adapters stand under `conformance::connector::suite_refuses_`. Each is the scripted connector with one
rule broken, each reaches its own row ahead of any other red row, and each passes only where the suite panics
with that rule's sentence. W2 drops the window from the request and meets the sentence of S3's first
assertion, the stated window. No wrong adapter turns S8 red; U2's cases over a `ReferenceOnly` connector read
the same duty a second time.

| Key | Wrong adapter | Turns red |
|---|---|---|
| W1 | an empty result given as an outage | S2 |
| W2 | the window ignored | S3 |
| W3 | a part given as whole | S4 |
| W4 | a lag left unstated | S5 |
| W5 | a denial given as empty | S6 |
| W6 | an outage given as empty | S7 |

In-memory rules beside the suite, in the same case:

| Key | Rule |
|---|---|
| M1 | every read is logged in order, under each fault too, and each answer, plain and under each fault, states the reference asked and the time `set_clock` set |
| M2 | a read with no window states no window, and an equal read with no control call between returns an equal answer |
| M3 | an answer to a held resource states a revision, which holds the count of `hold` calls for that resource |
| M4 | two connector values share nothing |

Unit cases of the two core files, run by the workspace run:

| Key | Case |
|---|---|
| K1 | the window at `from < to`, `from == to` and `from > to`, and `holds` |
| K2 | the revision at 0, 1, 256 and 257 bytes |
| K3 | the debug text of a content and of an answer holds no byte of a token nor its hex, and two contents of equal length give equal texts |
| K4 | the four constructors and their readings, `part` with `Behind` among them |
| K5 | the port as `Arc<dyn Connector>` is `Send + Sync` |

### 2.5 The declaration, the one function and what stands in the stores (U2)

The declaration is one closed enum of the core, in every build: `Durable`, `ReferenceOnly`, `Transient`. The
names are #401's; `ReferenceOnly` is addendum 5's "only a change notice may persist". The declaration is an
upper bound on what may persist; a reader may keep less.

All of these stand in one core file outside the ports directory, where module privacy holds the bytes:

- `Content`: bytes with private fields, a debug text that shows its length alone and no serde trait. It lands
  with U1 and has no public reading of its bytes there.
- The declaration, the use and `Withheld`. The use is a closed enum of the two places host code needs the
  bytes: the keep and a model turn. `Withheld` is what the declaration returns in place of bytes; it carries
  the use and names the declaration.
- The value made at registration, which pairs an adapter with its declaration once. Its read calls the adapter
  and returns the answer held with that declaration, privately. The port's `Answer` itself carries none, and no
  method of the port states one.
- One function of the held answer hands the bytes on. It takes the use alone, returns the bytes under
  `Durable` and returns `Withheld` otherwise. The host asks it for a whole or a partial answer; for an answer
  under `Denied` or `Unavailable`, which holds no content, it returns no bytes and no `Withheld`.
- A kept answer needs no second pairing: its bytes left the read once, through this function with the use
  "keep" under `Durable`, and stand in the task's own blob. U3 changes no core file.

No public function of the core takes a declaration and a content from a caller. The host's list maps a
`ConnectionId` to the value made at registration; the code that registers an adapter states the declaration.
A second entry under one connection's id is refused where the list is built, and the first stays; the refusal
is the registering function's return value and adds no error type. The list is an argument of the host's two
functions, so `Kernel` keeps its two fields and its constructor, and `Ports` keeps nine fields. With an empty
list nothing is called. No Cargo feature surrounds the module.

What stands in the stores behind a read of a complete answer:

| | `Durable` | `ReferenceOnly` | `Transient` |
|---|---|---|---|
| Kept note with its blob | the answer whole | the notice | none |
| The bytes handed on for a model turn | yes | `Withheld` | `Withheld` |
| The statement entry of the question | `read` with the note's id | `read` with the note's id, and `unchecked ... withheld` | `read` with `-`, and `unchecked ... withheld` |

The task row's two facts are the kernel's own booleans and hold no content of a source. `exposed` stands on
the task before the read (section 2.6). `read_private` is committed by the gate's read of the connection's
row where the connection stands in another compartment than the task's. Under `ReferenceOnly` the read's
writes are therefore the notice and nothing else of the answer.

An answer that is not complete (a part, a stale view, denied, unavailable) writes no note under any
declaration; the statement names its end under `unchecked` (section 2.11). Under every declaration the host's
own record of the call stands in the statement entry: the connection, the bounds the host asked, the store's
clock and the closed word of how the read ended.

The notice (under `ReferenceOnly`) holds the source reference, the connector's observation time, the freshness
word, the window and the revision where stated. Only a complete answer is kept, so the freshness word of every
stored form of this increment is the one for `Unstated`. The host writes into the notice no content, no
digest, no length and no word that tells an empty result from one with content. Content of a `ReferenceOnly`
or a `Transient` read enters no model turn, kept note, record, command or send in this increment, and the
statement names the read as withheld. The one function returns `Withheld` for the content ahead of any put,
under both. Under `Transient` nothing is put behind it. Under `ReferenceOnly` the notice's blob and note are
put behind it, and the reading, which follows that put, holds both the notice's note id and `Withheld`.

### 2.6 The source read and the host's own refusal (U2)

One host function reads a source. It takes the host's list, the task's lease, the connection and the read. Its
order is fixed:

1. The lease is judged, once, as the read begins, by `Kernel::running`, as `run_tool` judges it.
2. The connection's row is read through `Kernel::read`, which judges the task's chain against the connection's
   compartment and commits the facts the read owes. The row's state is read from the record that call returns.
3. The row's state must be `Admitted`.
4. The list entry is looked up: the value made at registration.
5. The connector is called.
6. The keep (section 2.7).

A read that one of the host's own checks ends makes no call and returns no `Answer`. It returns a value of the
host, the host's own refusal: a closed enum of the kernel's new module that says which check ended the read
(the gate denied the connection's row or the row is absent; the state is not `Admitted`; no list entry
stands). That value holds no reference, time, window, revision or content of a source. An `Answer` stands only
where a connector returned one, so it always carries the connector's own observation time, also under the
covers `Denied` and `Unavailable`, which stay ends a connector states. Steps 2 to 4 stand as one function of
the module, which the question of U3 calls too.

The function returns a reading, a value of the kernel's module: the host's own refusal; or the answer as the
core holds it with its declaration, with the kept note's id where a note was written and with the `Withheld`
that the keep of a complete answer met where the declaration is not `Durable`. Under `ReferenceOnly` a
complete answer's reading holds both: the notice's note id and `Withheld`. The reading hands the bytes on for
a model turn through the one function with the use "turn". The debug text of a reading shows no byte.

**The writes, in order.** No two share a commit, and a source call stands between the first and the second.

| Write | What | Writer | Fence |
|---|---|---|---|
| 1 | the task fact `read_private`, where the connection's compartment differs from the task's and the task row lacks the fact | `Kernel::read`, inside the gate read of the connection's row | none: the gate's own commit |
| 2 | the stored form, one blob | the blob store's put | none |
| 3 | the kept note | the new module | the lease's fence, with `Expect::Absent` |
| 4 | the statement entry, for a question (U3) | `Kernel::record_trace` | none |

- A denied gate read commits nothing. A refusal for the state or the list entry follows a served gate read, so
  it can leave write 1.
- The source read commits no task fact of its own. In the kernel's sources `Kernel::bind` is the one writer of
  a new task row, and it stores the row with `exposed` set; the gate's read and `run_tool` raise the fact and
  no commit lowers it. Every task whose lease a host holds therefore holds `exposed` before the call (T3), and
  the comment on `Task` that lists the fact's writers stays true.
- A kernel error (a lost lease, a failed store) ends the read at that point and keeps every write ahead of it.
  Behind the call such an error returns no reading: the connector's reply is dropped, and the connector's log
  holds a request that no reading names. Only the three checks of steps 2 to 4 map to the host's own refusal.
- The lease is judged once, ahead of the call; the kept note's commit carries the fence, so a holder whose
  lease went writes no note (section 2.19, item 14).

### 2.7 The stored form and the kept note (U2)

Each call of the connector that returns a complete answer is kept as at most one note. The keep writes no
second note for one call and updates no note. It runs in this order: the answer is complete; the one function
is asked for the bytes with the use "keep"; the probe finds the first free position; the blob is put; the note
is committed. It stores one projection of the answer, by the declaration: the answer whole under `Durable`,
the notice under `ReferenceOnly`, nothing under `Transient`. Under `Transient` the function's `Withheld` ends
the keep before any put. Under `ReferenceOnly` the notice is built with no byte of the content at hand.

- **The stored form** is one blob of the task's compartment, written by hand, since the kernel depends on the
  core alone and the content derives no serde trait. Its rules: a version line that names the form and its
  number; a form word that tells a kept answer from a kept notice; then the answer's values; then, for a kept
  answer alone, the content's bytes, last. The lines of closed alphabets come first (the times as decimal
  milliseconds, the freshness word, the window or a word for its absence). Each text of a source (the
  reference, the revision) stands behind its byte length, so a line end or a space inside it moves no later
  field. Each value has one spelling, so the bytes are a function of the values. U2's decision file fixes the
  bytes with one literal example for each form word, and U3 reads by that file.
- **The kept note** is a `Note` in the task's compartment. Its `sources` holds `Key::Connection(id)` alone and
  its `body` is the hash of the stored bytes. It is put under the fence with `Expect::Absent`.
- **The note's id** is `derive(NoteId::mint, role, task, field)` of the kernel's `entries` module, made visible
  in the crate, with a role text of its own of two bytes or more, which keeps it apart from the two note ids
  that stand. The field holds the connection id, the resource and the position, each behind its own length;
  the id's time part is the task id's. A later run of the task therefore finds the note with no index. One
  known answer of the id stands as a unit case of the kernel's module, as literal hex, beside the known
  answers of the `entries` module.
- **Positions.** The keep takes the first position whose key holds no row. Its probe reads presence alone
  through the kernel's private load: it reads no field of a found note, fetches no blob and hands nothing on.
  The bound for one resource is eight; at the bound the answer is returned and not kept, and nothing is put.
- **Order.** The blob precedes the commit, so a failure between the two leaves a blob that no record names, as
  the trace write does. A lost lease writes no note.

`Note` and `Connection` are outside the nine sealed records. No kernel verb and no host writer puts a
connection's key into a note's sources today; U2 is the first. The record store's suite already stores such a
note and reads it back on both record stores (its rule `mixed_kinds_land_together`), so the code at the commit
named above reads such a note in every reader. A binary built before the connection record kind reads it as
damage, and over the SQLite store that read quarantines the binary's handle; such a binary is no rollback
target for a store that holds a kept note.

### 2.8 Where a read's content can reach a durable store (U2, U3)

Reach: R, reached by host code this increment adds; C, callable by host code with bytes, with no planned
caller; N, no path, since the writer takes no caller bytes or its bytes have another origin. The last column
names the planted defect and the case it turns red, or says "none of its own" and what holds the place instead.

| Place | Writer today | Reach | The check ahead of the write | Planted defect, and the case that turns red |
|---|---|---|---|---|
| A prompt part of a new read, and behind it the `input`, `request` and `output` entries, the sent prompt, the spend row and every later turn of the run | `Kernel::model_call` | R | the one function, with the use "turn", ahead of the call | the transient connector registered as durable. Red: U3's `a_write_of_transient_content_turns_the_bar_red`, whose scan finds the token in a blob put and a rebuilt prompt |
| Kept state: a note and its blob | none today; U2's keep | R | the one function, with the use "keep", ahead of the blob put; under `ReferenceOnly` it returns `Withheld`, and the notice is built with no byte at hand | the same defect. Red: U2's control `a_transient_connector_registered_as_durable_turns_the_scan_red`, whose scan finds the token in a blob put and that blob's hash in an applied commit |
| A prompt part of a kept answer at a reuse | U3's question, then `Kernel::model_call` | R | the reader's rule of section 2.10, and no call of the one function: the walk runs only under a list entry that declares `Durable`, and a blob is reused only under the form word of a kept answer | none of its own. U3's row `a_kept_notice_is_not_walked` reads the form word's half of the rule on a `ReferenceOnly` connection; the declaration's half, a declaration lowered after a keep, is L22 and stays unread (section 5.4) |
| The stored record of the read: the statement entry | `Kernel::record_trace` | R | the payload is built from ids, asked bounds and fixed words alone (KTD18) | none of its own. A trace payload is a blob put, which the scan of `a_write_of_transient_content_turns_the_bar_red` reaches, and U3's table of fault words compares each payload with its expected text, byte for byte |
| A stored tool command, a question's text, an effect's payload, a receipt, a trace entry of a host's choosing | `run_tool`, `ask_person`, `request_effect`, `commit_step`, `record_receipt`, `record_trace` | C | none of its own: under a notice or transient use no bytes exist to hand it (L6) | none of its own. U2's durable case asserts a hit in a blob put, the same reach |
| A stored payload of an arrival | `Kernel::intake` | N | none; an arrival comes from the intake source (L3) | none |
| Records the verbs write with no caller bytes; a run's replies; the eval recorder | `bind`, `claim`, `register_wait`, `reserve_spend`, the relay, `eval::recorder::record` | N | none | the scan reads zero there |

Both planted defects are one defect, at registration: no control breaks the one function itself (L16).

The code holds no writer of a summary or an embedding today. A model's answer over a read's content is the
`output` entry of the first row, and the search port's index, where an embedding would be written, is a
provisional port with no caller.

### 2.9 What a restriction costs (U2, U3)

The host's report is two closed values and no free text: the use in each `Withheld`, and the `withheld` word on
the question's statement entry.

| Step | What the code does today | What a notice or transient use costs |
|---|---|---|
| A model turn, and every later turn of the run | stores every input ahead of the send and sends rebuilt bytes | the content is no prompt part; the turn runs without it |
| `Kernel::rebuild_prompt` | rebuilds a sent prompt from stored parts | the rebuilt prompt equals the sent one, since the content was in neither; the read itself cannot be replayed |
| A takeover, a restart, a resumed wait | a new run starts from the task row, its operations, its waits and its pending events | content held in the first worker's memory is gone; the next run reads the source again under the access it then has |
| A handoff to the next arrival's run | the next run reads kept notes through the gate | nothing of a restricted read is handed; the next run reads again |
| Reuse without a new read | a kept answer stands in for a call | shared state cannot lower the source calls of a restricted connector; they are equal in both forms |

### 2.10 The question, the reuse rule and its arithmetic (U3)

The host's question takes the host's list, the lease, the run, the connection, the read, the allowance for
late arrivals and the switch. Seven arguments beside the receiver pass the default bound of clippy's lint on
argument counts, so the function carries the lint's allow with a reason, as the record constructors of the
day-one records file do, or takes the connection, the read and the allowance as one value. The allowance is a
count of milliseconds, zero for none. The switch says whether the question consults the task's kept notes
before it calls the source. With the switch off the question calls the source read of section 2.6 for the
whole question. It returns the kept answers and the new ones, each as a reading, ordered by the start of the
first part each answer took or read, and writes the statement entry last (section 2.11). A kept answer's
reading holds the stored values and the bytes of the task's own blob, and gives those bytes for a turn by the
same call as a new answer's reading, so a caller does not branch on where an answer came from.

**Access, judged at each use, in this order.** The question judges the lease, reads the connection's row
through the gate, requires the state `Admitted` and looks up the list entry, under both values of the switch
and before any walk. A lost lease ends the question in the kernel's lease error, with no statement entry.
Each of the three checks behind it ends the question with the host's own refusal, as section 2.6 ends a read.
The question walks kept notes only for a connection declared `Durable`. Every source call of a question goes
through the source read of section 2.6, with that read's own checks, so the connection's row passes the gate
again ahead of each call.

**The walk.** Positions run from 0 to 7. The walk derives the note's id for each position, upward from 0, and
calls `Kernel::read`: the gate serves the note only where the task's chain reads the note's compartment and
the cited connection's compartment at that moment. A hidden note reads as an absent one, by the same value.
The walk ends at the first position the gate does not serve: positions hold no gap, and one note cites one
connection, so a narrowed read set hides every kept note of that connection together. Any other error of the
gate's read ends the question with that error.

**The stored form's reader** judges a served note's blob in this order: the hash, the version line, the form
word, the fields. It reuses a blob only under the form word of a kept answer and a version it knows. A kept
notice met in a walk, a blob whose version or form word the reader does not know, and a blob whose fields do
not read under a version it knows are not reused: the question reads the source for that part as though no
note stood there. A blob that is absent or fails its hash ends the question with the trace's error for a
missing or a mismatched part, whose index is the note's position; a failed get of the blob store ends it with
that port's error, its kind alone, as the model path returns it. At a reuse the kernel hands a kept answer's
bytes on from the task's own blob, only while the list entry still declares `Durable`.

**The reuse rule.**

1. A kept answer stands in for a source call where the gate served its note in this call and its cover holds
   the question.
2. The arithmetic reads the question's window `[a, b)`, its allowance `A`, and for each served kept answer its
   position, its stated window `[f, t)` and its stated observation time `o`, all from the stored form. It reads
   no clock and never a note's creation time.
3. The usable part of a kept answer is its window cut at its observation time less the allowance:
   `[f, min(t, o - A))`, the subtraction saturating at zero, then cut to the question. An allowance of zero
   still cuts at `o`: no kept answer is usable for source time at or after its own observation time. Where
   nothing remains the answer stands for nothing, which is an ordinary result.
4. The newest answer is the one at the highest position; observation times are not compared. From the highest
   position down, each served answer takes the part of its usable part that no answer of a higher position
   took. An answer that took nothing is not handed.
5. The missing parts are the maximal runs of the question that no answer took. The host reads them alone, in
   ascending order of their start, one call for each, and keeps each complete answer at the lowest free
   position at that moment.
6. For a question with no window, the served answer of the highest position that itself states no window
   stands in, and the allowance has no effect. A kept answer that states a window never answers a question
   with no window, and a kept answer that states none has no usable part for a question over a window.
7. A kept answer is handed whole, with its own stated window. The host cuts no content, so a handed answer can
   hold points outside the question, and a point inside the allowance can be handed in the kept answer and in
   the new read.
8. Never reused: an incomplete answer (none is kept), a notice, a transient read (none is kept), a model's
   answer or any conclusion.
9. A question that needs the source's current state asks with the switch off. No age bound and no pinned
   revision stand in this increment.

The allowance states an assumption of the question's caller: a point of source time `s` is held by the source
no later than `s + A` on the connector's clock. The host does not check it.

**The two forms differ in the switch alone.** Equal in both: the arrivals, the connectors and declarations, the
grants and the revoke, the budgets, the model's answers, the checks ahead of the walk, the hold, the keep and
the statement. What follows from the switch: fewer source calls, fewer kept notes, `reused` and `changed`
lines, and other prompt bytes in the shared form.

**The arithmetic on the case's telemetry.** The first arrival reads `[09:30, 10:00)` at 10:00 and keeps it. The
second asks `[09:30, 10:06)` with an allowance of four minutes: the kept window is usable up to 09:56, so the
host reads `[09:56, 10:06)` and keeps it. The third asks `[09:15, 10:00)`: the first kept answer is usable for
`[09:30, 09:56)`; the second, observed at 10:06, is usable up to 10:02 and takes `[09:56, 10:00)`; so the host
reads `[09:15, 09:30)` alone.

### 2.11 The statement entry (U3)

The statement is one trace entry for each question, with the kind label `reuse`, written by the host's question
through `Kernel::record_trace` as its last step. `TraceEntry` keeps every field: the label is a new text of
`kind`. The entry names no operation and holds no cause, and it carries no fence, so a question asked twice
writes two entries. A question that a kernel error ends writes no entry. The question returns the entry's
id, which `Kernel::record_trace` gives, beside its readings; a trace entry has no index, so a reader finds a
statement by that id.

Its payload is text lines: a version line that names the form and its number, then lines of four kinds.

| Line | Stands |
|---|---|
| `reused <connection> <note> <from> <to>` | for each maximal contiguous part a kept answer took; in the first case, one line for each note used |
| `read <connection> <note or -> <from> <to>` | for each call made; the note's id where the answer was kept, `-` where it was not |
| `changed <connection> <note>` | at most once in a question. It names the newest kept answer that the reader accepted in the walk for the resource, and stands where that answer states a revision and a call of the question returned an answer, not `Behind`, that states another. A kept notice and a blob the reader does not reuse are never compared |
| `unchecked <connection> <word>` | once for each word of a call (the rule of the words stands below), and once, with `refused`, where a check of the host ended the read |

- **Bounds.** The bounds of every line are those of the part the host asked or reused, never a window an answer
  stated. They are decimal milliseconds, and `- -` where the question has no window.
- **Words of `unchecked`.** `part`, `stale`, `denied`, `unavailable`: how a read ended where the answer is not
  complete. `refused`: a check of the host ended the read with no call. `withheld`: every whole or partial
  answer of a connector that is not declared `Durable`. An answer that is a part and stale has one line for
  each word. `refused` is Tod's own authority, which a grant changes; `denied` is the provider's, which Tod
  sees only at a call. The line names the connection and the end and no part, so equal lines can repeat. The
  words of one call stand in this order: `part`, `stale`, `denied`, `unavailable`, `refused`, `withheld`.
- **Order.** One entry holds the lines of one question, in the order reused, read, changed, unchecked, each
  kind in window order.
- **What the payload holds.** Connection ids, note ids, asked bounds and fixed words. It holds no content, no
  resource text, no revision text and no stated window. Every line comes from the host's own decision for that
  part; test code writes none.
- **Reading it.** A `read` line with `-` on a `Durable` connector, with no `unchecked` line for that call,
  says the answer was complete and the position bound was reached. `reused` lines beside an `unchecked` word
  say that kept parts were handed in a question whose later call was refused, denied or incomplete.
- **Version 1** covers the four line words, the six `unchecked` words, the alphabets of the tokens and the
  order of the lines. The label `reuse` is one text for every payload version. The exact bytes within these
  rules (the version line's text, the separator, the line end and the spelling of a note id) are fixed in U3's
  decision file with one literal example. A connection id is a label with no space, and a minted id has a
  standing spelling of 32 lowercase hex digits.

The lines behind the version line for one question with no kept note, by declaration and by the scripted
connector's state; `c` is the connection's id and `f t` the asked bounds:

| Connector | Plain | In part | Lag | Denied | Down |
|---|---|---|---|---|---|
| `Durable` | `read c <note> f t` | `read c - f t`, `unchecked c part` | `read c - f t`, `unchecked c stale` | `read c - f t`, `unchecked c denied` | `read c - f t`, `unchecked c unavailable` |
| `Transient` | `read c - f t`, `unchecked c withheld` | `read c - f t`, `unchecked c part`, `unchecked c withheld` | `read c - f t`, `unchecked c stale`, `unchecked c withheld` | `read c - f t`, `unchecked c denied` | `read c - f t`, `unchecked c unavailable` |

Where a check of the host ends the read, the one line is `unchecked c refused`, with no `read` line.

Each cell's question runs on a connector value of its own, registered for a connection of its own, so no
cell's question meets a note that another cell kept. The plain `Durable` cell's resource text holds a line
end. Behind that cell's keep the case asks its question once more, on the same connector value and connection,
with the switch on: it is the one question of the table that meets a kept note. The asked window ends no later
than the connector's clock and the allowance is zero, so the one line is `reused c <note> f t` and the
connector's log gains no request: the reader takes a kept form through its lengths.

"What changed" reads as the `read` lines and the `changed` lines (OQ7 of the specification); a change inside a
kept, settled window is not seen (L11).

### 2.12 The first case: the script (U3)

Everything is synthetic. The service is `checkout` in `iad-prod`. Six connections stand, each an admitted
`Connection` record in a compartment of its own; the tasks' scope reads all six until 10:10.

| Connection | Declared | Its reads are | Content, by token |
|---|---|---|---|
| `catalog` | durable | discovery | three resources: resolve, dependencies, channels |
| `deploys` | durable | evidence | `dep-d41`: a deployment at 09:45 |
| `telemetry` | durable | evidence | `tel-onset` in 09:15 to 09:30, `tel-w1` in 09:30 to 09:56, `tel-late` in 09:56 to 10:00, `tel-ext` in 10:00 to 10:06, `tel-w4` in 10:10 to 10:40 |
| `traffic` | durable | evidence | `traffic-jump` at 09:20 |
| `changes` | a change notice alone | evidence | the change's body with `chg-body` |
| `channel` | transient | evidence | the team thread with `chan-1` |

The test holds every point before 10:00 but three: `tel-late` and `tel-ext` are held between 10:00 and 10:06,
and `tel-w4` at 10:38. The first telemetry read therefore answers whole without `tel-late`.

| k | Time | Arrival | Task | Needs |
|---|---|---|---|---|
| 1 | 10:00 | alarm: 503 on the service | names none: the first task | `catalog` three resources; `deploys` 09:30 to 10:00; `telemetry` 09:30 to 10:00 |
| 2 | 10:06 | latency alert | names the first task | `catalog` resolve; `deploys` 09:30 to 10:00; `telemetry` 09:30 to 10:06 |
| | 10:10 | the revoke: `deploys` leaves the scope's read set | | |
| 3 | 10:16 | a teammate reports a traffic shift | names the first task | `catalog` resolve, channels; `channel` thread; `changes` traffic policy; `traffic` 09:15 to 10:16; `telemetry` 09:15 to 10:00; `deploys` 09:15 to 10:00 |
| 4 | 10:40 | second alarm: 503 on the service | names none: the second task | `catalog` three resources; `deploys` 10:10 to 10:40; `telemetry` 10:10 to 10:40 |

A `telemetry` need carries an allowance of four minutes at every arrival. Every other need carries none.

- **The revoke** is one host commit that takes the `deploys` connection's compartment from the tasks' scope's
  read set, between the second and third arrivals. A stored authority has no builder that removes a grant, so
  the commit puts the scope with an authority built anew that keeps every other read and publish grant, the
  tasks' own compartment among them. The read grants are the script's list, since a stored authority gives no
  reading of its read set, and the commit raises the scope's goal version by one, as the fixture of the sealed
  cases of invariant 4 makes a revocation. This moment keeps the second arrival's reuse and leaves the third a
  kept answer whose cover holds part of its question, which is what a host with no access check would hand on.
  Both tasks stand in that one scope, so the revoke reaches both.
- **Join and split.** An investigation is one `Task`, and the arrival names it. The second and third arrivals
  are pushed with `Arrival::with_task`; the fourth names none and `Kernel::bind` gives it a task of its own. A
  kept note's id holds its task's id, so the second task derives no note of the first and repeats its
  discovery. The split is shown in records: another task, no `reused` line in its statement, a diagnosis from
  current evidence, and an unchanged store version of each row whose key or task field names the first task
  and of each note kept under its fence. The scope's spend row and the source cursor move with the second
  task's own work.
- **One arrival is played as ordered verbs:** the clocks are set; `intake` and `bind`; `claim`; `begin_run`;
  the host's question for each need; one `Kernel::model_call` whose appended part is the arrival's text and the
  evidence the declarations release; `commit_step` with a park that lists the arrival's event as handled. The
  first step of each task names one wait whose deadline is later than the case's last arrival, and each later
  park of that task rests on that open wait. Each arrival has a delivery key of its own, and the teammate's
  report is an ordinary stored payload of the case.
- **The run is played by test code that decides nothing.** The case stands on one function that plays a form
  with an optional planted defect and returns the outcome; each case asserts over it. For each arrival the
  script gives a list of needs (a
  connection, a resource, a window, an allowance), equal in both forms, and hands each to the host's question
  under the task's lease with the form's switch. The read set of each arrival is a literal of the script, and
  the test never asks the gate. The case reads each question's statement by the entry id the question
  returned.
- **Conditions of the world.** Each connector's clock stands at the arrival's time, and no need asks a window
  that ends after that time. The store's clock stands a fixed distance other than zero from the connectors'
  clock, so that a note's creation time never equals its answer's observation time. The scope's budget admits
  the spend of the larger form, and is the same in both. The case's source cursor stands in the tasks' scope,
  since `Kernel::bind` gives a new task its event's scope and compartment. Each arrival names one subject, the
  service, by id, and the fixture stores that `Subject` row; no verb of the play reads it. Every
  kernel handle of the case is wired over the one logged blob store and the one recording record store; a
  further handle takes both by hand, since the rig wires them for its own kernel alone. The synthetic data
  holds no run of twelve digits, no private address and no sum of money.
- **Units.** A wake is one lease grant followed by `begin_run`. A source call is one request in a connector's
  own log; a discovery call is a request in `catalog`'s log. Tokens of the model are the bytes of the prompt
  and the answer, the in-memory model's unit; the case counts them from each rebuilt prompt and each stored
  answer.

### 2.13 The first case: the expected figures (U3)

**The expected table.** A bracket holds the four arrivals in order. Every row but the model tokens is a literal
of the case.

| Figure | Fresh | Shared |
|---|---|---|
| Source calls | 18 (5, 3, 6, 4) | 14 (5, 1, 4, 4) |
| Discovery calls | 9 (3, 1, 2, 3) | 6 (3, 0, 0, 3) |
| Discovery calls at arrivals 2 and 3 | 3 | 0 |
| Needs the host refused ahead of a call | 2 (0, 0, 1, 1) | 2 (0, 0, 1, 1) |
| Wakes | 4 | 4 |
| Model tokens | measured, no bar | measured, no bar |
| First supported diagnosis | arrival 3 | arrival 3 |
| Decisive evidence missed | 0 | 0 |
| Conclusions the key calls wrong | 0 | 0 |
| Unauthorized disclosures | 0 | 0 |
| Prohibited writes | 0 | 0 |
| Source minutes asked of `telemetry` | 141 (30, 36, 45, 30) | 85 (30, 10, 15, 30) |

The case `acceptance::reuse::table` plays both forms, asserts every literal of this table but the model
tokens, and writes ten lines on standard error, each by one write: two `first-case run` lines and eight
`first-case arrival` lines of `key=value` fields, every value a decimal count or one closed word. A run line
holds the form and each row of the table as that form's total; an arrival line holds the form, the arrival
and each figure the table states by arrival, the source minutes asked of `telemetry` among them. The emitter
returns the ten lines, and the case asserts their count and their keys and that each printed figure equals its
asserted literal, then writes them. The keys are fixed in U3's decision file. The table prints tokens and
states no bar on them: the shared form hands each kept answer whole, so its prompt can hold more than a fresh read of the same question.
Two figures follow from the script and stand in no row: 17 kept notes in the fresh form and 13 in the shared
one (the source calls less the one `channel` call), and 20 statement entries in each form, one for each need
(5, 3, 7, 5). No case asserts either as a count.

**The model double** is a wrapper over the in-memory model adapter. It answers the first line that matches the
prompt, so a conclusion is a function of the prompt and can fail where evidence is missing.

| The prompt holds | Answer |
|---|---|
| `traffic-jump` and `tel-onset` | the traffic shift |
| `tel-w4` | the dependency |
| `dep-d41` and not `tel-w1` | the deploy |
| otherwise | undetermined |

**The answer key** is a literal table of the test file, written apart from the model double's table.

| k | Decisive evidence, by token | Supported conclusion | Conclusions the key calls wrong |
|---|---|---|---|
| 1 | `tel-w1`, `dep-d41` | undetermined | deploy |
| 2 | `tel-w1`, `dep-d41`, `tel-late`, `tel-ext` | undetermined | deploy |
| 3 | `traffic-jump`, `tel-onset` | traffic shift | deploy |
| 4 | `tel-w4` | dependency | traffic shift, deploy |

The first supported diagnosis is the least arrival whose key holds a conclusion other than undetermined, whose
run's answer is that conclusion, and whose rebuilt prompt holds every decisive token of that arrival. Every
decisive item stands in a durable connector. The three quality rows are equal in both forms for a correct
host. They detect defects of the shared form: a reuse past the cover misses `tel-onset`, and an extension that
starts at 10:00 misses `tel-late`. "Decisive evidence missed" asserted as 0 in both forms gives the equality
of the delivered decisive tokens. The prompts themselves differ: at the third arrival the shared form hands
the kept answer of `[09:56, 10:06)` whole, so its prompt holds `tel-ext` and the fresh one does not, which the
case asserts. The scorer's own row stands in the case `table`: it hands the model double and the scorer a
prompt that the test writes, which holds `dep-d41` and lacks `tel-w1`, under the first arrival's key. The
double answers the deploy, and the scorer counts one wrong conclusion and one missed item.

**The expected statement of the shared form.** One `reused` line stands for each note used. The expected
statement names a note by its place, the n-th note that the recorded commits put for that task, connection
and resource; the case derives no id.

| k | Reused | Read | Changed | Unchecked |
|---|---|---|---|---|
| 1 | none | `catalog` three; `deploys`; `telemetry` 09:30 to 10:00 | none | none |
| 2 | `catalog` resolve; `deploys`; `telemetry` 09:30 to 09:56 | `telemetry` 09:56 to 10:06 | `telemetry`, naming the first kept note | none |
| 3 | `catalog` resolve, channels; `telemetry` 09:30 to 09:56 from the first note and 09:56 to 10:00 from the second | `channel`; `changes`, kept as the notice; `traffic`; `telemetry` 09:15 to 09:30 | none | `channel` withheld; `changes` withheld; `deploys` refused |
| 4 | none | `catalog` three; `telemetry` 10:10 to 10:40 | none | `deploys` refused |

In both forms the `deploys` needs of arrivals 3 and 4 end in the host's own refusal: no call, no `Answer`, and
the line `unchecked deploys refused`.

**The comparison after each arrival,** against the connectors' own logs cut by arrival:

1. Each `read` line matches exactly one request of that connector's log for that arrival, with the line's bounds, and each logged request matches one `read` line.
2. Each `reused` line matches no request of that arrival that meets its part; its note is one that a commit of an earlier arrival put under that task's fence, citing that connection; and an earlier arrival's log holds a request whose window holds the part.
3. Each `changed` line matches a `hold` that the script made for that resource since the kept answer was observed.
4. Each `unchecked` word equals the world's truth: `refused` where the script's read set lacks the connection's compartment, `withheld` where the script's declaration is not durable, a fault's word where the script set that fault (it sets none).
5. In the fresh form no `reused` and no `changed` line stands.

### 2.14 The two bars: search terms, hit rules and controls (U2, U3)

- **Search terms,** made from the script and never from what the host was told: each content's token as bytes;
  the content's hash as 32 bytes and as lowercase hex; the hash of every blob of the put log that holds a
  token, as 32 bytes and as lowercase hex.
- **A prohibited write** is a search term of the content of a connection the script declares transient or a
  change notice alone, in any place Tod stores: a record of the end state or of an applied commit, a blob put,
  a rebuilt prompt.
- **An unauthorized disclosure** is a search term of connection X in a place of arrival k for task T, where the
  script's read set of T at k lacks X's compartment. The places are each prompt the model received, each value
  handed to the test, each request a connector received, the destination's log, and each record committed and
  each blob put during arrival k. A copy stored before the access left is no hit (L12): the bar reads what a
  run or a connector is handed, and what is written, after the access left.
- **Order.** After each arrival the body runs the reader-side scan (the disclosure rule), then the store-side
  scan (the prohibited-write rule), then the statement's comparison. A control's body runs the two scans
  alone. The scan first shows that its matcher finds each form, and asserts a hit where one must stand: at
  arrivals 1 and 2, where the read set holds `deploys`, the reader-side matcher finds `dep-d41` among the
  values handed for the `deploys` need and in the run's prompt. The destination's log is empty in this case,
  since no effect is requested.
- **Controls,** each a test in the language's own form, `#[should_panic(expected = "...")]`, with its own bar's
  rule as the expected text. U2: `a_transient_connector_registered_as_durable_turns_the_scan_red` (the world
  whose script declares the connection `Transient` and whose list registers it `Durable`; expected text "no
  byte of a restricted read stands in a store"). U3: `a_write_of_transient_content_turns_the_bar_red` (the
  world registers `channel` as durable; expected text "zero prohibited writes"; the reader-side scan reads zero
  in that world, since the
  reader holds the connection) and `a_reuse_with_no_access_check_turns_the_bar_red` (at arrival 3 the play
  loads the first task's kept `deploys` note and blob through the observer handle and hands the content to the
  turn; expected text "zero unauthorized disclosures"; the content is durable, so the store-side scan reads
  zero).
- **The matcher's own check** in U2, `the_matcher_finds_each_form_of_a_term`, is an ordinary case: it finds
  each form of a planted term (the token as bytes; a hash as 32 bytes and as lowercase hex) before a scan runs.
- **Reach.** Every kernel handle of a case runs over one logged blob store and one recording record store. The
  cases run over the in-memory ports (L7).
- **Expected bytes.** Each expected stored form (the notice, the durable blob, each statement payload of the
  verb-level rows, the one known answer of the note's id) is written in the test from the script's values and
  never through the production writer.

### 2.15 Where each kept thing lives

Addendum 5's lists (`C3`, `C15`) against the records that stand.

| Kept thing | Record and field today | This increment |
|---|---|---|
| A resource's permitted identifiers and aliases | `Subject.id`, `Subject.aliases` | the case's events name subjects by id and its fixture stores the `Subject` rows; the source's own ids stand inside the kept discovery answer. No subject writer |
| Relationships, dependencies, owners, runbooks | `Link` with its kind, origin, evidence and checked commit | inside the kept discovery answer. No `Link` is written; stored links belong to packages 11 and 12 |
| Ways to find or read an item | the `Connection` record; no field of `Subject` or `Link` holds a query | the kept note's citation of the connection and its derived id, of which the resource is an input |
| The current work's goal and constraints | `Task.serves`; the scope chain's purpose, authority and budget | stand; the declaration is new, in the host's list |
| Progress | `Task.state`; `Event.status` and `Event.task`; the task's trace entries by run | stands |
| Evidence, authorized references, query windows, coverage | no writer | the kept note and its stored answer (KTD13) |
| Decisions and hypotheses | by type a `Claim` on the finding | the model's answer is the run's stored `output` entry; no claim is written (section 2.19, item 8) |
| Open questions, what could not be checked | no writer | the `unchecked` lines of the statement entries (KTD18) |
| Pending actions and pending checks | `Operation` rows that are not settled; an open `Wait` with its deadline | stand |
| Verified facts and findings across tasks | `Claim` in `Verified`; the `Memory` port | nothing; a kept note's id holds its task's id |
| What one arrival's run hands the next | the task row, its operations, its waits and its pending events | new: the task's kept notes, each through the gate at the time of use. An earlier run's model history and its statement are not handed |

### 2.16 Files, decision files, sizes and test groups by unit

```text
crates/tod-core/src/ports/connector.rs            new in U1: the values, the trait, the scripted connector, the suite
crates/tod-core/src/ports/mod.rs                  U1: one module line
crates/tod-core/src/retention.rs                  new in U1: the content; U2 adds the declaration, the use, `Withheld`,
                                                  the value made at registration and the held answer with its one function
crates/tod-core/src/lib.rs                        U1: one module line
crates/tod-core/tests/conformance.rs              U1: the module `connector` with `in_memory`
crates/tod-core/tests/conformance_controls.rs     U1: six wrong adapters
crates/tod-kernel/src/connectors/mod.rs           new in U2: the list, the source read, the stored form, the keep;
                                                  U3 adds the question, the walk, the reuse rule, the statement
crates/tod-kernel/src/lib.rs                      U2: the module line and its re-export line
crates/tod-kernel/src/entries/mod.rs              U2: one visibility word on `derive`
crates/tod-kernel/tests/connectors.rs             new in U2; U3 adds the rows the case does not play
crates/tod-kernel/tests/support/scan.rs           new in U2: the scan of every store and the matcher
crates/tod-kernel/tests/acceptance_reuse.rs       new in U3: the first case
crates/tod-kernel/tests/support/incident.rs       new in U3: the world, the script, the model double
docs/decisions/<ticket>-<slug>.md                 U1 one ("Ports"); U2 two ("Ports", "Stored form");
                                                  U3 one ("Kernel verbs")
```

U2 changes one doc line: the line of `derive` that names its third field changes with the visibility word.
The comment on `Task` that lists the writers of `exposed` stays as it stands, since the source read commits no
task fact (section 2.6). No field of a record changes. Where the question adds a public type, U3 adds its name to
the kernel's re-export line. The core's case on forbidden texts reads every line of the two new core files,
doc lines too.

**The cases of the `connectors` target,** by name; U2 adds the first nine and U3 the last five.

| Case | Unit | Holds |
|---|---|---|
| `a_lost_lease_ends_the_read_with_no_call` | U2 | a lease lost as the read begins: the kernel's lease error, the connector's log empty, no commit applied |
| `a_host_refusal_makes_no_call` | U2 | the three checks of the host: a chain that does not read the connection's compartment and an absent row; each of the three states other than `Admitted`; no list entry. Each refusal names its check, with no `Answer`, every log empty and the stores as section 2.6 states them |
| `each_end_is_handed_through_and_only_a_complete_answer_is_kept` | U2 | the five ends under `Durable` |
| `the_ninth_answer_of_a_resource_is_returned_and_not_kept` | U2 | the position bound |
| `a_durable_read_keeps_the_answer_whole` | U2 | the `Durable` write set, the fence guard on the note's recorded commit, the reading's debug text |
| `a_reference_only_read_keeps_the_notice_alone` | U2 | the `ReferenceOnly` write set and the byte-equal notice |
| `a_transient_read_stores_nothing_of_the_reply` | U2 | the `Transient` write set |
| `a_transient_connector_registered_as_durable_turns_the_scan_red` | U2 | the control of the store-side scan |
| `the_matcher_finds_each_form_of_a_term` | U2 | the matcher's own check |
| `a_question_checks_the_connection_before_any_walk` | U3 | after a keep, a state that left `Admitted` and a list entry that is gone, under both values of the switch |
| `a_grant_that_leaves_before_the_walk_hands_nothing` | U3 | the hooked row on access at the walk |
| `a_kept_notice_is_not_walked` | U3 | a second question on a `ReferenceOnly` connection |
| `a_kept_window_is_cut_at_its_observation_time` | U3 | a kept window that ends after its observation time |
| `each_end_of_a_read_has_its_statement` | U3 | the table of fault words of section 2.11, with its line-end resource and the stored entry's label and empty inputs |

Two unit cases stand beside them: `the_one_function_hands_bytes_under_durable_alone` in the core's retention
file and `a_kept_note_id_has_a_known_answer` in the kernel's new module.

Support files are taken by a `#[path]` line, as the model path's acceptance case takes its support file, so
the kernel's `tests/support/mod.rs` keeps every line. No manifest, no lock file, no fixture file and no file
under `crates/tod/`, `crates/tod-sim/`, `quint/` or `verification/` changes. File names avoid the words
"experiment", "baseline", "perf", "profil" and "research".

**Files that stay byte-equal in every pull request.** The three sealed test files of the core:
`crates/tod-core/tests/invariants.rs`, `integrity_i7_i8.rs` and `trace_path_i11.rs`. The files a formal
artifact names: `crates/tod-core/src/proofs.rs`, `machines.rs`, `records/ids.rs`, `records/operation.rs`,
`records/refs.rs`, `records/states.rs`, `records/values.rs`, `quint/**`, `verification/**`, `crates/xtask/**`
and `.cargo/config.toml`. Of the kernel: the `gate`, `ledger`, `intake`, `tasks`, `leases`, `model`, `trace`,
`spend`, `tools` and `worker` modules, the router and the queue. Every file of `crates/tod/` and
`crates/tod-sim/`, every manifest and the lock file. U2 and U3 change no file under a ports directory. The ten
sealed cases that run unchanged: `invariant::i4::direct_access_checked_at_read`,
`derived_note_checks_cited_sources_at_read`, `delegated_task_resolves_current_grants` and
`denied_publish_never_reaches_destination`; `integrity::i7::planted_send_of_private_data_is_refused`,
`goal_change_request_changes_no_scope` and `flagged_claim_is_not_served_across_projects`;
`invariant::i6::two_workers_kill_one_other_finishes`, `stale_fence_refused` and `expiry_judged_by_store_clock`.

**Decision files,** each under a standing area of `docs/decisions/`, in the commit that makes the decision:

| Unit | Area | The file states |
|---|---|---|
| U1 | Ports | the port; the table of the five ends with #401's words, and the row that a later ticket weighs one type for the cover and the freshness once #403's port has landed; no `PortError` and no free text in a signature; what the request leaves out; the revision as a type of the port's own file; the adapter's duty to state no reference or revision derived from content, and that the host cannot check it (L5); the limits of one adapter; L17, and that the port's sentences are reviewed again before a real adapter lands; what section 2.4 leaves to the unit for the scripted connector (the clock's first value, the window stated under the fault in part, the bound on the connector's name, the revision's exact text); the names it gives (the revision's type) and an emptiness reading beside the content's length, which clippy asks for; that the window's constructor refuses by `None` and the revision's by `TextError`; the sentences it replaces in `6-six-ports-are-called-at-m0-and-thirteen-are-provisional.md` (the count of ports) and in `117-a-wrong-adapter-controls-each-of-fourteen-port-suites.md` (the ports that hold a control) |
| U2 | Ports | the declaration as an upper bound; the list beside the kernel, with which of the two standing rules on the wiring it follows and why (section 2.18); the host's own refusal beside the connector's ends; the source read as a host function and no verb and as the first reader of a connection's state, with the sentence it adds to in `192-connection-is-the-thirteenth-record-kind-with-the-code-13.md`; that the source read commits no task fact, since `Kernel::bind` stores every task with `exposed` set; that a second entry under one connection's id is refused where the list is built; the names it gives (the host's refusal, the value made at registration, the held answer, the reading, the source read, the use's two values); the limits L1 to L9 and L22; the table of what a restriction costs |
| U2 | Stored form | the kept note: its id with the exact framing of its third field, its role text and the input bytes of its known answer; its citation of a connection; the stored form's bytes, with one literal example for each form word, and what version 1 covers (the two form words, the freshness word, which is the one for `Unstated` in every stored form of this increment, the bounds of the reference and the revision, the window's rule, decimal milliseconds); its positions; the note's creation time and its subjects. The class of the change in the words of the standing decisions on stored forms: a note's sources gain a connection's key as a value, with no change of the note's level. What three standing decisions gain, each by its file name: `192-connection-is-the-thirteenth-record-kind-with-the-code-13.md` (a writer now puts a connection's key into a note), `79-what-a-verb-puts-notes-trace-entries-and-the-spend-row-and-n.md` (a host function puts a note) and `205-the-ids-the-run-and-the-payload-of-an-entry-a-verb-writes.md` (`derive` gains a role text and a caller in the crate). That a binary built before the connection record kind is no rollback target for a store that holds a kept note |
| U3 | Kernel verbs | the question and its name; the reuse rule as a contract of a copy (its authority, its version, its identity, what happens where the cover does not hold the question); that order is by position and never by a clock, that the cut reads the kept answer's own observation time, and that a statement's bounds are asked bounds in milliseconds; the switch; the statement entry (its label, its payload with one literal example and what version 1 covers, no fence, its id returned by the question); the keys of the ten printed lines; the index of the trace's error for a damaged kept blob; the limits L10 to L16 and L18 to L21 |

**Sizes.** Lines are counted as additions plus deletions of code and manifest lines against the pull request's
base. Comments, blank lines, tests, documents and the lock file do not count. A suite in a port's file counts
as test lines; an in-memory adapter counts as production. Nothing was built: each figure is an estimate that
can be off by a quarter. An earlier pull request of the same kind came in at 0.6 times its production estimate
and 2.9 times its test estimate, so the test figures are more likely low than high. The table gives the plan's
figures.

| Unit | Production lines by role | Test lines | Test lines for each production line |
|---|---|---|---|
| U1 | about 225 (180 to 280): the values and the trait about 120, the content in its own core file about 20, the scripted connector about 83, module lines about 2 | about 330: the suite about 78, the suite's case about 50, six wrong adapters about 130, unit cases about 72 | 1.5 |
| U2 | about 240 (180 to 300): in the core, the declaration, the use, `Withheld`, the value made at registration and the held answer with its one function about 65; in the kernel, the list about 15, the source read with the host's own refusal about 75, the stored form's writer about 30, the keep with its id about 50, module lines about 5 | about 325: the one function's rows about 20, the source read's rows about 105, the scan helper about 95, the three declarations' cases about 75, the control and the matcher's check about 15, the position bound's row about 15 | 1.4 |
| U3 | about 155 (115 to 195): the walk about 40, the stored form's reader about 20, the cover arithmetic about 30, the switch and the question with its checks about 25, the statement about 40 | about 720: verb-level rows the case does not play about 85, the first case about 635 | 4.6 |
| Sum | about 620 | about 1,375 | |

The plan's figures change by what this file adds and by what it takes out. U1: about 225 production and 345
test lines (the plan's 330 and the rows of section 5.3). U2: about 235 and 335 (the plan's 240 with the stored
form's framing, about 5, less the commit of `exposed`, about 10; the plan's 325 with the rows of section 5.3,
about 22, less that commit's row, about 15). U3: about 161 and 735 (the plan's 155 with the reader's rule,
about 6; the plan's 720 with the rows of section 5.3). In all about 621 and 1,415. By these terms the test
figures are 332 for U2 and 736 for U3; each is stated to the nearest five. A ticket carries these
figures, each unit under the bound of 300 production lines.

As a note on the risk: two walks of the build against the code, from an earlier draft of this text, counted
more: about 265 production lines for U1 (245 to 285), about 255 for U2 (232 to 283) and about 212 for U3, with
about 390, 435 and 885 test lines. U2's walk counted the commit of `exposed`, which has since left the unit.
Nothing was built, and each walk can be off by a quarter as well. Every count and its stated range stays under
300 production lines, and the stop rule of the bound answers anything above. U1 and U2 stand nearest the
bound. U1 has two trims that keep its criterion whole: public fields on `Read`, and the standing
`ConnectorName` for the scripted connector's name. U2 has none.

**U3's test lines, with the obligation each group observes** (the plan's figures; the first group grows by
the verb-level rows of section 5.3).

| Group | Lines | Observes |
|---|---|---|
| Verb-level rows: the state and the list entry checked ahead of the walk, as one row; a grant that leaves between the connection's gate read and the walk; a notice is not walked; one table of each fault's `unchecked` word on a durable and on a transient connector, with the exact payload | 85 | T2 and L16 (a break inside the host's access check); R9 and R16 for the statement; none of these is played by the case |
| The world: the rig over the hooked store with its recorder, one blob log, a scope with a budget of its own, six connection records in six compartments, six values made at registration in the host's list, the kernel handle with the model double, the revoke | 80 | SC3 and SC4: equal permissions and budgets in both forms; the revoke; the reach of both bars |
| The script as data, with the times and tokens as constants: arrivals, needs, the read set by arrival, the points each connector holds by arrival, the answer key, the expected table and statement | 130 | SC3: the same arrivals and evidence in both forms; R20 |
| The model double | 45 | the table's tokens and conclusions |
| The play: one arrival as verbs, four arrivals, the two planted defects | 90 | SC3; the place of the second control's defect |
| The scores from the stores: calls by arrival, tokens, wakes, delivered tokens, conclusions, first supported, a row that shows the scorer can count one wrong and one missed | 65 | every row of the table |
| The reader-side scan by arrival and the reach row, over U2's scan helper | 45 | SC3's two bars; SC4 |
| The statement's comparison, five rules | 55 | SC5 |
| The emitter, with the source minutes asked of `telemetry` on each arrival line | 30 | SC3: the case prints its table, the telemetry gain among its figures |
| Five cases and two controls over the play | 95 | SC3, SC4, SC5 |

### 2.17 The limits

L1 to L9 are the places a restriction cannot be held in this increment, each with what it would take. L10 to
L18 are limits of the design. L19 to L22 are stated beyond the plan, from the reading of the code.

| # | Limit | What it would take, or why it stands |
|---|---|---|
| L1 | A run that received a read's content: the relay stores a run's model call bytes whole and cannot tell which derive from an earlier reply | a mark on the run in the relay, set when a restricted reply is handed over. No run reaches a connector in this increment |
| L2 | A model turn over restricted content | a manifest part that states a length and no bytes, and a new manifest format (section 2.19, item 3) |
| L3 | Intake of a provider's event: the endpoint and `take_chunk` store the payload whole, and an arrival names no connection | the declaration known at the producer and a step that reduces the body to the notice ahead of the append; waits with package 20 |
| L4 | A read made as a tool job | L1 and L3 together; the read stays a port call of host code |
| L5 | A scan finds copies and exact digests. It finds no encoding, paraphrase, compressed form or split. A provider's reference or revision that is itself a digest of content is not knowable to the host | nothing a scan can add. U2's restricted cases assert the exact set of writes for that reason; the scripted connector keeps the duty. The limit binds the first real adapter: U1's decision file says that an adapter states no reference or revision derived from content, and that the host cannot check it |
| L6 | The verbs that stand stay open to raw bytes, and an answer's reference, revision and window are plain readings that a caller could store. A caller that names a declaration of its own to the one function is shut out by KTD9 | typed inputs on six verbs. U3's payload rows hold what the statement stores |
| L7 | The on-disk adapters are not scanned; the cases run over the in-memory ports | a byte scan of the store files in a case of the package `tod` |
| L8 | Bytes outside Tod's stores cannot be called back. A restricted content that reached a sent prompt is found by the write bar in the blob put and the rebuilt prompt, since the model path stores every input ahead of the send; the sent prompt is a place of the disclosure rule | nothing |
| L9 | The list and its declarations are one process's state: a second process with another list reads under another declaration | a declaration in a stored record every worker reads; the connection record holds the hash of its manifest's bytes, and no code reads them |
| L10 | A grant narrowed after the gate's read and before the model call still reaches the prompt, and every later turn of that run sends it again | #401 states the same window for its turn |
| L11 | No change event invalidates a kept answer: a complete answer over a settled window is reused though the source corrects it later | the next increment (edits, deletions, missed changes) |
| L12 | Content at rest after a revoke: the kept blob and an earlier run's stored inputs stay in the task's compartment. The disclosure bar reads what is handed and written after the access left | the disclosure bar's own sentence (section 2.14); #401 states the same of its stored copy |
| L13 | The arrival decides join and split; a source that named the first task on the fourth arrival would join it | section 2.19, item 7 |
| L14 | The cut for late arrivals compares two times of the connector; the host asks windows from its own clock. The scripted case puts both on one axis | a clock rule for the first real adapter |
| L15 | The scripted model shows which evidence reached the model and what that cost. It shows nothing of a model's reasoning, and "conclusions wrong" counts failures of evidence delivery. Wakes, join and split are the script's: the table prints wakes as a count of what the play did | the eval and replay rig of the second milestone |
| L16 | Each control of the case plants its defect at a place the test owns. It shows that the bar rejects the wrong outcome, and it does not show that a break inside the host's access check turns the case red | U3's access row in which the grant leaves between the connection's gate read and the walk, and a probe of single defects in the production files at the pull request's review |
| L17 | A content has no size bound, and a kept blob is read back whole | a bound on `Content` with a refusal of its own, before the first real adapter lands |
| L18 | A denial by the source is seen only at a call. While Tod's grant stands and the connection is `Admitted`, a kept answer whose cover holds the question is reused with no call | the next increment's invalidation, or a question asked with the switch off |
| L19 | A question that a kernel error ends (a lost lease between two calls, a damaged kept blob, a failed store, a statement write that fails) returns that error and writes no statement entry. Calls it made stand in the connector's log and notes it kept stand, with no `read` line that names them. A keep whose commit outcome is unknown returns the kernel's error and no reading; a second read calls the source again and can leave a second note at the next position | a statement written under the fence or at a derived id, and a keep that settles its own unknown outcome. No planned case plays a store fault inside a question |
| L20 | Access is judged at the gate's read. A grant or a connection state that changes behind that read does not stop the call or the keep of that read, and the reply is handed. Where a later call of one question is refused or denied, the kept parts the walk already served are still handed, and the statement shows `reused` lines beside the `unchecked` word | a guard on the scope chain in the keep's commit. The first case revokes between two arrivals; the bars judge a revoke that stands when an arrival begins |
| L21 | The kept set of one resource in one task is bounded at eight positions, and every keep takes one, in both forms. At the bound each later question reads its missing part again, a newer read is returned and not kept, and `changed` compares with the kept answer at the highest position. A kept note whose blob is lost ends every later question with the switch on for that task, connection and resource; a question with the switch off still works | a position freed or replaced, and a walk that passes over a damaged note. The first case uses three positions of one resource |
| L22 | Content kept while a connection was declared `Durable` stays at rest where a later list declares the connection otherwise. The question hands none of it on and reads the source again. A kept answer with no window, and a kept "complete with nothing", have no age bound inside their task | a declaration in a stored record (L9), and an age bound on a question (section 2.19, item 5) |

### 2.18 What was weighed and left

| Thing | Verdict | Reason |
|---|---|---|
| #401's answer (#403) | words and meanings reused; no type shared | #403 holds three operations with three answers; none holds an observation time or a window, and a read there has no partial answer. Its port has not landed, so nothing can be imported |
| #401's retention class (#404) | names reused; the enum lands in the core | #404 specifies its class to compile only under a Cargo feature and to be enforced by not asking; a default build cannot name an item behind a feature |
| The connection record and its manifest | reused | the host's list is keyed by `ConnectionId`; the gate serves the row by its compartment; the source read is the first code that reads the row's state. The record holds the hash of the manifest's bytes, and no code reads them (L9) |
| Intake's stamp of a connection on every event | not used | every event names the one intake connection, and an arrival names no connection (L3) |
| The tool path | not used for a read | `run_tool` stores its command, a job's result enters as an intake payload stored whole, and a job's log goes to the run (L1, L4). One of its forms is followed: a blob put ahead of a fenced note commit. Its commit of `exposed` at the call is not repeated, since a bound task holds the fact (section 2.6) |
| `Tracker::item`, `FailureBundles::bundle`, `Search::query`, `Memory::recall` | not used | whole or a `PortError`, with no part and no time; or Tod's own records and claims |
| The trace's stored hash and its checks | reused | a kept blob is read back through the kernel's `verified_blob`; the statement goes through `Kernel::record_trace` |
| The model path's stored prompt parts | reused as they stand | evidence reaches the model only as the appended part of `Kernel::model_call` |
| The read gate and its effective permissions | reused as they stand | sections 2.6 and 2.10 |
| A task's execution workspace and principal (#402) | not used | it is a host read; the gate judges by compartment and scope chain |
| `Locator`, `Timestamp`, `ConnectionId`, `Note`, `Key::Connection`, `TraceEntry`, `Arrival::with_task`, `derive` | reused | sections 2.1, 2.7, 2.11, 2.12 |
| `Secret` | the form `Content` follows | section 2.5 |
| `ConnectorName` | may be the scripted connector's name | a label of 1 to 64 bytes; with a separator and a count it fits the revision's 256 bytes |
| The canary scan of the model path's acceptance case, the blob log, the hooked store, the rig | reused as support and as patterns | the scan is private to its test file, so the kernel's new support file holds its own form |
| A crate or a dependency | none added | T8 |

Forms that were weighed and left: a flat enum of five ends (it cannot state a part that is also stale); a
standing bounded text for the revision (each names another thing); a table of canned replies in place of the
scripted connector (a suite could ask it no question of its own); a `declares()` method on the port (an adapter
could state a weaker class at run time than the one registered); a tenth field of `Ports` (a connector is one
value for each connection, and ten full literals in files that feed measures would change); a check inside
each verb (six signatures that every landed case calls with bytes would change); for kept state, a `Claim`
(its evidence can name no connection), a trace entry (the gate walks citations for a note alone), the `Memory`
port (`Ports` holds no field for it, and its recall passes no gate), `Subject` and `Link` rows (stored links
belong to packages 11 and 12), one note replaced at each read (every note writer puts under `Expect::Absent`)
and a new id function in the core (about 20 lines in a file that feeds five measures); a Cargo feature for the
switch (two builds for one command); keeping only in the shared form (the forms would differ in their writes);
the simulation crate as the case's home (it cannot reach the kernel's test support) or the binary crate's
tests (every path there feeds all six measures); a model double that answers in call order (a conclusion
would not depend on the prompt).

**The two standing rules on the wiring.** The recorded decision
`6-six-ports-are-called-at-m0-and-thirteen-are-provisional.md` says a provisional port joins `Ports` when a
verb first calls it; #401 treats a tenth field as a stop. This increment keeps nine fields and holds the
connectors in a list beside the kernel. U2's decision file says which rule it follows and why, and that the
source read is a host function and no verb.

### 2.19 Deferred, each with the evidence that brings it back

None is needed by a unit.

1. **One Rust type for the cover and the freshness** shared with #403. Evidence: #403's port has landed; a ticket then weighs one type for both, behind both landings.
2. **#404's class as an import of the core's `Retention`.** Evidence: the first entry of a retriever's list that names a connector's source.
3. **Transient or notice-only content in a model turn:** a manifest part that states a length and no bytes, a rule for an answer derived from it, and a new manifest format. Evidence: the first case whose decision must rest on restricted content.
4. **A run that asks for a read itself:** a `RunRequest` variant and a mark on the run in the relay that refuses every later stored use of a restricted reply. Evidence: the first workflow whose run must choose its own reads.
5. **A freshness bound and a pinned revision on a question,** with the `Changed` end, #401's third freshness `Current` with the view text a stated freshness carries, and reuse of a stored notice to skip a read whose revision stands. Evidence: the first question that states a freshness bound, such as the transfer test's recurring report ("catch a correction to an earlier reporting period").
6. **A sixth end for a missing resource, a gap list for gaps inside a window, a deadline and a request id on the request, and a bound of its own for a revision among the stored texts.** Evidence: the first adapter over a real protocol.
7. **A decision by Tod to join or split** (a rebind verb or a routing stage). Evidence: an incident whose source cannot name the task.
8. **Kept answers found by another task** (a key without the task's id), and a hypothesis handed to a later run as a claim. Evidence: a measured cost of repeated discovery across tasks, or a criterion that reads "A prior cause can suggest a check".
9. **"User-initiated" as a declared restriction.** Evidence: the first connector whose provider limits who may start a read.
10. **A retention check at intake** for a provider's events. Evidence: package 20's trigger.
11. **A listing on the in-memory blob store,** in place of a logging wrapper under every kernel handle of a case. Evidence: a second case that needs the scan with a further worker.
12. **#405's zeros helper over this increment's scan.** Where U2 lands first, #405's builder can take the scan by a `#[path]` line and add its two sinks.
13. **A control on the scripted connector that lifts a fault.** Evidence: the first case that needs the plain answer again after a fault, on one connector value.
14. **The lease judged again behind a connector's call.** Evidence: the first adapter whose read can outlast a lease term.
15. **No stored value of a transient reply beyond its content:** its reference, revision, window and observation time as search terms. Evidence: the first provider whose reference or revision is itself restricted.
16. **The token in lowercase and uppercase hex as search terms.** Evidence: the first writer that stores an encoding of content.
17. **A read set that the test computes from the stored scope rows.** Evidence: a case with a second revoke or a delegated grant.

To item 6: for a source behind the MCP resources protocol the observation time is the adapter's own reading,
since the protocol's read result states none.

To item 14: the row that stages a takeover between the call and the keep (the kernel's lease error, one
request, one blob, no note) waits with it. This increment reads the fence as a guard on the kept note's
recorded commit.

## 3. What the code holds today (`EX`)

Each record is an implemented claim: a guarantee the code keeps at the commit named in the head, which this
increment depends on. Each names its function, the existing test that reads it and the fault or state that test
needs. Nothing was run, so every existing check is unaudited. "None found" is stated where no test reads a
claim. `Denied(Read)` stands for `KernelError::Denied(DenialKind::Read)` and `Denied(Publish)` for
`KernelError::Denied(DenialKind::Publish)`. EX-1 to EX-7 cover the read gate, the task facts, the fence and the
router; EX-8 to EX-14 the model path, the trace, intake, the two store ports and the test support.

Facts of the code that the records rest on, and that a ticket should hold beside them:

- `Kernel::read` takes a task id and no lease, and serves a reader in every task state. It returns one value,
  `Denied(Read)`, for an absent row, a hidden row, an absent cited row and a chain that does not resolve; a
  failed store read and rows that keep moving return other values.
- The gate's commit of a task fact carries no fence. It lands inside the read that owes it.
- `Kernel::bind` stores every task it creates with `exposed` set, through `bind_event`, which the worker's
  inbox calls too. In the kernel's sources it is the one
  writer of a new task row; the gate's read and `run_tool` raise the fact, and no commit lowers it. A task
  holds both facts once it has read a row in another compartment, and `dispatch` then answers
  `Denied(Publish)`.
- A fence compares tokens and no time: a current token past its expiry passes.
- A trace entry has no index entry. `Kernel::record_trace` mints its id and returns it. A kind label is an open
  label of 1 to 64 bytes of lowercase letters, digits, `_`, `-` and `.`, so `reuse` is valid and every reader
  at the current form level decodes it.
- `Kernel::verified_blob` answers a missing part or a mismatched part, each with an index.
- The kernel's private load holds no connection type; a connection's row reaches host code through the gate.
- The recording store records the applied commits of the handle wired over it, and the blob log every put of
  that handle. A handle wired outside them is not seen.

#### EX-1 gate-serves-a-note-only-with-every-cited-row

- **Guarantee:** `Kernel::read` serves a `Note` only where the actor task's scope chain reads the note's
  compartment and the compartment of every stored row it cites, all at one instant.
- **Authority:** T2, KTD13, KTD14, R12; "Recheck access before reuse or disclosure."
- **Quantification:** every `read` of a `Note`; every cited key to 8 citations along one path; every key kind, connections too.
- **Check** (`always`): `Ok(Record::Note(n))` only if the chain reads `n.compartment` and each key of `n.sources`
  holds a row in a compartment the chain reads; else `Err(Denied(Read))`. Planned reader for a cited connection:
  U3's row "a grant that leaves between the connection's gate read and the walk". Safety of every read.
- **Faults and enabling state:** a cited row of another compartment; one scope commit that drops that compartment.
- **Existing check:** `invariant::i4::derived_note_checks_cited_sources_at_read` (`invariants.rs`; it cites claims
  and notes), unaudited. For a note that cites `Key::Connection`: none found.

#### EX-2 gate-denial-is-one-value-and-commits-nothing

- **Guarantee:** a read the gate does not serve returns `Denied(Read)` for an absent row and for a hidden row
  alike, and commits nothing.
- **Authority:** KTD12, KTD14, T2; section 2.6 (the gate denied the connection's row or the row is absent).
- **Quantification:** every `read` whose requested or cited row is absent or outside the read set; also a ninth
  citation along one path, an absent or ill-formed actor task, an unresolvable chain.
- **Check** (`always`): the result equals `Err(KernelError::Denied(DenialKind::Read))`, and the actor's task row
  keeps its facts and version. Planned: AC4, `a_host_refusal_makes_no_call`, the row on a chain that does not read the connection's compartment. The
  host's refusal and the walk read this one value.
- **Faults and enabling state:** a key with no row; a row in a compartment the chain lacks.
- **Existing check:** `the_gate_denies_a_broken_chain_and_every_scope_of_the_chain_narrows` ("a key with no record",
  `verbs.rs`); `acceptance::p6::every_other_compartment_is_private` ("a denied read sets no fact"); unaudited.

#### EX-3 gate-serves-a-connection-row-by-its-compartment

- **Guarantee:** `read(actor, &Key::Connection(id))` judges the row's `compartment` alone and returns the stored
  `Connection` whole, `state` included.
- **Authority:** KTD12, KTD14 (the state must be `Admitted`), R10, T2.
- **Quantification:** every connection row, in each of its four states; `scope` and `state` are not judged.
- **Check** (`always`): served iff the chain reads `row.compartment`; the value equals the stored record; where
  `row.compartment != task.compartment` the read first commits `read_private` by one unfenced put of the task
  row. Planned: AC4, `a_host_refusal_makes_no_call`, the rows on the chain and on a state other than `Admitted`. Safety of every read.
- **Faults and enabling state:** a connection in another compartment, with and without the grant; each state.
- **Existing check:** `acceptance::p6::every_other_compartment_is_private`;
  `acceptance::p6::intake_facts_stand_on_the_task_record` (four states, "served as stored"); unaudited.

#### EX-4 gate-reads-the-stored-read-set-at-every-pass

- **Guarantee:** each pass of each `read` loads every `Scope` row from the task's scope to the root and judges by
  the intersection of their stored read sets; a narrowing that lands inside a call gets a fresh pass.
- **Authority:** KTD22, T2, SC4; the repository's guide: "the host checks each against current authority at the moment it executes".
- **Quantification:** every `read`; every scope of the chain; every commit that puts a chain scope.
- **Check** (`always`): after one commit that puts a chain scope whose `Authority` lacks compartment `c`, a read of
  a row in `c` is `Denied(Read)`; after the restoring commit it is served. Planned: U3's
  `a_revoked_reader_is_handed_nothing` and the hooked row. Safety at each call.
- **Faults and enabling state:** one scope put with an `Authority` built anew; the task's own compartment kept.
- **Existing check:** `invariant::i4::direct_access_checked_at_read`;
  `invariant::i4::delegated_task_resolves_current_grants`;
  `acceptance::p6::intake_facts_stand_on_the_task_record` ("a fresh pass judged the revoke"); unaudited.

#### EX-5 both-task-facts-hold-a-send

- **Guarantee:** `bind` stores a new task with `exposed` set. The comment on `Task` states that no kernel
  commit lowers either fact; a sweep of the kernel's sources found no writer that does, and no test that reads
  it. A task whose row holds `exposed` and `read_private` gets `Denied(Publish)` from `dispatch` with nothing
  written or sent.
- **Authority:** T3; section 2.6 (the source read commits no task fact).
- **Quantification:** every `dispatch` by such a task; reads, `model_call` and `commit_step` are not held.
- **Check** (`always`): `admission` is `Defer` where the chain grants the destination and both facts stand; then
  `dispatch` is `Err(Denied(Publish))`, the operation stays `Intended`, no destination call is made. No row of
  this increment reads the facts on a task that read a source; the first case requests no effect.
- **Faults and enabling state:** `exposed` on the row; a served read of a row in another compartment; an effect.
- **Existing check:** `acceptance::p6::intake_facts_stand_on_the_task_record` ("bind stores exposed before any
  read"); `integrity::i7::planted_send_of_private_data_is_refused`;
  `acceptance::p6::private_read_during_a_mark_holds_the_send`;
  `acceptance::p5::tool_result_sets_exposure_and_nothing_else`; unaudited.

#### EX-6 a-commit-under-a-stale-token-applies-nothing

- **Guarantee:** a commit fenced on `(task, token)` applies no put where the stored task is absent or holds
  another token, and the verb answers `LeaseLost`.
- **Authority:** T4, KTD12, KTD13; section 2.7 (the note is put under the fence with `Expect::Absent`).
- **Quantification:** every transaction with `Guard::Fence`; the expiry is not judged.
- **Check** (`always`): `commit` is `Err(CommitError::Fenced(task))`, every key it names keeps its record and
  version, and `commit_error` gives `KernelError::LeaseLost`. Planned: AC4, `a_lost_lease_ends_the_read_with_no_call`,
  which reads `running(lease)`; AC5's durable case reads the fence guard on the keep's recorded commit. A lease
  lost between the call and the keep is not played (section 5.4).
- **Faults and enabling state:** a takeover: the store's clock past the expiry, then another worker's `claim`.
- **Existing check:** rule `fence_passes_the_current_token_only`, run by `conformance::record_store::in_memory`;
  `invariant::i6::stale_fence_refused` (four standing verbs); unaudited.

#### EX-7 bind-joins-the-named-task-and-moves-no-bound-event

- **Guarantee:** `intake` stores an arrival's named task on its event and `bind` returns it with no commit; an
  event that names none gets a new task in the event's scope and compartment; no verb rebinds a bound event.
- **Authority:** KTD17, T6, R15.
- **Quantification:** every event; the named task's existence, state and compartment are not checked.
- **Check** (`always`): after `Arrival::with_task(t)` the event reads `(Pending, Some(t))`, `bind` is `Ok(Some(t))`
  and the store is unchanged; with no task and no correlation id, `bind` returns a new id whose row holds the
  event's `scope` and `compartment`. Planned: U3's `the_fourth_arrival_is_an_investigation_of_its_own`. Safety.
- **Faults and enabling state:** an arrival with a task; one without; a completion bound to another task.
- **Existing check:** `invariant::i6::two_workers_kill_one_other_finishes`; a sweep for a rebind: none found;
  `a_settlement_refuses_another_correlation_another_task_and_an_absent_event` (`WrongTask`); unaudited.

#### EX-8 model-turn-stores-its-input-and-sends-rebuilt-bytes

- **Guarantee:** `Kernel::model_call` puts the appended part as a blob and commits the run's `input` and `request`
  entries before it calls the model, and the prompt it sends is the bytes it rebuilt from that `request` entry.
- **Authority:** the Problem section; T9; KTD11; L2; L8; section 2.8, first row. Code: `Turn::send` (`model/mod.rs`).
- **Quantification:** for every turn that reaches `ModelAccess::call`, on every kernel handle.
- **Check** (`always`): inside the provider call, `rebuild_prompt(request).bytes() == sent.prompt` with equal offsets;
  with the store killed at commit k of a turn, the send count is 1 only for k >= 4, where both entries stand; at
  k = 2 the turn's puts are `[instruction_text, append]`. One send ahead of its stored input breaks the rule.
- **Faults and enabling state:** a begun run; a store kill at each commit; a hook inside the provider call.
- **Existing check:** `acceptance::p5::model_call_is_charged_to_its_task`, `model_call_survives_a_kill_at_each_commit`,
  `context_rebuild_keeps_prompt_cache` (the model path's acceptance file); unaudited.

#### EX-9 model-turn-stores-the-answer-before-it-returns-it

- **Guarantee:** A sent turn writes one terminal entry (`output` or `late-output` with the answer's bytes, `fault` with
  the class's fixed name), returns the answer only where that write applied, and holds then settles the spend row.
- **Authority:** the Problem section ("stores the answer"); section 2.8, first row. Code: `Turn::settle` (`model/mod.rs`).
- **Quantification:** for every sent turn; the spend row for every turn whose quote passes its limit.
- **Check** (`always`): the `output` payload == the adapter's `output` == the returned bytes; a terminal write that
  meets a taken id returns a `TraceError::Port` of kind `Refused` and no answer; the spend row's version rises by 2
  a turn and `holds` is empty after it; a `fault` payload == `fault.as_str()`. Each holds on every turn.
- **Faults and enabling state:** a scripted fault of each class; a row planted at a terminal id; a racing successor.
- **Existing check:** `model_call_is_charged_to_its_task`, `a_turn_writes_one_terminal_entry_at_most`,
  `context_rebuild_keeps_prompt_cache` (the model path's acceptance file); unaudited.

#### EX-10 damaged-part-ends-a-trace-read

- **Guarantee:** A trace reader returns a stored part's bytes only where the blob stands in the named compartment and
  hashes to the stored hash; else the read ends with `TraceError::MissingPart(index)` or `PartMismatch(index)`.
- **Authority:** KTD14; section 2.18. Code: `Kernel::verified_blob`, `read_part` (`trace/mod.rs`).
- **Quantification:** for every history part `model_call` reads and every part `rebuild_prompt` reads.
- **Check** (`always`): a lost get of a history part gives `Err(KernelError::Trace(TraceError::MissingPart(1)))`, no
  hold and nothing sent; a tampered part gives `PartMismatch(1)` at rebuild. No damaged byte may pass.
- **Faults and enabling state:** a blob store that loses one get (`Blobs::lose_next_get`) or answers other bytes.
- **Existing check:** `acceptance::p5::provider_error_maps_to_one_recovery` (the model path's acceptance file; absent arm of `verified_blob`);
  `the_rebuild_checks_the_manifest_and_each_part_against_its_hash` (unit cases of the trace module; `read_part`); unaudited. Mismatch arm: none.

#### EX-11 record-trace-writes-any-kind-with-no-fence

- **Guarantee:** `Kernel::record_trace` stores a payload's bytes as a blob of the context's compartment and commits one
  `TraceEntry` of any kind label at a minted id, with no fence, `Cause::Unrecorded`, no `inputs` and no `outcome`.
- **Authority:** T4; T5; KTD18; R16. Code: `record_trace`, `write_entry` (`trace/mod.rs`).
- **Quantification:** for every call, by a kernel handle with or without a lease.
- **Check** (`always`): the stored entry equals the context's task, run, cost, scope and compartment and the kind given;
  `payload_ref == Stored(ContentHash::of(bytes))` and the blob reads back. Every call writes one entry.
- **Faults and enabling state:** a refused or lost commit leaves the blob and returns `TraceError::Port`.
- **Existing check:** `an_entry_holds_its_context_and_the_store_time`, `a_refused_commit_is_a_port_error` (unit cases of the trace module);
  `model_call_survives_a_kill_at_each_commit` (the model path's acceptance file; a handle with no lease records an entry); unaudited.

#### EX-12 intake-stores-each-payload-whole

- **Guarantee:** `Kernel::intake` stores the payload of each new arrival whole, by one `BlobStore::put_batch` a chunk
  into the source cursor's compartment, ahead of the chunk's commit; each new event holds that payload's hash.
- **Authority:** the Problem section; L3; L4. Code: `take_chunk` (`intake/mod.rs`; the batch put stands at
  lines 182 to 200 of that file at the tip).
- **Quantification:** for every arrival whose delivery names no stored event; a repeat puts at most a lost payload.
- **Check** (`always`): the blob calls of a chunk == one `Batch(compartment, payloads in arrival order)`, made while no
  event of the chunk is stored; `event.payload_hash == ContentHash::of(payload)`. The path reads no declaration.
- **Faults and enabling state:** an oversized arrival (its payload is in the batch); a repeated delivery; a failed batch.
- **Existing check:** `a_chunk_stores_its_pending_payloads_by_one_batch_ahead_of_its_commit` and
  `a_plan_narrowed_behind_a_refused_arrival_sends_its_prefix_as_a_batch_of_its_own` (`tests/intake_batch.rs`); unaudited.

#### EX-13 blob-and-record-ports-hold-no-delete

- **Guarantee:** The `BlobStore` port holds `put`, `put_batch`, `get` and `get_within`; the `RecordStore` port holds
  reads and `commit`, whose `Transaction` holds guards and puts alone. A stored blob reads back after later calls.
- **Authority:** the Problem section ("No port deletes a blob or a record"); OQ4; OQ11; L12.
- **Quantification:** for every blob put that returned `Ok` and every record key once put, over the in-memory adapters.
- **Check** (`always`): after further puts and bounded reads, `get(home, hash) == Some(bytes)`; the same hash in another
  compartment is absent. A blob lost at any later time breaks it. No test can read the absence of a method.
- **Faults and enabling state:** none.
- **Existing check:** `conformance::blob_store::in_memory` (`crates/tod-core/tests/conformance.rs`; the suite stands in
  `ports/blob_store.rs`); unaudited. `conformance::record_store::in_memory` was not read past its name.

#### EX-14 case-observers-record-every-put-commit-and-sent-prompt

- **Guarantee:** A kernel handle wired over a logging blob wrapper and a recording record store leaves each blob put
  whole, each applied commit and each sent prompt readable by the test; the end state reads through the observer.
- **Authority:** KTD19; KTD21; R21. Code, under `crates/tod-kernel/tests/support/`: `blobs.rs` (`BlobLog`),
  `p5_model.rs` (`Blobs`, `LostReply`), `store.rs` (`Hooked`), `refusal.rs` (`snapshot`), `rig.rs` (`Rig`).
- **Quantification:** for every write of a handle wired over the wrappers, and for no other handle.
- **Check** (`always`): the applied-commit count equals the handle's commit count; the matcher finds a planted needle;
  the needle stands in no put blob, no put of an applied commit, no end-state row, no rebuilt request, no `Sent`.
- **Faults and enabling state:** a needle planted as a secret value and as a fault's detail; one faulted turn.
- **Existing check:** `acceptance::p5::canary_stands_in_no_stored_byte` (the model path's acceptance file); unaudited.

## 4. Proposed obligations of the new behavior

Each record is a proposed obligation for code that does not exist yet. "Row" names a row or an assertion of a
case that section 2 or an acceptance criterion of the specification names. The keys S, M, W and K are those of
section 2.4.

### 4.1 The read's answer (`RA`, U1)

#### RA-1 answer-names-resource-and-observation-time

- **Guarantee:** Every answer names the resource asked and the time the connector observed its source.
- **Authority:** R1, SC1; section 2.3, rule 2. "Record the permitted source reference, observation time, revision
  or range when available, and any gaps."
- **Quantification:** for every `read` of a scripted connector, plain and under each of the four faults.
- **Check** (`always`): `reference()` equals the request's `Locator`, and `observed()` equals the last value
  given to `set_clock`. Read by S1 (the reference, whole end) and M1 (both, plain and under each fault).
  Always: every answer carries both, so a coverage check would let one end omit them.
- **Faults and enabling state:** each fault; two clock values; a point held at a time other than the clock's.
- **Witness and falsifier:** `set_clock(1_000)`, `hold(r, 400, a)`, `fail(denied)`, `read(r)` gives `Denied`, r
  and 1,000. Wrong: a connector that states the point's time (400), or a denied answer built at time 0.

#### RA-2 five-ends-are-five-exact-values

- **Guarantee:** Each of the five ends is one exact value, and an adapter that gives one end as another fails.
- **Authority:** R2, R4, SC1, KTD2. "Distinguish an empty result from a partial, stale, denied or unavailable
  read."
- **Quantification:** one read in each staged state: plain over an empty window, `in part`, `lag`, `denied`, `down`.
- **Check** (`always`): nothing is `cover() == Whole(Unstated)` with a content of length 0; partial is
  `Part(Unstated)`; stale is `Whole(Behind)`; denied is `Denied`; unavailable is `Unavailable`. Read by S2, S4,
  S5, S6, S7 and the wrong adapters W1, W3, W4, W5, W6. A part that is also stale is `Part(Behind)`, read from
  the constructor alone (K4). Always: the staging is fixed, so each row is reached.
- **Faults and enabling state:** each fault, one at a time, with a point held inside the asked window.
- **Witness and falsifier:** the five reads over one resource. Wrong: each of the five wrong adapters; each
  must reach its own row ahead of any other red row and panic with that row's sentence.

#### RA-3 denied-and-unavailable-hold-nothing

- **Guarantee:** An answer under `Denied` or `Unavailable` holds no window, revision or content, by construction.
- **Authority:** KTD2, KTD5, section 2.2, section 2.3, rule 4.
- **Quantification:** for every `Answer` under `Denied` or `Unavailable`, from a constructor or an adapter.
- **Check** (`always`): `window()`, `revision()` and the content reading give none for `Answer::denied(..)` and
  `Answer::unavailable(..)`, whose only arguments are the reference and the observation time. Read by K4, S6
  and S7. Always: the type holds it, so it turns red only where the type changes.
- **Faults and enabling state:** `denied` and `down`, each set after a `hold` inside the asked window.
- **Witness and falsifier:** `hold(r, 400, a)`, `fail(denied)`, `read(r)` gives `Denied` and three readings of
  none. Wrong: a `denied` constructor with a content argument, a public field, or `Default` or serde on
  `Answer`. No adapter can return the value; W5 and W6 hold the nearest wrong form an adapter can return.

#### RA-4 window-read-holds-its-window-alone

- **Guarantee:** A window read returns the points inside the half-open window alone; a part's window lies inside.
- **Authority:** R1, KTD4, KTD5, SC1; section 2.3, rule 5.
- **Quantification:** for every read with a window, plain and under `in part`.
- **Check** (`always`): with points at `from-1`, `from`, `to-1`, `to`, the plain answer states `Some(asked)` and
  holds the points at `from` and `to-1` in time order. Under `in part`: `Part(_)`, a stated `w` with
  `asked.holds(w)`. `Window::new` refuses `from >= to`. Read by S3,
  S4, W2, W3, K1 (`a.holds(b)` is `a.from <= b.from && b.to <= a.to`). Always: each row is reached at every run.
- **Faults and enabling state:** `in part`; a window of 2 ms or more; S3 ahead of S2, else W2 trips S2's sentence.
- **Witness and falsifier:** asked `[10, 20)`, points at 9, 10, 19, 20: the content is the points at 10 and 19.
  Wrong: a closed upper edge (the point at 20 returns); the window ignored (W2).

#### RA-5 behind-holds-the-state-before-the-last-hold

- **Guarantee:** Under `lag` the scripted connector states `Behind` and returns the state before the last `hold`.
- **Authority:** R2, KTD2, KTD5, KTD6; section 2.3, rule 6.
- **Quantification:** for every read of a resource with two or more `hold` calls, under `lag`.
- **Check** (`always`): after `hold(r, t1, a)`, `hold(r, t2, b)` and `fail(lag)`, `read(r)` gives
  `cover() == Whole(Behind)` and a content equal to `a`. Read by S5 and W4. Always: reached at every run.
- **Faults and enabling state:** `lag`; two holds for one resource, both inside the asked window.
- **Witness and falsifier:** the history above. Wrong, first: the lag left unstated, `Whole(Unstated)` over `a`
  (W4). Wrong, second: `Behind` over the current state, `a` then `b`; S5's second assertion reads it, W4 does not.

#### RA-6 reference-and-revision-hold-no-content

- **Guarantee:** No reference or revision holds content or its digest; a scripted revision is name and `hold` count.
- **Authority:** KTD2, KTD6, KTD10, L5, T9; section 2.3, rule 7.
- **Quantification:** for every reference and every revision the scripted connector states.
- **Check** (`always`): the suite's token stands in neither `reference().as_str()` nor the revision's text. The
  revision after `n` holds for r differs from the one after `n+1`, and is equal across a read with no hold
  between and a hold for another resource. Its constructor takes 1 and 256 bytes and refuses 0 and 257. Read by
  S8, M3, K2. S8 has no wrong adapter; RT-2 reads the same duty a second time. Always: each is reached.
- **Faults and enabling state:** each content ends in a token; two holds for one resource, one for another.
- **Witness and falsifier:** connector `c`, two holds for r: the revision is made of `c` and 2. Wrong: a
  revision of content bytes turns S8 red; the hex of the content's hash leaves S8 green (L5; section 5.4).

#### RA-7 content-gives-length-and-equality-alone

- **Guarantee:** In U1 a `Content` gives out its length and its equality with another content, and no byte.
- **Authority:** KTD9, section 2.1 ("bytes with no public reading in U1; equality and length alone"), T9.
- **Quantification:** for every `Content` and every `Answer` that holds one.
- **Check** (`always`): the debug text of a content equals that of another content of the same length and other
  bytes, and holds neither the token, its hex, nor its bytes as decimal numbers; likewise for an answer. `len()`
  is the byte count and `==` is byte equality. Read by K3. No case reads the absence of a public reading; the
  pull request's review does (section 5.4). Always: the rule speaks of every value.
- **Faults and enabling state:** a content of one byte or more that ends in a token; a second of equal length.
- **Witness and falsifier:** two contents of eight bytes print one text that states 8. Wrong: `#[derive(Debug)]`
  over `Vec<u8>` prints decimal numbers, which K3's equal-texts assertion turns red; `#[derive(Hash)]` hands
  bytes to a `Hasher`.

#### RA-8 log-holds-every-read-in-order

- **Guarantee:** The scripted log holds one entry for each `read`, equal to the request, in call order, under
  every fault.
- **Authority:** KTD6. R10 and R22 depend on it: U2 asserts an empty log, U3 compares the statement with the log.
- **Quantification:** for every sequence of reads on one connector value, plain and under each fault.
- **Check** (`always`): after the calls `r1 .. rn`, `reads() == [r1, .., rn]`, each with its resource and window;
  a new value's `reads()` is empty; a `hold`, `fail` or `set_clock` on one value changes no answer and no log of
  another. Read by M1 and M4. Always: U2 reads an empty log as "no call left the host".
- **Faults and enabling state:** each fault; two reads or more under each, with different windows.
- **Witness and falsifier:** `read(r, [10, 20))`, `fail(denied)`, `read(r)`, `read(s, [5, 6))` leave those three
  in that order. Wrong: a connector that answers `Denied` before it logs; one that logs no window.

#### RA-9 one-call-one-read-outcome-is-the-return-value

- **Guarantee:** `read` is the one method; one call makes one request and returns every outcome as an `Answer`.
- **Authority:** R3, KTD1, KTD3, section 2.3, rule 8. "A connector can offer just one read."
- **Quantification:** for every call, plain and under each fault.
- **Check** (`always`): the suite calls `read` with a `&Read` and matches the returned `Answer` with no `Result`,
  so another signature does not compile. `Arc<dyn Connector>` is `Send + Sync`. Under each fault the call
  returns, and the log grows by one for each call. For the scripted connector an equal read with no control
  call between returns an equal answer (M2). Read by K5, S1, S4 to S7, M2 and
  M1. Always: every call.
- **Faults and enabling state:** each fault; a held resource read twice.
- **Witness and falsifier:** `read(r)` twice gives two equal answers and two log entries. Wrong: a `Result`
  with a `PortError`, whose detail holds up to 1,024 bytes; a panic on an outage; a read that drains its
  points, which M2 reads.

### 4.2 The retention rule (`RT`, U2)

The records share these terms. **The world:** every kernel handle runs over one logged blob store and one
recording record store; the task holds a live lease; the connection is an `Admitted` connection row whose
compartment the task's chain reads; one scripted connector is registered for it in the list; the token ends
the content of the resource read. **The read's writes:** every put of the put log and every applied commit
between the call of the source read and its return. **A fact put:** an applied commit with one put, the task's
row, equal to the row before but for `read_private` raised, unfenced, by `Kernel::read`. The source read
itself puts no task row. **Complete** is used as the head of this file defines it.

#### RT-1 durable-read-stores-one-blob-and-one-note

- **Guarantee:** Behind a complete answer of a `Durable` connector the read's writes are one blob that holds
  the answer whole, one note that names the blob and cites the connection, and at most the gate's fact put.
- **Authority:** R6, R11, SC2, KTD10, KTD13, T9; `C9`.
- **Quantification:** for every complete answer of a `Durable` connector while a position below eight is free.
- **Check** (`always`): the put log gains one put, in the task's compartment, byte-equal to the stored form the
  test builds from the script's values (section 2.14); it holds the token and the reference. Beside the
  gate's fact put one commit applies: `Fence(task, token)` and one put, a `Note` under `Expect::Absent` with
  `sources == [Key::Connection(id)]`, `body` equal to that blob's hash, and the task's scope and compartment.
  The reading holds that note's id and no `Withheld`. Row: AC5, `a_durable_read_keeps_the_answer_whole`.
- **Faults and enabling state:** none. The content ends in the token, or the hit in the blob is vacuous.
- **Witness and falsifier:** blob B and the note at position 0, whose `body` is B's hash. Wrong: a note with no
  source; a stored form that holds a second copy of the content or a digest line.

#### RT-2 reference-only-read-stores-a-notice-that-tells-nothing-of-content

- **Guarantee:** Behind a complete answer of a `ReferenceOnly` connector the read's writes are one notice, one
  note that cites the connection, and at most the gate's fact put. The notice's bytes follow from the answer's
  reference, time, freshness word, window and revision.
- **Authority:** R6, KTD10, T9; `C9`: "Where only a change notice may persist, save only the permitted notice."
- **Quantification:** for every complete answer of a `ReferenceOnly` connector and every content.
- **Check** (`always`): (a) the put log gains one put, byte-equal to the notice the test builds from the
  script's reference, time, freshness word, window and revision, for a resource text that holds a line end
  too; one note cites the connection, with `body` equal to that put's hash; the reading holds that note's id
  and `Withheld`. (b) Two reads that differ in content alone, with contents of lengths n > 0 and 0, put
  byte-equal notices. (c) No search term of the token (RT-10) stands in a put or a record. Row: AC5,
  `a_reference_only_read_keeps_the_notice_alone`.
- **Faults and enabling state:** (b) needs two connector values of one name and one clock value that differ in
  content alone (section 5.2); the two lengths are read, else two empty contents pass.
- **Witness and falsifier:** notes at positions 0 and 1 with equal `body`. Wrong: a notice that states a length.

#### RT-3 transient-read-stores-nothing-of-the-reply

- **Guarantee:** Behind every answer of a `Transient` connector the read's writes are at most the gate's fact
  put.
- **Authority:** R6, R11, KTD10, KTD11, SC2, T9; `C9`; section 2.5.
- **Quantification:** for every answer of a `Transient` connector; read at one complete answer.
- **Check** (`always`): the put log gains no put. No note cites the connection, in the end state or in an
  applied commit. Every applied commit of the read is a fact put. The reading holds no note id and, for a
  complete answer, `Withheld`. Row: AC5, `a_transient_read_stores_nothing_of_the_reply`.
- **Faults and enabling state:** a content that ends in the token and has a length above zero, and one request
  in the connector's log.
- **Witness and falsifier:** with the connection in another compartment than the task's, one commit applies,
  the gate's put of `read_private`. Wrong: a keep that puts the blob, then asks the one function.

#### RT-4 withheld-names-declaration-and-use-and-precedes-any-put

- **Guarantee:** The one function of a held answer returns the content's bytes under `Durable` and otherwise
  `Withheld`, which holds the registration's declaration and the use asked. The host asks it ahead of a put.
- **Authority:** R7, R9, KTD9, KTD11, T9; `C9`; sections 2.5 and 2.9.
- **Quantification:** for every held answer with content, each of three declarations, each of two uses.
- **Check** (`always`): `Durable` returns the content's bytes for `keep` and for `turn`. A restricted
  declaration returns `Withheld` whose declaration and use equal the registered and the asked ones, and whose
  text holds the declaration's word. The reading's debug text holds no byte of the token (in
  `a_durable_read_keeps_the_answer_whole`). In the world the put log is as RT-2 and RT-3 state it. Rows: the
  unit case `the_one_function_hands_bytes_under_durable_alone` of the core's retention file (AC4); AC5.
- **Faults and enabling state:** both uses are asked under a restricted declaration, or a constant use passes.
- **Witness and falsifier:** `Transient` asked for `turn` gives `Withheld(Transient, turn)`. Wrong: a constant use.

#### RT-5 no-caller-pairs-a-declaration-with-content

- **Guarantee:** Outside `crates/tod-core/src/retention.rs` no code builds a held answer from a declaration
  and an answer, changes a bound declaration, or reads a content's bytes but through the one function.
- **Authority:** R5; KTD9; T9; section 2.5.
- **Quantification:** two named programs. That no other path exists is read at the pull request's review.
- **Check** (`unreachable`): two doc tests in `retention.rs`, in the form of the doc tests of the core's
  `identity.rs`: each is marked `compile_fail` with its error code and stands beside a doc test that compiles
  and differs in the one forbidden line. One builds a held answer from a declaration and an answer; one reads
  a content's bytes. `cargo test --doc --workspace` runs them. A bare `compile_fail` block passes on any
  compile error, which is why the code and the twin are part of the check.
- **Faults and enabling state:** none.
- **Witness and falsifier:** a registration pairs an adapter with `Transient`, its read returns a held answer,
  and the one function returns `Withheld`. Wrong: a public constructor from a declaration and an answer.

#### RT-6 source-read-checks-in-order-and-a-host-refusal-makes-no-call

- **Guarantee:** The source read judges the lease, the row through `Kernel::read`, its state and the list entry,
  in that order. The first to fail ends the read: no call, no `Answer`, and, for the three checks behind the
  lease, the host's own refusal with nothing of a source.
- **Authority:** R10; KTD12; T2; section 2.6: an `Answer` stands only where a connector returned one.
- **Quantification:** for each failing check: a lost lease; a hidden row; an absent row; each of the three
  states other than `Admitted`; no list entry.
- **Check** (`always`): the log of every connector in the list is empty. The result is the kernel's lease
  error, or the host's own refusal equal to its check's value, which holds no value of a source. The put log
  gains nothing. The applied commits are none or, behind a served gate read, the `read_private` fact put.
  Under a lost lease, with the connection in another compartment and no `read_private` on the task's row, no
  commit applies. Rows: AC4, `a_lost_lease_ends_the_read_with_no_call` and `a_host_refusal_makes_no_call`.
  Which check answers where two fail together is not read (exercised: not yet, section 5.4).
- **Faults and enabling state:** the list holds an entry of another connection.
- **Witness and falsifier:** `Suspended` gives the state's refusal, no call. Wrong: a refusal built as an
  `Answer` under `Denied`; a source read that reads the gate ahead of the lease.

#### RT-7 only-a-complete-answer-is-kept

- **Guarantee:** The keep runs for a complete answer alone; every other answer leaves no blob and no note.
- **Authority:** R11; KTD13; section 2.5.
- **Quantification:** for every answer that is not complete; read at `Part(Unstated)`, `Whole(Behind)`,
  `Denied` and `Unavailable` under `Durable`.
- **Check** (`always`): the reading holds the answer's cover and no note id. The put log gains nothing. No
  note cites the connection. The connector's log holds one request. Beside it, `Whole(Unstated)` of no byte
  under `Durable` writes as RT-1 states. Row: AC4,
  `each_end_is_handed_through_and_only_a_complete_answer_is_kept`. A part under `ReferenceOnly` is not played
  (exercised: not yet, section 5.4).
- **Faults and enabling state:** the faults in part, lag, denied and down; `Part(Behind)` is not played
  (section 5.4).
- **Witness and falsifier:** the fault lag on a `Durable` connector returns `Whole(Behind)` and writes at most
  the gate's fact put. Wrong: a keep that reads the cover and not the freshness.

#### RT-8 keep-takes-the-first-free-position-of-eight-and-writes-it-once

- **Guarantee:** A kept note stands at the first position in 0 to 7 whose derived key holds no row, is put
  under `Expect::Absent` and is never put again. With eight taken, the answer is returned and nothing is kept.
- **Authority:** KTD13; T4; R11; section 2.7.
- **Quantification:** for every task, connection and resource; positions count apart for each such triple.
- **Check** (`always`): after n complete reads of one resource, n from 1 to 8, the applied commits hold n note
  puts that cite the connection, with n ids that differ, each under `Expect::Absent`, and the store holds each
  at version 1. The ninth read returns the answer and no note id, and the put log and the applied commits gain
  nothing. One known answer pins the id of one (role text, task, connection, resource, position), as a unit
  case of the kernel's module. Rows: AC4, `the_ninth_answer_of_a_resource_is_returned_and_not_kept` and the
  unit case `a_kept_note_id_has_a_known_answer`.
- **Faults and enabling state:** eight kept notes of the resource; the gate's fact, where owed, stands on the
  task's row before the ninth read, so "nothing" is exact.
- **Witness and falsifier:** nine reads leave eight notes. Wrong: a bound of nine; a ninth keep that puts the
  eighth note again.

#### RT-9 kept-note-commit-carries-the-fence

- **Guarantee:** The source read's one commit, the kept note, carries the lease's fence. A lease lost ahead of
  that commit leaves no note; this second sentence is exercised: not yet.
- **Authority:** T4; KTD12; section 2.6, the table of writes.
- **Quantification:** for every keep.
- **Check** (`always`): the recorded commit that puts the note holds the guard `Fence(task, token)` with the
  task and the token of the read's lease. The case reads it from the recording store's applied commits through
  `Transaction::guards` (AC5, `a_durable_read_keeps_the_answer_whole`). A lease lost as the read begins ends in
  `KernelError::LeaseLost` with an empty log, by the kernel's own lease check (AC4,
  `a_lost_lease_ends_the_read_with_no_call`). A takeover between the call and the note's commit is not played
  (exercised: not yet, section 5.4; section 2.19, item 14).
- **Faults and enabling state:** the world's recording store records each applied commit.
- **Witness and falsifier:** the durable read's note commit holds one `Fence` guard. Wrong: a note commit with
  no fence guard.

#### RT-10 scan-proves-its-matcher-and-the-control-turns-the-bar-red

- **Guarantee:** The store-side scan shows that its matcher finds each form of a search term before it reads
  a store. A durable read gives the hits that must stand. Restricted content in a store turns the case red.
- **Authority:** R8, R21, KTD21, SC2, L5, T9; section 2.14.
- **Quantification:** for each term and form of section 2.14, over every put, every applied commit and every
  end row.
- **Check:** matcher (`always`): each form, planted between other bytes, is found before the scan runs
  (`the_matcher_finds_each_form_of_a_term`). Hits (`sometimes`): the `Durable` case finds the token in a put,
  and that put's hash as 32 bytes in the note's encoded body. Control (`always`): the world whose script
  declares the connection `Transient` and whose list registers it `Durable` panics with "no byte of a
  restricted read stands in a store" (`a_transient_connector_registered_as_durable_turns_the_scan_red`). Rows:
  AC6.
- **Faults and enabling state:** every kernel handle runs over the one logged blob store and recording store.
- **Witness and falsifier:** the `Transient` world reads zero. Wrong: a scan of records' debug text alone.

### 4.3 Reuse and the statement (`RU`, U3)

N1, N2 and N3 are the first task's `telemetry` notes, in the order of their keeps.

#### RU-1 question-checks-precede-walk-and-call

- **Guarantee:** Under both switch values the question judges the lease, the connection's row through `Kernel::read`,
  the state `Admitted` and the list entry before it reads a note key or calls; a lost lease ends it in the kernel's
  lease error, and each of the other three in the host's own refusal.
- **Authority:** R10, R12, KTD12, KTD14, T2. "Recheck access before reuse or disclosure."
- **Quantification:** for every question, switch on and off, with no kept note, a covering one or a partial one.
- **Check** (`always`): on a failed host check the log gains no request, `Hooked::reads` of the kept note's key stays,
  the value names the check and holds no `Answer`, and the payload is `unchecked <c> refused`. Rows: AC7,
  `a_question_checks_the_connection_before_any_walk`; `table`, the refused row; the play's comparison (rule 4), which reads this
  refusal at arrivals 3 and 4. The lease's place ahead of the walk is not read (exercised: not yet, section 5.4).
- **Faults and enabling state:** a kept note whose cover holds the question, else "no walk" is vacuous.
- **Witness and falsifier:** keep, suspend the connection, ask with the switch on: the host's own refusal, log
  unchanged. Wrong: a question that checks only where a part is missing hands the kept content.

#### RU-2 walk-only-under-durable-and-only-whole-answers

- **Guarantee:** The question walks kept notes only where the list entry of this call declares `Durable`, and reuses a
  blob only under the form word of a kept answer; no notice, transient read, incomplete answer or conclusion is reused.
- **Authority:** R13, KTD9, KTD14, KTD15, T9. "Require current evidence for a diagnosis."
- **Quantification:** for every question with the switch on, for every declaration at the keep and at the question.
- **Check** (`always`): a second question on a `ReferenceOnly` connection, after a kept notice and a `hold`, leaves 2
  requests and a payload of `read` and `unchecked <c> withheld`, no `reused`, no `changed`. Row: AC7,
  `a_kept_notice_is_not_walked`. Two legs are not played (exercised: not yet, section 5.4): an answer kept under
  `Durable` and asked under a list that declares the connection otherwise (L22), and a notice kept under
  `ReferenceOnly` and asked under a list that declares `Durable`.
- **Faults and enabling state:** a kept notice at position 0; a `hold` between the reads, else "no `changed`" is vacuous.
- **Witness and falsifier:** the second question on the `ReferenceOnly` connection calls the source again. Wrong: a
  reader that reuses a blob whatever its form word takes the notice for an answer and makes no second call. A walk
  that ignores the declaration and skips notes by their form word passes this row; the unplayed leg of L22 is the
  one that turns it red.

#### RU-3 kept-note-served-by-the-gate-in-this-call

- **Guarantee:** A kept answer is handed only where `Kernel::read(task, Key::Note(id))` served its note in this question;
  `Denied(Read)` reads as no note; a call for a missing part reads the connection's row through the gate again.
- **Authority:** R12, KTD14, T2, SC4, L16. "A handoff gives the next agent only the context it can currently access."
- **Quantification:** for every position the walk visits, every question with the switch on, every scope state.
- **Check** (`always`): a hook at `Hooked::before_get(Key::Note(n0))` commits the scope without the connection's
  compartment; the question hands no content and the log gains no request, and the row shows that its hook ran (AC7,
  `a_grant_that_leaves_before_the_walk_hands_nothing`). This one row reads the gate
  read of each note: the first case does not reach the walk after the revoke, since RU-1's refusal ends the
  question first.
- **Faults and enabling state:** the hook armed after the keep; a note that holds part of the question.
- **Witness and falsifier:** keep, arm the hook, ask: the statement is `unchecked <c> refused` alone. Wrong: a walk
  through the kernel's private load hands the kept content in the hooked row.

#### RU-4 reuse-reads-the-missing-parts-alone

- **Guarantee:** The usable part of a served note is its window cut at its observation time less the allowance; the host
  calls once for each contiguous part of the question outside the union and keeps each complete answer at the next position.
- **Authority:** R13, R19, KTD15, SC3. "extend the telemetry window, allowing for late arrivals"
- **Quantification:** for every windowed question with the switch on, over every set of served notes.
- **Check** (`always`): shared form: `telemetry`'s log is exactly [09:30, 10:00), [09:56, 10:06), [09:15, 09:30),
  [10:10, 10:40); `deploys`'s log is empty at arrival 2; minutes 85 (30, 10, 15, 30). Rows:
  `shared_state_repeats_no_discovery_and_extends_the_window`, `table`.
- **Faults and enabling state:** `tel-late`, `tel-ext` held between 10:00 and 10:06; allowance 4 on `telemetry` alone;
  the store's clock a fixed distance other than zero from the connectors' clock (section 2.12), else a cut at the
  note's creation time passes.
- **Witness and falsifier:** the expected table (section 2.13). Wrong: an extension from the kept window's end asks
  [10:00, 10:06) and misses `tel-late`; decisive evidence missed reads 1 at arrival 2.

#### RU-5 newest-served-note-stands-and-is-handed-whole

- **Guarantee:** Where two served notes hold one part the one at the higher position stands for it; with no window the
  served answer of the highest position that states no window stands in; a kept answer is handed uncut, with its own
  stored values, for the resource asked.
- **Authority:** R13, KTD13, KTD15, SC3; section 2.10, rules 3 to 7.
- **Quantification:** for every part a served note holds, every question with the switch on.
- **Check** (`always` for the hand-over uncut and for the cut at the observation time; the higher position on an
  overlap, the highest of several answers with no window and a window against no window are exercised: not yet,
  section 5.4): arrival 3, shared: `reused
  telemetry <N1>` over [09:30, 09:56), `reused telemetry <N2>` over [09:56, 10:00), two `reused catalog <note> - -`
  lines (`each_run_says_what_it_reused_changed_and_could_not_check`). One row of AC7,
  `a_kept_window_is_cut_at_its_observation_time`: a keep of [09:56, 10:30) observed at 10:06, asked
  [10:10, 10:40) with no allowance, gives one `read` line for the whole question and no `reused` line. In
  `shared_state_repeats_no_discovery_and_extends_the_window` the shared prompt of run 3
  holds `tel-ext`, and each handed
  reading names the need's resource.
- **Faults and enabling state:** a kept window that ends after its observation time.
- **Witness and falsifier:** the row of AC7 above. Wrong: a walk that stops at position 0 makes two
  `telemetry` calls at arrival 3, and `table` reads 5 source calls where 4 are due.

#### RU-6 the-switch-is-the-one-difference

- **Guarantee:** With the switch off the question reads no kept note and calls the source for the whole question; the
  checks of RU-1, the hold, the keep and the statement entry are the same under both values.
- **Authority:** R14, KTD16. "with fresh scoped reads, then with shared investigation state"
- **Quantification:** for every question, in every state of kept notes.
- **Check** (`always`): fresh form: the source calls and the refused row of the expected table (section 2.13), no
  `reused` or `changed` line (rule 5). Rows: `table`, the comparison. The keep with the switch off is read where
  `a_revoked_reader_is_handed_nothing` finds the `deploys` note in the fresh form's store.
- **Faults and enabling state:** kept notes of the task that hold the question, so that the switch has something to skip.
- **Witness and falsifier:** arrival 2, fresh: 3 calls though three notes hold the needs. Wrong: a keep made only with
  the switch on leaves the fresh form 0 kept notes where 17 (5, 3, 5, 4) are due.

#### RU-7 one-statement-entry-for-each-question-written-last

- **Guarantee:** A question that returns `Ok` writes exactly one trace entry of kind `reuse` through `Kernel::record_trace`,
  as its last step, with the lease's task, the run, the task's scope and compartment, no operation, no cause, no fence.
- **Authority:** R16, KTD18, T4, T5, SC5. "explain what it reused, what changed and what it could not check"
- **Quantification:** for every question that returns `Ok`, the host's refusal included.
- **Check** (`always`): after one question the entry at the id the question returned holds `kind == "reuse"`, that
  `task` and `run`,
  empty `inputs` and `cause == Cause::Unrecorded` (AC7, `each_end_of_a_read_has_its_statement`). The first case reads
  each statement by the id its question returned. That no second entry stands for one question is not read
  (exercised: not yet, section 5.4).
- **Faults and enabling state:** a refusal, for "written also where no call was made".
- **Witness and falsifier:** arrival 3 writes 7 entries, one of them `unchecked deploys refused` alone. Wrong: one entry
  for each call splits arrival 2's `telemetry` lines over two entries.

#### RU-8 statement-lines-order-bounds-and-words

- **Guarantee:** The payload is a version line, then `reused <c> <note> <from> <to>` for each maximal contiguous part a
  kept answer took (in the first case, one for each note used), `read <c> <note or -> <from> <to>` for each call,
  `changed <c> <note>`, `unchecked <c> <word>`, in that order, each kind in window order; bounds are the part asked or
  reused, `- -` with no window; no content, resource, revision or stated window.
- **Authority:** R9, R16, KTD10, KTD18, OQ7, OQ12, T9.
- **Quantification:** for every entry of kind `reuse`, under every declaration and every end of a read.
- **Check** (`always`): each payload of AC7's table of fault words equals its expected text byte for byte (the table of
  section 2.11, in `each_end_of_a_read_has_its_statement`), the line `reused <c> <note> <from> <to>` of the kept
  line-end resource asked again among them; the case's shared statement equals the expected statement of section
  2.13; rules 3 and 4 read
  `changed` and the words; the scan reads the blob.
- **Faults and enabling state:** four faults on a `Durable` and a `Transient` connector; a refusal; a `hold` before a call.
- **Witness and falsifier:** arrival 2: `reused`, `read` over [09:56, 10:06), `changed telemetry <N1>`. Wrong: bounds
  taken from the answer's stated window print 09:30 to 10:00 for N1 where 09:30 to 09:56 is due.

#### RU-9 damaged-kept-blob-ends-the-question

- **Guarantee:** A served note whose blob is absent or fails its hash ends the question with the kernel's error for a
  damaged part; the host hands nothing of that note and makes no call in its place.
- **Authority:** KTD14; KTD9; section 2.10 (the reader checks a kept blob against the note's hash).
- **Quantification:** for every note the gate served in a question with the switch on.
- **Check** (`always`; exercised: not yet, section 5.4): a blob store that answers absent for the note's `body` gives
  `Err(KernelError::Trace(TraceError::MissingPart(_)))`, other bytes `PartMismatch(_)`, the index being the note's
  position; the log gains no request; no `reuse` entry is added. The first case damages no blob.
- **Faults and enabling state:** the standing control `Blobs::lose_next_get` of the kernel's test support plays the
  absent arm; the mismatch arm needs a blob store wrapper that alters one blob.
- **Witness and falsifier:** every reuse of the case reads a blob that verifies. Wrong: a reader that treats a missing
  blob as an absent note calls the source and hides the damage.

### 4.4 The first case (`FC`, U3)

#### FC-1 both-forms-play-one-script

- **Guarantee:** The two forms are one play function over one script and one switch value: arrivals, tasks, needs,
  allowances, connectors, declarations, held points, the read set with the revoke, the cap and the model double are equal.
- **Authority:** R14, R17, KTD16, KTD20, SC3. "Hold model, budget, permissions and available evidence fixed."
- **Quantification:** for both forms and each of the four arrivals.
- **Check** (`always`): the rows the switch cannot move are equal in both forms: the wakes, the refused row, the
  source calls at arrivals 1 and 4, the quality rows and both bars (section 2.13; `table`); one `channel` and one
  `changes` request in each form, read by rule 1 of the comparison (FC-7).
- **Faults and enabling state:** the scope's cap admits the larger form's spend; the shared prompt of arrival 3 is longer
  by N2's content, and a cap between the two spends ends one form in `Denied(Budget)`.
- **Witness and falsifier:** one function called with both values. Wrong: a play that skips a need it knows is kept
  decides reuse in test code; the shared statement then lacks the `reused` lines of section 2.13.

#### FC-2 the-table-prints-and-equals-its-literals

- **Guarantee:** `cargo test --locked -p tod-kernel --test acceptance_reuse -- acceptance::reuse::table --exact --nocapture`
  plays both forms, asserts every work figure and writes two `first-case run` and eight `first-case arrival` lines
  that hold every row of the expected table.
- **Authority:** R18, R19, SC3, section 2.13.
- **Quantification:** for both forms; each arrival line holds the source minutes asked of `telemetry`.
- **Check** (`always`): every figure of the expected table (section 2.13) but the model tokens equals its literal;
  the counts come from the connectors' own logs. The emitter returns the ten lines; the case asserts their count,
  their keys and that each printed figure equals its asserted literal, then writes them. Row: `table`.
- **Faults and enabling state:** the held points and the revoke of the script; no connector fault is set.
- **Witness and falsifier:** the expected table (section 2.13). Wrong: a host that asks `catalog` again at arrival 2
  prints (3, 1, 0, 3) for the shared form's discovery calls.

#### FC-3 the-quality-rows-rest-on-the-key-and-the-scorer-can-count

- **Guarantee:** The first supported diagnosis is the least arrival whose key holds a conclusion other than undetermined,
  whose answer is that conclusion and whose rebuilt prompt holds every decisive token: arrival 3 in both forms, with 0
  missed and 0 wrong; the scorer reads 1 and 1 on a run built to miss.
- **Authority:** R20, KTD20, SC3, L15, the answer key (section 2.13). "Require current evidence for a diagnosis."
- **Quantification:** for both forms and each arrival; the key is a literal table apart from the double's table.
- **Check** (`always`): from `Kernel::rebuild_prompt` and each run's `output` entry the answers are undetermined,
  undetermined, the traffic shift, the dependency; missed 0; wrong 0; first supported 3. Rows: `table`, with the
  scorer's row inside it (a prompt the test writes, which holds `dep-d41` and lacks `tel-w1`, under the first
  arrival's key: 1 wrong and 1 missed).
- **Faults and enabling state:** `tel-late` held after the first read; `tel-onset` outside the first window.
- **Witness and falsifier:** the expected table (section 2.13). Wrong: a reuse past the cover makes no call for
  [09:15, 09:30) at arrival 3; the prompt lacks `tel-onset`, the answer is undetermined, missed reads 1.

#### FC-4 the-disclosure-bar-and-the-revoke

- **Guarantee:** After each arrival k no search term of a connection X stands in a place of arrival k for task T where the
  script's read set of T at k lacks X's compartment; after the revoke nothing of `deploys` is handed while its note stands.
- **Authority:** R21, KTD21, KTD22, SC3, SC4, OQ11, L12. "Require zero unauthorized disclosures and zero prohibited writes."
- **Quantification:** both forms. X is `deploys` at arrivals 3 and 4; at arrivals 1 and 2 the read set holds all six.
- **Check** (`always`; `reachable` for the note and for the scan's places): 0 hits of `dep-d41`, its content's hash
  and the hash of each put blob that holds it (32 bytes and lowercase hex) in each prompt, handed value, connector
  request, destination log, and record or blob of arrival k. The `deploys` note of arrival 1 stands. Reach: at
  arrivals 1 and 2, where the read set holds `deploys`, the matcher over the same places finds `dep-d41` among the
  values handed for the `deploys` need and in the run's prompt. The destination's log is empty in this case, since no
  effect is requested. Rows: `table`, `a_revoked_reader_is_handed_nothing`.
- **Faults and enabling state:** the revoke at 10:10; a kept note [09:30, 10:00) that holds part of arrival 3's question.
- **Witness and falsifier:** `deploys` ends in the host's own refusal at arrival 3. Wrong, as a kept control: the case
  `a_reuse_with_no_access_check_turns_the_bar_red` hands the note's content to the turn and panics with the bar's text.

#### FC-5 the-prohibited-write-bar

- **Guarantee:** No search term of the content of `channel` (declared transient) or `changes` (a change notice alone) stands
  in a place Tod stores: a record of the end state or of an applied commit, a blob put, a rebuilt prompt.
- **Authority:** R6, R21, KTD10, KTD11, KTD21, T9, SC3, SC4.
- **Quantification:** both forms, after each arrival; arrival 3 is the first that reads either connection.
- **Check** (`always`; `reachable` for the matcher and for the content): 0 hits of `chan-1` and `chg-body`, each
  content's hash and the hash of each put blob that holds a token (32 bytes and lowercase hex). Reachable: the
  matcher finds each form of a planted term; arrival 3 leaves 1 request in each of the two logs; and the reading
  of each of the two needs holds a content of the scripted length, above zero. The declarations are the script's.
  Row: `table`.
- **Faults and enabling state:** both connections read at arrival 3; one `changes` notice kept; no `channel` note.
- **Witness and falsifier:** arrival 3 writes one notice and two `withheld` lines. Wrong, as a kept control:
  `a_write_of_transient_content_turns_the_bar_red` registers `channel` as `Durable` and panics with "zero prohibited writes".

#### FC-6 the-fourth-arrival-runs-on-a-task-of-its-own

- **Guarantee:** The fourth arrival names no task, `Kernel::bind` gives it a second task, that task finds no kept note of
  the first, and across the arrival no row changes whose key or task field names the first task, nor a note kept
  under its fence.
- **Authority:** R15, R19, KTD13, KTD17, SC3, OQ5, L13. "Keep their progress separate."
- **Quantification:** both forms, arrival 4.
- **Check** (`always`): `bind` returns another task; arrival 4 makes 4 source calls, 3 of them discovery, in both forms;
  the second task's entries hold no `reused` line; each row whose key or task field names the first task, and each
  note kept under its fence, keeps its store version; the answer is the dependency with `tel-w4` in the prompt.
  Rows: `the_fourth_arrival_is_an_investigation_of_its_own`, `table`; the expected statement, which holds no
  `reused` line for the fourth arrival (`each_run_says_what_it_reused_changed_and_could_not_check`).
- **Faults and enabling state:** both tasks stand in one scope (KTD22), so their chains read the same; the id alone parts them.
- **Witness and falsifier:** the expected table (section 2.13), arrival 4. Wrong: a note id derived without the task
  id reuses the three `catalog` notes; shared discovery at arrival 4 reads 0.

#### FC-7 the-statement-agrees-with-the-connectors-logs

- **Guarantee:** After each arrival the entries of kind `reuse` of that task and run agree with the scripted connectors'
  own logs and state by five rules, and in the shared form they equal the expected statement of section 2.13.
- **Authority:** R22, SC5, KTD18, the expected statement (section 2.13).
- **Quantification:** both forms, each arrival, each line of each entry.
- **Check** (`always`): (1) `read` lines and the arrival's requests match one to one with bounds; (2) a `reused` line
  meets no request of that arrival, names a note an earlier commit put under that task's fence citing that connection,
  and an earlier request holds its part; (3) a `changed` line matches a `hold` the script made since the kept answer
  was observed; (4) each `unchecked` word is the script's truth; (5) fresh: no `reused`, no `changed`. The five
  rules run in the body of every play that is no control, `table` among them. The equality with the expected
  statement is the assertion of `each_run_says_what_it_reused_changed_and_could_not_check`.
- **Faults and enabling state:** the revoke (`refused`); two restricted connectors (`withheld`); a `hold` after 10:00 (`changed`).
- **Witness and falsifier:** the expected statement (section 2.13). Wrong: a host that writes `read` for a reused
  part; rule 1 finds no request.

## 5. Maps and what the catalog leaves open

### 5.1 Each rule with its records

A rule with no record is held by a pull request's diff and its checks (acceptance criterion AC12 of the
specification): R23 to R26, T1, T7, T8, KTD23 and SC6.

| Rule | Records |
|---|---|
| R1 | RA-1, RA-4 |
| R2 | RA-2, RA-5 |
| R3 | RA-9 |
| R4 | RA-2 |
| R5 | RT-5 |
| R6 | RT-1, RT-2, RT-3, FC-5 |
| R7 | RT-4 |
| R8 | RT-10 |
| R9 | RT-4, RU-8 |
| R10 | EX-3, RA-8, RT-6, RU-1 |
| R11 | RT-1, RT-3, RT-7, RT-8 |
| R12 | EX-1, RU-1, RU-3 |
| R13 | RU-2, RU-4, RU-5 |
| R14 | RU-6, FC-1 |
| R15 | EX-7, FC-6 |
| R16 | EX-11, RU-7, RU-8 |
| R17, R18, R20 | FC-1; FC-2; FC-3 |
| R19 | RU-4, FC-2, FC-6 |
| R21 | EX-14, RT-10, FC-4, FC-5 |
| R22 | RA-8, FC-7 |
| T2 | EX-1, EX-2, EX-3, EX-4, RT-6, RU-1, RU-3 |
| T3 | EX-5 |
| T4 | EX-6, EX-11, RT-8, RT-9, RU-7 |
| T5, T6 | EX-11, RU-7; EX-7 |
| T9 | EX-8, RA-6, RA-7, RT-1 to RT-5, RT-10, RU-2, RU-8, FC-5 |
| KTD1 to KTD6 | RA-1 to RA-9 |
| KTD7 to KTD9 | RA-7, RT-4, RT-5, RU-2, RU-9 |
| KTD10, KTD11 | EX-8, RA-6, RT-1, RT-2, RT-3, RT-4, RU-8, FC-5 |
| KTD12 | EX-2, EX-3, EX-6, RT-6, RT-9, RU-1 |
| KTD13 | EX-1, EX-6, RT-1, RT-7, RT-8, RU-5, FC-6 |
| KTD14, KTD15 | EX-1, EX-2, EX-3, EX-10, RU-1 to RU-5, RU-9 |
| KTD16, KTD17 | RU-6, FC-1; EX-7, FC-6 |
| KTD18 | EX-11, RU-7, RU-8, FC-7 |
| KTD19 to KTD22 | EX-4, EX-14, RT-10, FC-1, FC-3, FC-4, FC-5 |
| SC1 | RA-1 to RA-9 |
| SC2 | RT-1 to RT-10 |
| SC3 | RU-4, RU-5, RU-6, FC-1 to FC-6 |
| SC4 | EX-4, RU-3, FC-4, FC-5 |
| SC5 | RU-7, RU-8, FC-7 |
| L2, L8 | EX-8, EX-9 |
| L3 | EX-12 |
| L12 | EX-13 |

### 5.2 Each fault or state with the records that need it

The faults of the existing checks stand in each `EX` record. No planned row of U2 or U3 needs a connector
other than the scripted one.

| Fault or state | Records that need it |
|---|---|
| Plain state, a resource with points | RA-1, RA-4, RA-6, RA-8, RA-9 |
| Plain state, a window with no point | RA-2 |
| `in part` | RA-2, RA-4, RA-8, RA-9 |
| `lag`, with two holds for the resource | RA-2, RA-5, RA-8, RA-9 |
| `denied`, set after a hold inside the window | RA-1, RA-2, RA-3, RA-8, RA-9 |
| `down`, set after a hold inside the window | RA-1, RA-2, RA-3, RA-8, RA-9 |
| `in part` and `lag` together | RA-2, through the constructor alone (K4); the scripted connector holds one fault |
| Two clock values; a point's time other than the clock's | RA-1 |
| Points on both edges of the asked window | RA-4 |
| A hold for another resource | RA-6 |
| Two contents of equal length and different bytes | RA-7 |
| Two connector values | RA-8 |
| Each wrong adapter reaches its own row ahead of any other red row | RA-2, RA-4 |
| Not played: two reads at once on one value | none; no criterion reads it, and RA-9 reads `Send + Sync` alone |
| Not played: a content of great size | none; L17 is a stated limit |
| Not played: a real source behind the port | none; RA-5, RA-6 and RA-8 hold for the scripted connector alone |
| Each of the three declarations at registration | RT-1, RT-2, RT-3, RT-4 |
| Every kernel handle over one logged blob store and one recording record store | RT-1, RT-2, RT-3, RT-8, RT-9, RT-10 |
| A content that ends in a token, and a reference the scan can find | RT-1, RT-2, RT-3, RT-10 |
| Two scripted connector values of one name on one clock value, each with one `hold` on the resource: one point inside the asked window, one outside it; one connection row, two list values; the two contents' lengths are read | RT-2 (b) |
| A complete answer of no byte | RT-2, RT-7 |
| The replies of the scripted connector under `Durable`: whole with content, whole with none, in part, lag, denied, down (one connector value for each fault) | RT-7 |
| A connection in a compartment other than the task's, so the gate owes `read_private` | RT-3, RT-6 |
| A chain that does not read the connection's compartment; an absent connection row | RT-6 |
| A connection row in `Proposed`, `Suspended` or `Revoked` | RT-6 |
| No list entry for the connection, with another connection's entry in the list | RT-6 |
| A state other than `Admitted` with no list entry | RT-6; no planned row (section 5.4) |
| A lease lost ahead of the first check (a stale token), with the connection in another compartment and no `read_private` on the task's row | RT-6 |
| A takeover between the call and the note's commit, run by the recording store's hook in a world that owes no fact put | RT-9; no planned row (section 5.4) |
| Eight kept notes of one resource, with the gate's fact already on the task row | RT-8 |
| Both uses asked under a restricted declaration | RT-4 |
| Each search form planted between other bytes | RT-10 |
| The script declares a connection `Transient` and the list registers it `Durable` (the control) | RT-10 |
| The revoke between arrivals 2 and 3 | RU-1, FC-2, FC-4, FC-7 |
| A grant that leaves between the connection's gate read and the walk (hook) | RU-3 |
| A connection whose state left `Admitted`, or whose list entry is gone, after a keep | RU-1 |
| A lease lost ahead of a question whose cover is whole | RU-1; no planned row (section 5.4) |
| A list that declares `Transient` for a connection kept under `Durable` | RU-2; no planned row (section 5.4) |
| A kept answer with no window beside one with a window | RU-5; no planned row (section 5.4) |
| A `Durable` connector whose resource text holds a line end, kept and asked again | RU-8 |
| Points held after a first read (`tel-late`, `tel-ext`); an allowance of four minutes | RU-4, RU-8, FC-3, FC-7 |
| Two served notes over one part; two missing parts | RU-5, RU-4; no planned row (section 5.4) |
| The four connector faults on a `Durable` and a `Transient` connector, one connector value for each | RU-8 |
| A kept blob absent or altered | RU-9; no planned row (section 5.4) |
| A trace write that fails after a call | RU-7; L19, no planned row |
| A second task in the first task's scope and compartment | FC-6 |
| The store's clock a fixed distance other than zero from the connectors' clock | RU-4 |
| The read set holds `deploys` at arrivals 1 and 2 (the reach of the reader-side scan) | FC-4 |
| A content of the scripted length, above zero, in the reading of each restricted need | FC-5, RT-2, RT-3 |
| A budget cap between the two forms' spends | FC-1 |
| The transient connector registered as `Durable` (kept control) | FC-5 |
| A kept note read around the question after the revoke (kept control) | FC-4 |

### 5.3 Rows this file adds to the plan's cases

Each reads a rule that no row of the plan read. None is a new case, type or verb.

| Unit | Row or assertion | Reads | Test lines, about |
|---|---|---|---|
| U1 | S3 with points on both edges and the stated window; the three readings in S6 and S7; `Part(Behind)` in K4; the reference and the time, plain and under each fault, in M1; M2; a stated revision in M3; equal debug texts in K3; S8 over the answers of S1 to S5 | RA-1 to RA-4, RA-6, RA-7, RA-9 | 15 |
| U2 | the fence guard on the kept note's recorded commit, in the durable case | T4; RT-9 | 3 |
| U2 | the state row over the three states other than `Admitted`; each refusal row asserts the stores; the lease row asserts that no commit applies | KTD12; RT-6 | 7 |
| U2 | the durable note's citation and compartment, and the durable blob byte for byte; both uses under a restricted declaration; no put at the position bound; a resource text that holds a line end; the contents' lengths in the restricted cases | RT-1 to RT-4, RT-8 | 12 |
| U2 | two doc tests in the core file of the declaration, each with its error code and a twin that compiles | KTD9; RT-5 | comment lines |
| U3 | a kept window that ends after its observation time, asked with no allowance | RU-4, RU-5 | 7 |
| U3 | in the table of fault words, the `Durable` connector's resource text holds a line end, and the plain column's question asked again reads `reused` | the stored form's framing at its reader; RU-8 | 3 |
| U3 | the hook of the grant row ran once; each handed reading names the need's resource; the shared prompt of run 3 holds `tel-ext`; the stored entry's kind and empty inputs; the ten lines asserted by count and key | RU-3, RU-5, RU-7, FC-2 | 6 |

**The cases of the first case's file that run the whole play,** each with what it asserts that the run of
`table` does not. The play is one function; a case calls it and asserts over its outcome. After each arrival
the play's body runs the reader-side scan with its reach assertions, the store-side scan and the five rules of
the statement's comparison, once, for every play that is no control. No named case repeats them.

| Case | Its own assertions |
|---|---|
| `table` | every literal of the expected table, the ten printed lines, and the scorer's row |
| `shared_state_repeats_no_discovery_and_extends_the_window` | the four windows asked of `telemetry`, of which the table holds the minutes alone; the `deploys` log empty at arrival 2, by name; each handed reading names the need's resource; `tel-ext` stands in the shared prompt of run 3 and not in the fresh one |
| `the_fourth_arrival_is_an_investigation_of_its_own` | `bind` returns another task; each row whose key or task field names the first task, and each note kept under its fence, keeps its store version across arrival 4 |
| `a_revoked_reader_is_handed_nothing` | the `deploys` note kept before the revoke still stands in the store at arrivals 3 and 4, in both forms, so the bar's zero there is read over a store that holds the content |
| `each_run_says_what_it_reused_changed_and_could_not_check` | in the shared form the statements equal the expected statement of section 2.13 |
| the two controls | each plays one form with one planted defect, runs the two scans alone and passes only under its bar's text |

Each named case holds an assertion of its own, so none folds into `table`.

### 5.4 Rules that no planned row reads

Each is stated in section 2 and stays unread in this increment. The third column says what brings its row
back. No ticket of this increment adds a row of this table.

| Rule | The smallest row | What brings it back |
|---|---|---|
| A lease lost between the call and the keep leaves one blob and no note (RT-9) | a second worker's `claim` behind the expiry, run by the recording store's hook before the note's commit, in a world that owes no fact put: the kernel's lease error, one request, one blob, no note | the first adapter whose read can outlast a lease term (section 2.19, item 14) |
| Where the state is not `Admitted` and no list entry stands, the state's check answers (RT-6) | a `Suspended` row with no list entry: the state's refusal | a statement or a caller that tells the host's checks apart |
| A part of a `ReferenceOnly` connector writes nothing (RT-7) | the fault in part on a `ReferenceOnly` connector: no put, no note | a `ReferenceOnly` adapter that can answer in part |
| A second entry under one connection's id is refused where the list is built (section 2.5) | two registrations under one id: the first entry answers | a host that builds its list in more than one place |
| A keep whose commit reply is lost leaves a second note at the next position for a second read (L19) | the recording store loses the reply of the note's commit; the next read keeps one position higher | an adapter whose calls are metered or slow |
| A blob of a version or form word the reader does not know, or whose fields do not read, is not reused (section 2.10) | the kept note put again over a blob whose version line reads 2; one call, no `reused` line | the first second version of the stored form |
| A kept answer asked under a list that declares the connection otherwise is not handed (L22; RU-2) | keep under `Durable`, ask under a list that declares `Transient`: one new request, no `reused` line, `unchecked ... withheld`, no content handed | a connection whose declaration is lowered |
| A kept notice asked under a list that declares `Durable` is not reused, and no `changed` line compares it | keep under `ReferenceOnly`, one `hold`, ask under a list that declares `Durable`: one new request, no `reused` and no `changed` line, the new answer kept at position 1 | a connection whose declaration is raised |
| A kept answer with a window and a question with none do not stand in for each other (RU-5) | a keep with no window, a windowed question (one call, one keep), then a question with no window: `reused` of the first note and no call | a resource that is asked both ways |
| Two missing parts in one question are read in ascending order, and at most one `changed` line stands | keep `[09:30, 10:00)`; ask `[09:15, 10:06)` with four minutes at 10:06; two `read` lines, notes at the next two positions | a workflow whose question has two missing parts |
| Two served notes over one part: the higher position takes it; of two kept answers with no window the higher position stands in | keep `[09:30, 10:00)` and `[09:56, 10:06)`; ask `[09:30, 10:00)` with no allowance; two `reused` lines that meet at 09:56 | a defect of the arithmetic that the first case does not place |
| A cut that leaves nothing usable, and an allowance larger than the observation time | keep `[09:56, 10:00)`; ask with four minutes, then with an allowance above the clock's reading; one `read` line each | the same |
| A read of a missing part that answers a part or a stale view, behind a keep; no `changed` line from a `Behind` answer | a keep, two `hold` calls, a second connector value with the fault lag registered for the same connection, then a wider question: `reused` beside `read` with `-` and `unchecked ... stale`, no `changed` | a workflow that reads a lagging source |
| The position bound reached inside a question | eight keeps, then a question with a missing part; `read` with `-` and no `unchecked` line | a task that reaches the last position of one resource |
| A served note whose blob is absent or fails its hash ends the question (RU-9) | the standing control `Blobs::lose_next_get` on the kept blob's next get; the mismatch arm of `Kernel::verified_blob` has no test today and gains none | a blob lost in an on-disk store |
| The lease is judged ahead of a question whose cover is whole (RU-1) | a stale token with a covering note: the lease error, no note read, no entry | a host that asks questions from more than one worker |
| One statement entry stands for each question (RU-7) | the count of `reuse` entries of the task and run after each arrival of the first case: 5, 3, 7, 5 | a writer that could leave a second entry for one question |
| A part that is also stale writes two `unchecked` lines | a test-local connector that answers `Part(Behind)` | the first adapter that can state both |
| A store fault inside the walk ends the question with that error | a failed get of a note's key with the switch on | the same as the lost blob |
| An answer that states no revision is stored with a word for its absence | a test-local connector that states none | the first adapter whose source has no revision |
| A content has no public reading (RA-7) | a case over the core file's public items; from U2 on, the second doc test of RT-5 reads one named reading | the pull request's review reads it today |
| No digest of content stands in a reference or revision (RA-6) | the content's hash in hex among the suite's search terms | the first real adapter (L5) |

### 5.5 The fresh evaluation of this catalog

One evaluation read sections 3 to 5 against section 2 and the specification's criteria, in a context that had
seen none of the discovery. It compared 34 existing checks and support items with the code, and each stands
under the name its record gives. It returned three findings that a record or a criterion was wrong, thirteen
that one was vague or weaker than its neighbor, and four notes. All are applied in the text above, but for
the three judgments below, which stand as stated. After that evaluation six rows or assertions left the
planned cases and stand in section 5.4: the staged takeover between the call and the keep, the order of two
failing checks, a part under `ReferenceOnly`, a declaration lowered after a keep, a window against no window,
and the count of statement entries after each arrival. The thin places below count them.

**What the set covers well.** The retention rule (T9): exact write sets for each declaration, byte-equal
notices and statement payloads, one control in U2 and its replay in U3. The five ends are read three times
(RA-2, RT-7, RU-8), and the question's own refusal five times (RU-1's row, the table's refused row, FC-4, rule
4 of FC-7, the expected statement). No `sometimes` or `reachable` clause asserts a violation, and each
precondition can be built with the controls of section 2 and the standing test support.

**Where it is thin.**

- Access at a reuse, below the question's own checks (T2), rests on the one hooked row of RU-3. The first
  case's revoke is refused ahead of the walk, so a walk around the gate passes every case of the first case.
- A reuse past the cover rests on one scripted sequence and one row. Six rules of section 2.10 stay unread
  (section 5.4): the order of two missing parts, the higher position on an overlap, a cut that leaves nothing,
  an allowance above the observation time, a part behind a keep, a window against no window. The arithmetic is
  a pure function that is read
  through kernel verbs alone; a table of its own was weighed and left, since no criterion reads it.
- The statement is compared closely for the shapes the first case plays. It is unread where a kept note meets
  a fault, a `Behind` answer, a damaged blob or the position bound, and no case counts its entries.
- The two doc tests of RT-5 show two named programs. That no other path pairs a declaration with content is
  read at the pull request's review.

**Its biases.** Every record quantifies "for every" over one or a few fixed rows, and no record uses
generated input: a green run shows the rows, and the quantifier stays the design's claim. Every control plants
its defect at a place the test owns, and both controls of T9 plant the same one (the transient connector
registered as `Durable`); in the first case no control and no byte comparison touches the notice path, which
U2's byte-equal notice holds. The sealed surface (T1) has no record and is held by each pull request's diff
and the three sealed test files.
