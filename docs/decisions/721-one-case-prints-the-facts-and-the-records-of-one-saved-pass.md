# One case prints the facts and the records of one saved pass
Area: Eval rig

Ticket 721, an addition to the paired comparison of four triage arms (#684). *A part*, *an event* and *the freeze file* are
those of `694-the-frozen-set-of-the-triage-comparison-is-read-whole-or-ref.md`. *A record*, *a pass* and *the reports document*
are those of `695-four-arms-answer-one-frozen-event-list-in-one-record-form.md`. *The entry* is the case `comparison::the_entry`
of `697-the-comparison-prints-one-table-and-reads-it-behind-a-gate.md`.

**The rule.** The case `comparison::the_records_of_a_pass` of the target `comparison_table` reads one saved pass and prints its
facts and one record for each event. A judge outside the repository grades the shipped agent by its own rule, and it reads the
pass by the repository's reader through this case.

**Why the judge gets records and no score.** A score is the repository's own rule applied to the labels. The judge applies
another rule to labels that it holds, so it needs what the reader read and nothing that the repository made of it. The printed
text therefore holds no label, no score, no path and no other text of the part.

## One reader

The function `saved` reads the folder of a pass for both cases: the document's bytes, the lock on `data`, the look at the logs,
the open of the stores as found, the root, and what its caller looks up in the open store. It takes the variable's whole name
for its refusals. The stores close ahead of the lock's end. Each case then gives the document and the root to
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
stands. The case fails ahead of its first printed line, and the refusal opens with the name of the variable at fault:

- a variable that is empty, relative or names no path that stands, and any other name that opens with `TOD_PASS`;
- `TOD_PASS` or `TOD_PASS_PART` where it is absent and another variable of the prefix is set;
- `TOD_PASS_FREEZE` where it is no regular file;
- `TOD_PASS_PART` where the part's reader refuses, with that reader's word: `alone` for a held-back part with no freeze file,
  `frozen` for a part of another digest than the freeze file's, and `freeze`, `version` or `form` at the place `freeze` or at a
  line and column for a freeze file that the reader refuses;
- `TOD_PASS` where the document, the lock, the logs, the stores or the root is refused.

With no variable of the prefix the case reads a made pass over the development part of this repository, prints it and compares
its whole text, so the default run holds the form.

## The printed text

The case prints by `println`, so the test harness captures the text and `--show-output` shows it apart from the harness's own
lines. The first line is `tod-pass` and a JSON object of six members in this order:

| Member | Value |
|---|---|
| `part` | the content hash of `manifest.json`, 64 hexadecimal digits |
| `events` | the count of the manifest's events |
| `completed` | `true` where each event that is not malformed has an event row whose `task` is set, and each task of the root is done or cancelled |
| `capped` | whether the root holds the note of a budget alert |
| `cost_billionths` | the sum over the root's trace entries |
| `arrivals` | the content hash of the ids of the root's event rows, sorted by their bytes, each with a line end |

An event row belongs to the event whose `case` is the row's delivery key. The members' order is written by hand, since the
workspace's JSON values print their members by name.

**Why a row counts with its task alone.** The intake stores an event's row in one commit, and the router makes its task in a
later one. A paused scope leaves the row with no task. A pass that broke off there holds each row and no open task, and the
events that no task took print `none`, as an unanswered event does. `completed` is there to tell such a pass from a whole one.
The ticket's text asks for the row, and the specification's owner ruled on 30 December 2026 that the row's `task` is set too.

Then one line for each event in the manifest's order: `tod-record` and the record's own line of `arm::lines`. The record holds
the cause that the agent wrote. A line end in a cause prints as an escape of its JSON text, so a cause opens no line.

## Limits

- The case cannot tell whose pass a folder holds, nor that the copy was taken behind the pass's end.
- Two roots with no event row have equal `arrivals`. Equal `arrivals` say equal ids and leave the rest of the rows open. The
  judge compares the `arrivals` of its two reads.
- No freeze file pins a `dev` part, so the judge compares `part` with the digest that it holds.
- The judge counts the `tod-record` lines against `events`.
- The case opens the stores of `data`, which can write there, so it is handed a copy.
- `completed` is `false` too for a pass in which one event got no answer by its stop time, since that event's task stays open.
  It tells a pass that broke off from a whole one, and it does not tell why.
- `completed` is `true` where an event's task was cancelled ahead of its answer, and the record of that event reads `none`.
