# Each judgment names its task's project and the projects whose rows it cites
Area: Triage

Ticket 607, milestone SU3 of issue #603. On a root that holds projects, the judgment of a project's task names that
task's project and each project whose stored rows it cites. The health document lists the stored projects. Three tests of
a default build read the campaign's three project measures from those members, over a root that each test makes. A root
with no project stores and serves the landed bytes. This file stands beside
`605-a-project-is-a-scope-and-a-source-cursor-below-the-triage-ro.md` and
`606-one-intake-path-a-project-behind-the-gate-and-the-path-alone.md`.

## The judgment's two members

Each of the three verdicts gains two members behind its last landed one, in this order:

| Member | Value |
|---|---|
| `home` | the name of the project of the task's scope |
| `cited` | the distinct names, in ascending byte order, of `home` and, for a `repeat`, of the project of the scope of the operation row that `repeats.operation` names |

- They are written exactly where the task's scope is a stored project's. Neither is ever `null` or empty. A task of the
  triage root writes the landed bytes on every root.
- An operation row of the triage root names no project, so a project's repeat of such a report cites its own project alone.
- Both come from stored rows: the task's scope, the operation row's scope and the table of stored projects. No byte of a
  session's document, of a bundle or of a delivery key reaches them.
- A judgment is fixed at its first composition. A resend sends the stored bytes, so a judgment that was composed with no
  member is delivered with none.
- `Judgment` keeps its variants and their fields. `Judgment::payload_of` writes the two members around it, and
  `Judgment::payload` writes the landed bytes.

**The payload's rule at `v` 1.** A writer may add a member behind a verdict's last one. A landed member keeps its name,
place, form and meaning. A reader ignores a member that it does not know. The payload stays at `v` 1 under this rule. No
production code of the repository decodes a judgment. A reader outside the repository that parses a judgment by a closed
form breaks on the two members, so it must be named ahead of the first deployed start of this build (OQ-S6, which stays
with the campaign's lead).

## The table of the stored projects

The course asks no read beside the landed one, so the launch hands it the stored projects as pairs of a scope's id and a
name. `serve::projects::scopes` reads them at each launch, below `triage::session::launch`, whose signature stays. It
reads one page of the source index and one Scope row for each cursor beside `intake` and `triage`. A root with no project
costs the page alone.

- A failed read, a Scope row that is absent and a project with no one name each fail the snapshot, so no session starts. A
  table that lacked the project would leave the two members out of a judgment for good.
- A cursor whose scope has no parent is no project and is passed over. The read asks no more of a parent than that one
  stands: a start admits no further cursor whose scope is no child of the triage root.
- `listed` of file 605 is not used here. It reads the triage root by two further reads. It also takes a Scope row that did
  not read for one that is no project's, and the launch must tell the two apart.

**The inputs file.** The table is a fourth part of the one inputs file, behind the delivery, the stored judgment and the
replay's outcome. The service writes the file for the peer that it starts from its own image, so no file of three parts
meets a newer peer. The bound `INPUTS_MAX` stays at 164,368 bytes:

| Part | Greatest charge in bytes |
|---|---|
| the stored judgment, 4 for each of 32,768 bytes | 131,072 |
| the build, the invariant and the delivery's key, 6 for each of 768 bytes | 4,608 |
| the ids, the names and the marks of the three landed parts | 1,024 |
| the table, 8 pairs of 6 for each of 201 name bytes and 72 for the id and the marks | 10,224 |
| the sum | 146,928 |

An id is at most 65 bytes, sixteen numbers of three digits in brackets with their commas. The quotes, the pair's brackets
and its two commas are 6 more. The specification has the bound grow by the table's greatest length (SD10). The landed
bound already holds the sum, so it stays, and the assertion beside it takes the table's term.

## The health document's member `projects`

On a root that holds projects the document gains a sixteenth member, last, behind `gate`. It holds one entry for each
stored project, in ascending byte order of the names. An entry holds `name` and then the ten landed members of an entry
of `sources`, where `source` is the project's label.

- The list comes from the stored rows, by `project_sources` of file 606, and never from the configuration. The first
  document of a start that gains a project lists what the root held ahead of the gain. The document behind the settled
  write lists the gained projects too.
- The member is absent on a root with no project. It is never `null` or empty.
- Where the stored projects do not read at a pass, the document keeps the list of the last pass that read them, since no
  word of the binary takes a project out. Where the read for the first document fails, the member is absent until a later
  pass reads the list.
- The read of a source's figures takes a project's scope only where its parent is the triage root, and a scope of `triage`
  or `intake` only where it has none. Any other scope reads `unreadable`. A `quiet` or `busy` entry reads `paused` where
  the store, the triage root or the project's own scope is paused.
- A failed append under a project's source shows in that project's entry, as one of `triage` shows in its row.
- `sources`, `Figures`, the health file and `v` 1 keep their form.

## The measure tests

The target `measures` of the package `tod` stands in a default build and holds `measure::projects_onboarded`,
`measure::projects_spanned` and `measure::cross_project_changes`. Each makes a root through one function and prints one
line on standard error, `tod-measure {"measure":"<name>","value":<n>,"made":true}`:

| Measure | Value |
|---|---|
| `projects_onboarded` | the count of entries of the document's `projects` |
| `projects_spanned` | the greatest count of distinct names over `home` and `cited` of one judgment, 0 with none |
| `cross_project_changes` | the count of judgments with two or more such names |

They read the document that the health module builds, through `serve::run::Board`, and the lines of the sink's file. They
assert no threshold. One further case asserts 2, 2 and 1 through the same function, starts each measure case by its name
and reads the case's two streams apart.

- **The line's place.** The line stands on standard error behind a line end. With one test thread the harness writes the
  case's name to standard output with no line end, so a reader that joins the two streams would otherwise find the line
  behind that text and not at a line's start.
- **The wiring (OQ-S9).** The first choice of the specification holds, and no fallback was taken: a scripted runner drives
  the landed course over the on-disk stores in a default build. The runner is that of `crates/tod/tests/p7/peer.rs`,
  mounted by its path.
- **The planted pair.** No start of a default build registers the `triage` pair. The target plants it by one commit in the
  form that a configured set-up writes, and then calls the gain of file 605.
- **A made load (SD14).** Every reading of these tests is of a load that a test made, and each line says so. By the lead's
  ruling on OQ-S4 such a reading opens no entry. This ticket changes neither the campaign's judge nor its contract.

## The sentences this widens

Each is quoted whole. The published and landed texts keep their bytes. *The companion* is
`docs/properties/triage-agent-deployment.md` at commit `6619c4b34906` of the branch `tod/tod-1/shape-98`, the companion of
issue #533.

- The companion, section 2.11: "Its member `sources` lists `triage` and `intake` on a configured service and `intake`
  alone on the other, in the file's landed form, so no member and no line is added." On a root with projects one member,
  `projects`, is added. The sentence holds on every other root.
- The companion, section 2.11, the last sentence of its entry on the health document: "Where a sent bundle went is read
  from the two `accepted` figures; the figure of `triage` counts each appended job result as well." On a root with projects
  a sent bundle is read from the `accepted` of its project's entry. The `accepted` of `triage` counts what `triage` took
  ahead of the first gain and each job's result since.
- `570-the-source-of-the-health-document-states-the-bound-on-pendin.md`: "`pending_after_ms` is null where the cursor of
  `intake` or its scope does not read as a root scope: a read that fails, an absent row, a row of another kind, or a scope
  that `setup::intake_root` does not take, such as one with a parent." It holds for `intake` and `triage`. A project's
  entry is read through a scope whose parent is the triage root, and there the bound is null where that scope or the
  triage root does not read.
- The file of ticket 570 above: "The top level keeps its fifteen members and the gate its two, and no landed member moves
  or changes its value." On a root with projects the top level holds sixteen. The rest holds.
- The companion, section 2.13: "The launch writes them as one file under `inputs/`, mode 0600, in the package's own
  serialized form (private to one build, no version), at most the sum of the typed bundle's bounds and of #517's bounds
  for reads (c) and (d), 164,368 bytes." The file holds the table of the stored projects too, inside the same figure.
- `551-the-launch-hook-the-error-stream-s-setting-and-the-triage-ar.md`: "The form is JSON of three parts: the typed
  delivery, the stored judgment and the replay's outcome." It is JSON of four parts, the table last.
- The same file: "`Snapshot::read` reads the file once, ahead of the loop, and at most `INPUTS_MAX`, 164,368 bytes." It
  holds as it stands.
- The same file: "The file is JSON and holds no locator, so its longest form is another sum: at most 4 bytes for a byte of
  the judgment, 6 for a byte of the build, the invariant and the delivery's key, and 1,024 for the ids, the names and the
  marks." The sum gains the table's 10,224 bytes.
- The same file: "The three host reads are made in the service, and the course runs in the peer, which holds no store
  handle." The service makes a fourth read, of the stored projects.
- `523-a-killed-run-is-finished-from-the-task-s-own-rows.md`: "**`Snapshot` holds the three reads.**" It holds the table
  of the stored projects too, which is no row of the task's own.
- `522-a-judgment-is-one-operation-of-two-kinds-with-one-payload-fo.md`: "The members stand in this order." The order
  holds, and the two members stand behind each verdict's last one.
- `605-a-project-is-a-scope-and-a-source-cursor-below-the-triage-ro.md`: "The health document and report lines keep their
  existing forms." That was so under its build. On a root with projects both gain members with this one.
- `606-one-intake-path-a-project-behind-the-gate-and-the-path-alone.md`: "The health document's `sources` still lists
  `triage` and `intake` alone; a member for the projects is the next milestone's." The first half holds, and the member
  stands from this change on.
- The same file: "The document has no row for a project's source, so a failed append under one shows in that project's
  `spool` line of the operator's `status`." It shows there and in the project's entry.

## The landed test line that changes

`the_most_that_the_three_reads_give_stands_inside_the_file_s_bound_and_reads_back`, a case of file 551 in
`crates/tod/src/triage/inputs.rs`: its greatest inputs gain a table of 8 names of 201 bytes. The type forces the change,
and the case keeps its assertions.

## Stored forms

No record body changes and no form level rises. Reader and writer land together, since a root with no project stores and
serves the landed bytes and no build from before ticket 605 serves a root that holds a project. The way back from a gain
is the copy of the stores of file 605 (SL10).

The builds of tickets 605 and 606 do serve such a root. They write neither member of a judgment and no `projects`, and a
resend keeps what they wrote. So no served root sets `TOD_PROJECTS` under a build ahead of this one.

## Limits

- **SL3.** A finding holds no project. One finding has one `report` operation across both projects, and the later bundle
  ends as a `repeat` with no session. So the two measures across projects count such repeats and no change of code. Where
  two projects' tasks judge one finding at once, one `new` line stands, and its `home` is the project of the task whose
  request the ledger stored.
- A line composed ahead of a gain, the line of a task that `triage` bound ahead of one, and a line that a build of ticket
  605 or 606 composed hold neither member. A reader counts each as naming no project.

## The ruling

As built: the form in this pull request goes to the decision panel at the draft. It holds the judgment's two members with
the payload's rule, the fourth part of the inputs file, the assertion's new term with the bound kept at 164,368 bytes, the
health member, and the changed case above. Its ruling is open. The pull request stays a draft until this file holds the
ruling with its date.
