# The word check accounts for a sender's record by project
Area: Operator commands

`tod check <root> <record>` judges a record on a root that holds projects. Each line states in the member `project` where its
delivery was posted, and the word looks it up there and nowhere else. This file adds to
`626-the-word-check-accounts-for-a-sender-s-record-of-its-deliver.md` and
`653-the-word-check-reads-the-payloads-of-operations-and-trace-en.md`, which describe the word. *A project*, *its source*,
*its label* and *its held key* are those of `605-a-project-is-a-scope-and-a-source-cursor-below-the-triage-ro.md` and
`606-one-intake-path-a-project-behind-the-gate-and-the-path-alone.md`. *The gain* of a project is the commit of a configured
start that adds the project's two rows to the root, as file 605 has it.

An operator who moves a root, copies it or goes back from it sends again what a record's line reads as `absent`. The door of a
root with projects stores a bundle or an empty delivery of the feed `dst` under its project's source, and any other body under
`intake` with the project's held key. The word looked under `triage` and `intake` by the plain id alone, so entry 653 ended a
record on such a root unjudged. The deployment of the second project (issue 624) waits for the comparison.

## The member `project`

| Value | What the line says | Where the delivery is looked up |
|---|---|---|
| a name, a string of the form `<owner>/<name>` | the delivery was posted on that project's path | the project's source with the line's `id`, and `intake` with the project's held key of that `id` |
| null | the delivery was posted while its path was no project's | `triage` and `intake`, each with the line's `id` |
| absent | nothing | as null, on a root that holds no project |

A name is judged by `named`, the function that judges a name of `TOD_PROJECTS`, and is compared byte for byte: one that
differs in the case of a letter is another project. One of another form refuses the record at status 2 with the reason
`project`, behind `id` and ahead of `hash`. A member of another type and a member that stands twice are `form`.

The two places of a name are the two where the door stores a body of that path. A line is looked up under no other key, since
one id on two paths is two deliveries: a line that also looked under `triage` could take the class of a delivery from ahead of
the gain, and a line that looked under the plain id in `intake` that of a held body from ahead of it. `Account::line` in
`crates/tod/src/serve/account.rs` calls `source` and `Project::held_key_of` of `crates/tod/src/serve/projects.rs`, which
`Project::source` and `Project::held_key` call too, so the label and the held key keep one form. `feed`, `hash`, the rule of
the least far find, the nine classes and the two lines of counts stand as entry 626 has them.

## What is not judged

The account ends as not judged, at status 1 with nothing on standard output, for the first of these, and then for the landed
reasons from `a stored task` on:

1. `tod check: not judged: a stored project`, where the root holds a stored source cursor of a source other than `intake` and
   `triage` and a line of the record lacks the member. On such a root the plain id finds no project's delivery, so a class for
   that line would be a guess. Null is the sender's own statement that no project's path took the delivery.
2. `tod check: not judged: a stored body`, the landed reason. It now also ends a record where a source cursor's body does not
   decode, or is not that of its row by the column `key` (`agrees`).
3. `tod check: not judged: a project of the record`, where a line names a project whose source no stored source cursor has. The
   gain writes that cursor with the project's scope in one commit, ahead of the project's first delivery, so a record store
   without it holds no event of that project. Without this end each line of a mistyped name would read `absent`, and be sent
   again.

The first and the third are read from the cursors that the walk of the record store collects (`Found::projects`), so they hold
on a root with no spool and no sink as on one that serves. On a sound root a record in which no line holds `project` keeps its
answers, its refusals and its lines to the byte, with projects and without.

Issue 707 set `a project of the record` ahead of `a stored body`. The lead turned the two on 30 December 2026, at round 1 of the
review: a root in which a row did not read cannot say which projects it holds. A project's cursor under a kind that is none, or
with the body of another cursor, would else read as a root from ahead of the gain, whose lines the runbook has sent again. So,
behind the reads that stand ahead of the account, a line with no member `project` still ends the record as `a stored project`
where another project is counted. Else a row that did not read ends the account as `a stored body`, ahead of the look at the
names, a record with no `project` too: the root's one project can have lost its name that way, and its held deliveries would
read `absent`. `tod check <root>` with no record keeps each answer, since `Stored::row` makes no such comparison.

## The memory

By `DeliveryId::to_bytes` a line with a name and an id of 14 bytes holds keys of 42 and 99 bytes, where a plain line holds 22
and 22. That is about 100 MB more at 1,048,576 lines: a count of the keys' bytes and no reading. A name on each of 1,048,576
lines cost about 114,700 KB more on one host, where the pages say about 100 MB. The account also holds the source of each distinct
name of the record, 26 bytes of text.

## The cases

The first five stand in `crates/tod/tests/start/account.rs`, over the built binary and roots that a configured service left,
with one project, with two or with none, in the build with the feature `agent`. Each reads the whole line of the counts.

| Case | What it holds |
|---|---|
| `one_id_on_two_paths_and_ahead_of_the_gain_is_three_deliveries_with_a_class_each` | one id on two paths, done and open, and `absent` by null; one id that is done on both paths beside an open task of it under `triage` from ahead of the gain; an id from ahead of the gain alone, a bundle and a body of another feed; a cancelled task of a project; a record whose lines with names are all `done` |
| `a_held_body_of_a_path_is_told_by_its_project_s_line_and_parted_from_a_bundle_of_its_id` | a body of another feed on a path, taken in and in the spool alone, by its own name, by the other and by null; the held key as the id of a line with null; an empty delivery in the spool alone; a body of another feed beside a bundle of its id, parted by `feed` and by `hash` |
| `a_record_with_a_line_of_no_project_or_with_a_name_that_the_root_lacks_is_not_judged` | `a stored project` and `a project of the record`, their order, and `a stored body` between them; a name in another case; a name that the root lacks ahead of one that it holds; each with and with no spool and sink, on a root with projects and on one without, whose spool holds a row of a project |
| `a_cursor_that_is_not_that_of_its_row_ends_the_record_as_a_stored_body` | the cursors of both projects under the kind 99, with each other's body, and with that of `triage`, each beside `tod check` with no record at status 0 |
| `a_project_s_name_and_an_id_count_to_each_letter_and_space_and_its_lines_are_counted_by_class` | a name of 101 bytes in letters of both cases and an id with a space at each end, `done`, `unbound` and `absent` in one count; a name with one letter more as `a project of the record`; a name with a space at one end refused as `project` |
| `a_record_is_judged_ahead_of_the_mark_the_lock_and_the_root`, in `crates/tod/tests/serve.rs` | the reason `project` with its place between `id` and `hash`; the longest part of a name and one byte more; the member twice; null on a root with no project; beside a cursor of no project the classes by null, and `a stored project` for a line that lacks the member; `a project of the record` ahead of `a stored task`, and behind `a stored body` and the class `payload` |

Two landed rows of the last case change: the text `tod` is refused by `project` in the place of `form`, and null is judged.

## Limits

- A line with the name of another project that the root holds is told by no class. It reads `absent`, or what a
  delivery of that id on the other path gives it. The runbook takes the name from the deployment's record for that reason.
- An id whose text equals a labelled held key meets that key: a line with that id and null finds the held body of a project. A
  line with the project's name finds the body of such an id too, where it was posted ahead of the gain.
- A stored cursor beside `intake` and `triage` that is no project's ends a record with a line that lacks the member, as
  before. Where every line states it, the account passes that cursor over.
- The line of `a project of the record` does not say which name the root lacks, since no line of the word holds a text of the
  record. So the runbook has the word prove it on the lines of one name alone.
- A project's cursor under the code of a kind that neither reader decodes, such as a wait or a note, is passed over, as entry 626
  has it of such rows. A line with that name ends as `a project of the record`, and a record with no `project` can take classes
  there.
- A row of the spool with a project's source, the longest id and the longest kind needs fewer than 380 bytes by count, below
  the 489 that a cell keeps on its page. So the account reads it as it reads a row of `triage`.
- A build of issue 605 without issue 606 gains a project and still stores each delivery by the plain id. A line for such a
  delivery takes null. By file 605 no deployed root names a project under that build.

## The runbook pages

`a-copy-of-the-data-directory.md` and `a-start-refused-by-the-word-rows.md` order a record with the member on each line. These
choices go past the words of issue 707:

- *Two cases stay in the list in which the comparison is passed over:* a `tod` that refuses the member, and a root whose
  projects' names cannot be found. No record can be written for such a root, and null on each line would send held deliveries
  again. Each other root that holds projects is compared.
- *The two ends of a project stand apart from "Any other end",* since that end stops the unit. They ask for a corrected record
  and a new run on a sound root.
- *The word proves the project that the root lacks.* The lines of one name go into a file of their own, and the word on that file
  alone ends as `a project of the record` or gives classes. Without that run the lines of a held project could be sent with no
  class read. The counts of both files show that no line was lost by a mistyped name. A 202 in that file is a stop, since the
  copy lacks what its root had answered.
- *A delivery with several lines is sent only where each reads `absent`, and then one time.* Its 202 is a stop in that case
  alone, since the root can hold it by one line while the others read `absent`. The sender says which lines are of one delivery,
  since two deliveries on two paths can share an id.
- *The bodies of each path are judged apart,* since one id on two paths is two deliveries and the root keeps both. So `absent`
  is said by the line's `project` where it states one.
- *A record with a malformed name tells the build.* A build from ahead of entry 653 gives classes to a record with no `project` on
  a root with projects. This build refuses the name `tod` as `project`, and an older one refuses the member as `form`.
- *The sender accounts for each null,* since a program that writes null for a name it lacks passes the word.
- *Each `absent` line has a second look at every other place.* A wrong name that the root holds reads `absent`. The pages had such
  a line sent on the wrong path, or had its 202 stop a sound root, as an outside play of 30 December 2026 found. The names come
  from the `spend` lines of `tod status`.

## The sentences of landed entries that this change ends

Each stands whole in its own file, which keeps its bytes. What holds now stands behind it.

`626-the-word-check-accounts-for-a-sender-s-record-of-its-deliver.md`:

- The row "| `project` | none: a line with this member is refused, whatever its value, until a later ticket brings the account by project. |".
  It holds a project's name or null, or is absent, by the table above.
- "`tod check: the record: line <n>: <reason>` for the first line that fails, with the first reason of this list: `long`;
  `many`; `form`, for a line that is no JSON object, has no `id`, has a `project`, or holds one of `id`, `feed` and `hash`
  twice or as no string; `id`, for an id outside its bytes; and `hash`." A line with `project` is no longer `form` for that
  alone. It still is where it holds the member twice, or holds a value that is neither a string nor null. `project`, for a
  name of another form, stands between `id` and `hash`.
- "The record names no source, so each line is looked up by its id under both." That holds for a line with null and for one
  that lacks the member. A name gives the source, and the key under `intake`.
- "Not judged, on standard error at status 1, is `tod check: not judged: ` and the first of:". `a stored project`, which entry
  653 set ahead of the three reasons of that list, ends a record with a line that lacks the member on a root that holds a
  project. `a project of the record` stands behind the first of the three, `a stored body`, and ahead of `a stored task`.
- "It decodes the body of each event that a line names, of each task, of each operation and of the store's own scope." It also
  decodes that of each source cursor, and compares its key with the column `key`. A cursor that fails either ends the record as
  `a stored body`, beside the causes that the list behind "Not judged" gives that reason.
- "The account reads no project's source. A delivery that was posted on a project's path reads `absent`, until a ticket behind
  this one and issue 606 brings the account by project." It reads the source of each project that a line names. Such a
  delivery reads its class by a line with that name.
- "A stored event whose column `delivery` holds the source and the id (`DeliveryId::to_bytes`)." For a line with a name the
  column of an event under `intake` holds the project's held key of the id.
- "On the spool's pages of 4,096 bytes a cell keeps 489 bytes at least, and a row of either source with the longest id and the
  longest kind needs fewer than 360." A line with a name takes its class from a row of a project's source too, which needs
  fewer than 380.
- "The word holds two keys for each line, one event for each of them that has one, and one entry for each stored task and for
  each task that an operation names, beside the entries of the walk." It also holds the source of each distinct name. The same
  holds for "With a record it also holds the keys of the lines, the events that they name and the stored tasks."
- "The account by project. Until it lands a line with `project` is refused, and the runbook orders no record on a root that
  holds projects." It waits no longer, and both runbook pages order a record there with the member on each line.

`653-the-word-check-reads-the-payloads-of-operations-and-trace-en.md`:

- "`tod check <root> <record>` does not judge a record on a root that holds a project." It judges none there where a line
  lacks the member. The same holds for "a sender's record is not judged on a root that holds a project" at the head of that
  file.
- "A start admits such a cursor for a project alone, and `Account` looks a delivery up under these two sources alone, so it
  can tell nothing of another source's deliveries." The first half holds. `Account` looks a line with a name up under that
  project's source and under its held key, and so tells what the root holds of that project.
- "The account reads no project's source in any of the three. The account by project, a later ticket, lifts this end." This is
  that ticket. On a root that holds a project the end stays for a record with a line that lacks the member.
- "On a root that holds a project no line takes a class." Each line does where every line states the member and the root holds
  each project that a line names.
- Of a row of the spool with any source: "It passes on a root with no stored project. On a root with one the account reads no
  row of the spool." On a root with one it reads them where neither of the two reasons above ends the record.
- Of the account's open of the spool: "It does so where the four reads find none and the root holds no project." It does so
  on a root with projects too, where neither of the two reasons ends the record.
- "`a stored project` stands ahead of the three." It does. `a project of the record` stands behind the first of the three.
- "No such line reads `absent` on a root with a stored project from this change on: the word does not judge the record. The
  account by project, a later ticket, lifts this refusal." A line with the right name reads its class, and one with a wrong
  name can read `absent`.
- "Its four reasons do.", of the reasons that stand behind the second look at the files. Five do.
- "`a_record_on_a_root_that_holds_a_project_is_not_judged` holds the fourth, ahead of the three." It holds it still, for a
  line that lacks the member. The third case above holds the fifth, with the order of the two.
- "A stored cursor beside `intake` and `triage` that is no project's reads as `a stored project` too." It does where a line
  lacks the member.
- "Its account passes over those rows of the spool, as before, so a line that names one of those deliveries reads `absent`."
  That holds for null and for a line that lacks the member. A line with the project's name ends the record as
  `a project of the record`.
- "the sentence that a delivery of a project's path reads `absent`: the word ends there as `not judged: a stored project`;" in
  the list of the runbook's lines that wait. Both pages state the member now, and the other lines of that list still wait.
- "The account by project." under "What waits". It waits no longer.

## What stays out

- A class that tells a line of the wrong path. The word would have to look under the other projects' keys, and could not tell
  a wrong name from one id on two paths.
- A count by project. The rows give the class of each line, and the record its project.
- A record that the word writes.
