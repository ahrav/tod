# One case prints the facts and the records of one saved pass
Area: Eval rig

Ticket 721, an addition to the paired comparison of four triage arms (#684). *A part*, *an event* and *the freeze file* are
those of `694-the-frozen-set-of-the-triage-comparison-is-read-whole-or-ref.md`. *A record*, *a pass* and *the reports document*
are those of `695-four-arms-answer-one-frozen-event-list-in-one-record-form.md`. *The entry* is the case `comparison::the_entry`
of `697-the-comparison-prints-one-table-and-reads-it-behind-a-gate.md`. *The caller* is whoever runs the case of this file.

**The rule.** The case `comparison::the_records_of_a_pass` of the target `comparison_table` reads one saved pass and prints its
facts and one record for each event. It serves whoever reads a saved pass by the repository's own reader.

**Why the caller gets records and no score.** A score is the repository's own rule applied to the labels. The caller needs what
the reader read and nothing that the repository made of it. The printed text therefore holds no label, no score, no path and no
other text of the part.

## One reader

The function `saved` reads the folder of a pass for both cases: the document's bytes, the lock on `data`, the look at the logs,
the open of the stores as found, the root, and what the case looks up in the open store. It takes the variable's whole name for
its refusals. The stores close ahead of the lock's end. The lock stands over every read of `data`, the document's bytes are read
ahead of it, and only the decoding of bytes in memory runs behind it. Each case then gives the document and the root to
`reports::records`. The entry looks for an event row of an earlier pass between the two, so its refusals keep their order. Its
text and its files are those of ticket 697.

## The variables

    TOD_PASS=<folder> TOD_PASS_PART=<directory> TOD_PASS_FREEZE=<file> \
      cargo test --locked -q -p tod-sim --test comparison_table -- \
      --exact comparison::the_records_of_a_pass --show-output

| Variable | Value |
|---|---|
| `TOD_PASS` | a folder that holds the saved document as `reports.json` and the copy of the root's data directory as `data` |
| `TOD_PASS_PART` | the root of a part |
| `TOD_PASS_FREEZE` | the part's freeze file: given for a part whose manifest says `holdout`, left out for one that says `dev` |

A held-back part is read beside the development part of this repository, as the entry reads it. Each path is absolute and
stands. The case fails ahead of its first printed line, and the refusal opens with the name of the variable at fault, or with
both names where a part was read by a freeze file:

- a variable that is empty, relative or names no path that stands, and any other name that opens with `TOD_PASS`;
- `TOD_PASS` or `TOD_PASS_PART` where it is absent and another variable of the prefix is set;
- `TOD_PASS_FREEZE` where it is no regular file;
- `TOD_PASS_PART` where its files do not read, and where the part's reader refuses a part that has no freeze file beside it,
  with that reader's word: `alone` for a held-back part;
- `TOD_PASS_PART by TOD_PASS_FREEZE` where the part's reader refuses a part that has one, with that reader's word and place. The
  fault is in either file. `freeze` at a line and a column is a freeze file that does not read as its form, `version` or `form`
  at `freeze` is its `v` or one of its two hashes, and `frozen` at `manifest.json` is a part of another digest;
- `TOD_PASS` where the document, the lock, the logs, the stores or the root is refused.

With no variable of the prefix the case reads a made pass over the development part of this repository, prints it, compares its
whole text and ends well. So the default run holds the form.

## The printed text

The case prints by `println`, so the test harness captures the text and `--show-output` shows it apart from the harness's own
lines. The first line is `tod-pass` and a JSON object of six members in this order:

| Member | Value |
|---|---|
| `part` | the content hash of `manifest.json`, 64 hexadecimal digits |
| `events` | the count of the manifest's events |
| `completed` | `true` where each event that is not malformed has an event row whose delivery id is `triage` with its `case`, whose `payload_hash` is the content hash of its frozen envelope and whose `task` names a task of the root, and where each task of the root is done or cancelled |
| `capped` | whether the root holds the note of a budget alert |
| `cost_billionths` | the sum over the root's trace entries |
| `arrivals` | the content hash of the ids of the root's event rows, sorted by their bytes, each with a line end |

The members' order is written by hand, since the workspace's JSON values print their members by name.

Behind that line stands one line for each event in the manifest's order: `tod-record` and the record's own line of `arm::lines`.
The record holds the cause that the agent wrote.

**Why a row counts with the frozen payload alone.** A row of other bytes under an event's key is no arrival of the event as the
part holds it. With the key alone it counts as one, and the event's record reads `none`. The reader asks the same hash of each
answered event, by its word `no-row`.

**Why a row counts under `triage` alone.** The service stores a routed event under the source `triage`. A row of another source
with the same key and payload is another delivery. Counted, it would hide that the event's own row has no task.

**Why a row counts with its task alone.** The intake stores an event's row in one commit, and the router makes its task in a
later one. A paused scope leaves the row with no task. A pass that broke off there holds each row and no open task, and the
events that no task took print `none`, as an unanswered event does. `completed` is there to tell such a pass from a whole one.
The ticket's text asks for the row, and the specification's owner ruled on 30 December 2026 that the row stands under `triage`,
that its payload is the frozen one and that its `task` names a task of the root. The owner read the root of one service at
`562ad63a077b` on that day. Each of the 43 sound events of the development part had a row with a task of its own, the five exact
repeats among them. The malformed event had a row with no task, under the source `intake` where the others stand under `triage`.
`completed` asks nothing of that row.

**The lines end at U+000A alone,** and the caller splits the text at that character. A U+000A in a cause prints as an escape of
its JSON text, so under that split a cause opens no line. U+0085, U+2028 and U+2029 in a cause print as themselves, and a reader
that splits at them cuts a record in two.

**The figures are whole.** Both members `cost_billionths` and the record's `elapsed_ms` are unsigned 64-bit integers, and the text
holds their exact digits. A parser that holds numbers as doubles can round a value above 9007199254740991.

## Limits

- **The text of a real pass is private,** for a `dev` part as for a held-back one. It holds the pass's cost and each answer's cost,
  and for a held-back part its event ids and the causes too. The text of a refusal can name a held-back event or a family. Whoever
  holds either text keeps it out of this repository, its issues and its pull requests, by "What stands in public" of ticket 694's
  file. The case enforces nothing about where the text goes. It prints cost, where the entry's public text has none, since no public
  text is made from it. The text of the default run holds made values alone and may be shown.
- **A run that no variable of the prefix reaches ends well and prints the made pass** in the form of a real one. For the
  development part, `part` and the count of `tod-record` lines are those of a real pass. An empty value or an unknown name of the
  prefix fails the case, so only the loss of every such name gives this run. The caller checks that the variables reach the test
  binary, behind any program that filters the environment.
- The case cannot tell whose pass a folder holds, nor that the copy was taken behind the pass's end.
- Two reads of one folder print equal text. Two passes on roots of their own print different `arrivals` where each has an event
  row, since a service draws each row's id. Equal `arrivals` of two passes are a reason to look: copies of one root have them, and
  so have two roots with no event row. Equal `arrivals` say equal ids and leave the rest of the rows open. Different ones do not
  say that no id is shared.
- No freeze file pins a `dev` part, so the caller compares `part` with the digest that it holds.
- The caller counts the `tod-record` lines against `events`.
- The case opens the stores of `data`, which can write there, so it is handed a copy.
- `reports::records` finds an answer's row by the event id and the payload hash that the answer names. No check says that this
  row is of the event's own delivery. The roots of the comparison serve no project, by the ruling of 30 December 2026.
- `completed` does not compare the compartment of a task with that of its event row, and two rows can name one task. The sound
  rows of a made root share one.
- A task that is still open at the stop makes `completed` read `false`, so a pass in which one event got no answer by its stop
  time reads as one that broke off. A `true` does not prove that the document holds every answer.
- `completed` is `true` where an event's task was cancelled ahead of its answer, and the record of that event reads `none`.
