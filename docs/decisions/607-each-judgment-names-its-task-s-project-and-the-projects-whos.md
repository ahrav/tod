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
name. `triage::projects::scopes` reads them at each launch, below `triage::session::launch`, whose signature stays. It
reads one page of the source index and one Scope row for each cursor beside `intake` and `triage`. A root with no project
costs the page alone. The module stands behind no feature, so a build with no service reads the table too. It also holds
the two bounds, 8 projects and 201 bytes of a name, which `serve::projects` and the inputs file take from it.

- A failed read, a Scope row that is absent, a project with no one name, and a scope id or a name that stands twice each
  fail the snapshot, so no session starts. A table that lacked the project would leave the two members out of a judgment
  for good. A failed read keeps the store's own error. For a row at fault the error holds the scope's id.
- A further cursor's scope is a project's only where its parent is the scope that the cursor of `triage` names. A cursor
  whose scope has no parent is passed over where its label does not open with `p-`, which each project's label does. Each
  other parent fails the snapshot: a project's scope with none, and a scope below any other one. So do a ninth project
  and a full page of 11 cursors, which can end ahead of a project. A full page is refused before a Scope row is read.
- Two rows are passed over and not refused, since landed cases launch over them. The fixture of the target
  `acceptance_p7` registers a source, `held`, over a scope with no parent. A unit case of the snapshot answers each index
  with an event, so a row that is no cursor is passed over too. A start refuses a root that holds either.
- The rule holds for every launch, also for one whose course would only send a stored judgment again. That judgment stays
  `Intended`, and the first launch behind the row's repair sends it. A launch that ends at the table spends a grant and
  commits no step, so a task at 8 such grants rests by file
  `337-claim-grants-a-task-at-the-restart-bound-behind-a-rest.md`. Neither the repair nor a restart of the service clears
  that count, so the launch behind the repair can wait for the end of the lease and of that rest.
- `serve::projects::listed`, which ticket 605 added, is not used here. It reads the triage root by two further reads. It
  also takes a Scope row that did not read for one that is no project's, and the launch must tell the two apart. The two
  do not agree on every row: `scopes` takes the triage scope's id from its page and does not judge that scope, passes
  over the two rows above, and checks each project's parent, name, source label and compartment. The cursor and scope
  must both belong to the task's compartment, and the cursor's label must match the label derived from the name. The
  launch refuses a repeated scope or name. A start also checks the budget, authority and goal version that a gain writes.
- `Snapshot::read` refuses the whole table as `InvalidData` where `triage::projects::tabled` does not hold: at most 8
  pairs, each name in the form that the launch asks of it, and each scope id and each name once, compared byte for byte.
  It drops no pair, since a missing pair would leave the two members out of a judgment for good. An empty table reads.
  The check is structural. It does not show that a name belongs to the scope beside it or to a stored project.
- An `Inputs` alone converts to a `Snapshot` with an empty table, and its course writes the landed bytes. The peer builds
  its course from `Snapshot::read`.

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
and its two commas are 6 more, and the charge counts one comma past the last number. The specification has the bound grow
by the table's greatest length (SD10). The landed bound already holds the sum, so it stays, and the assertion beside it
takes the table's term. The charge is an upper bound: a name in its form takes one byte for each of its bytes, so the
table that `Snapshot::read` admits is at most 2,177 bytes long.

## The health document's member `projects`

On a root that holds projects the document gains a sixteenth member, last, behind `gate`. It holds one entry for each
stored project, in ascending byte order of the names. An entry holds `name` and then the ten landed members of an entry
of `sources`, where `source` is the project's label.

- The list comes from the stored rows, by `serve::projects::roster`, and never from the configuration. It is the start's
  own rule: each further cursor's scope is a child of the triage root, each project holds what a gain writes, no two
  scopes carry one name, and the root holds at most 8. A start whose `TOD_PROJECTS` names a project reads the stored
  projects once for the list, ahead of the first document. Behind the gain it takes the list from the roster that
  `serve::projects::gain_roster_locked` returns: each stored pair that `compared` accepted and each pair that the one
  commit put, in ascending byte order of the names. An exact match returns the roster with no commit, and an error
  returns none. No pass reads the list. The gain alone adds a project's two rows. No code of the binary takes them out or
  changes the name, the label or the parent that the list rests on. So the equality of the stored and the configured
  projects rests on the data directory's lease, which the service holds, and on the checks of `compared`. The kernel does
  move a project's cursor, and each document reads the figures anew. A row that a program outside the binary writes
  meanwhile shows at the next start.
- A start that names no project reads no list. The check of the wiring stands in its place: on a configured service
  `serve::projects::compared` refuses a stored project that `TOD_PROJECTS` lacks, and with no agent the check of the
  stored cap refuses a root that holds the `triage` pair.
- `Stepper` holds the list and starts with an empty one. A caller that builds a `Board` ahead of
  `Stepper::list_projects` gets a document with no `projects`, whatever the root holds.
- The first document of a start that gains a project lists what the root held ahead of the gain. The document behind the
  settled write lists the gained projects too.
- The member is absent on a root with no project. It is never `null` or empty.
- The document's list is the start's. Where the stored projects do not read ahead of the first document, the start ends as
  a failed read of the stores ends it, so no loop runs over a root whose projects do not read. No read of a store and no
  refusal of the list stands between the gain's commit and the settled write. A failure of that write itself can still
  leave the whole gain committed, as file 605 has it. When a start gains a project, intake stays closed until the settled
  document with the gained roster is visible. A health request can read the first document while intake still answers 503.
- `tod status` and `replace-spool` keep `serve::projects::project_sources`, which ticket 606 added. `tod status` reads a
  root that may have changed behind every start and shows what it finds. The function gives no list where two scopes carry
  one name. Ahead of it both words run `wire::judged`, which refuses a cursor whose label is not its scope's name, and so
  a second cursor of one scope. So neither word prints two labels under one name.
- The read of a source's figures takes a project's scope only where its parent is the triage root, and a scope of `triage`
  or `intake` only where it has none. Any other scope reads `unreadable`. Where the triage root does not read, each
  project's entry reads `unreadable` with a null bound, whatever the project's own row holds. A `quiet` or `busy` entry
  reads `paused` where the store, the triage root or the project's own scope is paused.
- A root with no project pays no read for the member at a pass. On a root with projects the first document and each post
  look the triage root up once and read each project's figures as they do those of an entry of `sources`. So the spool
  statements that file 417 counts for one call of `figures` are paid again for each project, and the nine store calls a
  pass of file 570 are those of `Stepper::figures` alone. These are counts of the code. No time was measured.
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
and reads its output with the two streams separate and joined.

- **The line's place.** With one test thread the harness writes the case's name to standard output with no line end.
  The case writes a newline to standard output and flushes it before writing the measure record to standard error.
  Standard error contains exactly one line, and a reader that joins both streams sees the record at a line's start.
- **The wiring (OQ-S9).** The first choice of the specification holds, and no fallback was taken: a scripted runner drives
  the landed course over the on-disk stores in a default build. The runner is that of `crates/tod/tests/p7/peer.rs`,
  mounted by its path.
- **The planted pair.** No start of a default build registers the `triage` pair. The target plants it by one commit in the
  form that a configured set-up writes, and then calls the gain of file 605.
- **The host.** That gain judges the data directory by the host's own reads. So each case of the target that gains a
  project, the three measure cases among them, needs `CARGO_TARGET_TMPDIR` on XFS. On another file system
  `cargo test -p tod -- measure::<name> --nocapture --exact` fails at the gain and prints no line.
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
- `219-the-health-document-is-built-by-the-loop-from-its-last-pass.md`, the list under "Its members": on a root with
  projects it gains `projects`, last, behind `gate`.
- The same file: "Only the health module builds a document's bytes, from the health file's last successful write and the
  pass's figures." The module also takes the start's list of the stored projects. That list holds names and labels alone.
  The figures of each entry are those of the pass that builds the document.
- The same file, the clause of that list on `state`: "`state`, a word of the kernel's status line (`quiet`, `busy`,
  `stale`, `unreadable`, `paused`) from `Kernel::intake_health` and the pause of the source's chain, the store's pause or
  the pause of the scope that the intake cursor names, by `SourceState::of`, as the status line judges it". It holds for
  an entry of `sources`. The chain of a project's entry holds the pause of the triage root too.
- The same file: "A start whose store rows the step reads as unreadable still answers every member from the first
  connection on." It holds, for `projects` too: a start that names a project, and whose stored projects do not read ahead
  of the first document, ends there, and no connection is served.
- `570-the-source-of-the-health-document-states-the-bound-on-pendin.md`: "`pending_after_ms` is null where the cursor of
  `intake` or its scope does not read as a root scope: a read that fails, an absent row, a row of another kind, or a scope
  that `setup::intake_root` does not take, such as one with a parent." It holds for `intake` and `triage`. A project's
  entry is read through a scope whose parent is the triage root, and there the bound is null where that scope or the
  triage root does not read.
- The file of ticket 570 above: "`old_work`: `true` where the pass read an oldest pending event and `at_ms` less that
  event's time is more than `pending_after_ms`; `false` where that age is at or under the bound, and where nothing is
  pending, the pass read the store's clock and `intake_health`, and the cursor with its scope read as a root scope." It
  holds for `intake` and `triage`. A project's entry asks that its scope read as one below the triage root.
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
- `523-a-killed-run-is-finished-from-the-task-s-own-rows.md`: "A run that was killed at any commit is taken up by a fresh
  run from the wake context and from three host reads of the task's own records." and "It now makes the three reads and
  returns the words with a `Snapshot`." The launch makes a fourth read. A run that composes a judgment takes `home` and
  `cited` from it, and a judgment that is sent again keeps its stored bytes.
- The same file: "**`Snapshot` holds the three reads.**" It holds the table of the stored projects too, which is no row of
  the task's own.
- The same file: "`launch` in `crates/tod/src/triage/session.rs` returns it, and `Triage::new` takes a `Snapshot` or an
  `Inputs`, which stands for a task with neither a stored judgment nor a replay." An `Inputs` also stands for an empty
  table.
- The same file: "`snapshot` reads the task's row once and calls `arrived`, `intended` and `replayed`." It calls `scopes`
  too.
- `522-host-code-reads-the-task-s-one-delivery-and-a-session-is-han.md`, the ruling on OQ-B3: "A task's facts do not follow
  the rows it writes in this increment, and the three host reads are admitted under the shared check, the task's own
  compartment and the stated bounds." The ruling holds for the three reads.
- `551-a-triage-session-is-handed-the-prompt-and-three-typed-values.md` quotes four texts on those reads. Issue #517,
  TR14: "Host code fixes the three host reads from the task's own records and takes typed values from them." V9: "The
  three host reads are fixed by host code from the task's own records and give typed values to the course and the payload;
  a session is handed the prompt alone, and no row of another task reaches a session". B22: "Three host reads, fixed by
  host code from the task's own records, and a session that is handed the prompt alone." The companion of #517, section
  2.9, row 4: "The host reads are fixed by host code from the task's own records; no output of a session chooses one; each
  answers none for a row of another task or of another compartment; and a session is handed the prompt alone". Each holds
  for the three reads as file 551 left it.
- The fourth read stands beside those texts and under none of them. It lists source cursors and Scope rows of other scopes
  and reads no blob. A session is handed nothing of it, and its names reach the payload of a judgment that a run composes.
  It rests on SD10 of issue #603 and on the ruling below.
- `522-a-judgment-is-one-operation-of-two-kinds-with-one-payload-fo.md`: "The members stand in this order." The order
  holds, and the two members stand behind each verdict's last one.
- The same file: "`Judgment` in `crates/tod/src/triage/judgment.rs` is one enum of three variants with a derived
  `Serialize`, and `to_vec` writes it." It holds for a task of the triage root. For a project's task `to_vec` writes
  `Placed`, which holds that enum and the two members.
- `605-a-project-is-a-scope-and-a-source-cursor-below-the-triage-ro.md`: "The health document and report lines keep their
  existing forms." That was so under its build. On a root with projects both gain members with this one.
- The same file, the order of a start's refusals, row 6, "For a nonempty list, the gain checks the eight-entry bound and
  rejects duplicate names, then repeats the comparison in step 4.", and row 7, "The settled write of the health file,
  which no refusal of this ticket follows." Both hold. The one read of the list adds a refusal in row 5, behind the
  worker and ahead of the listener's workers. No refusal stands between rows 6 and 7.
- `606-one-intake-path-a-project-behind-the-gate-and-the-path-alone.md`: "The health document's `sources` still lists
  `triage` and `intake` alone; a member for the projects is the next milestone's." The first half holds, and the member
  stands from this change on.
- The same file: "The document has no row for a project's source, so a failed append under one shows in that project's
  `spool` line of the operator's `status`." It shows there and in the project's entry.
- The same file: "A bundle's place is read from two lines of `status`, which the label joins: `position` and `pending` in
  the line `source=<label>`, and `left` and `unread` in the line `spool source=<label> ... project=<name>`." It holds. The
  project's entry of the document holds `pending` and `unread` too, and `accepted`.
- The same file: "At the handover the launch reads the task's scope row once." That holds for its check. The table's read
  gets the Scope row of each stored project, and so that of a project's task a second time.

## The landed test line that changes

`the_most_that_the_three_reads_give_stands_inside_the_file_s_bound_and_reads_back`, a case that ticket 551 added in
`crates/tod/src/triage/inputs.rs`: its greatest inputs gain a table of 8 distinct pairs with names of 201 bytes. The type
forces the change, and the case keeps its assertions. It gains two assertions that the type does not force: each of the
eight names is `NAME_MAX` bytes long, and the file's length stands inside `SNAPSHOT_BYTES_MAX`, the charge of the table
above.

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
health member, and the changed case above.

Ruled on 29 December 2026. Two seats of the decision panel voted on the form at `fc1acb8369a1`. Both passed it as built,
at the lead's default on each of the named points: the judgment's two members with the payload's rule, the fourth part of
the inputs file, the assertion's new term with the bound kept, the health member, the changed case, the two changes of the
second review, and the words on a root where two scopes carry one name. A change of the form of the inputs file or of a
member's bytes behind that head returns to the panel.
