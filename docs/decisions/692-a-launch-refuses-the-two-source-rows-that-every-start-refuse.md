# A launch refuses the two source rows that every start refuses
Area: Triage

The launch of a triage session reads the table of stored projects by `scopes` of `crates/tod/src/triage/projects.rs`.
Until this entry that read passed over two kinds of row that every start of the service refuses, because two fixtures
launched over them. This entry has the read refuse both, and the two fixtures no longer hold such rows (#692). The reason:
a line that ships takes no fixture's part, and on these two rows a launch refuses what a start refuses.

It replaces one bullet and four more sentences of
`607-each-judgment-names-its-task-s-project-and-the-projects-whos.md`, which are quoted below. That file keeps its bytes.

## What the read refuses

- **A scope with no parent under a further label.** `intake` and `triage` are the two labels of a root scope. A cursor
  under any other label whose scope has no parent fails the read as every other scope outside the triage root does. The
  error is the landed one, of the kind `Unavailable`, and it names the scope's id and no stored byte.
- **A row of the source index that is no cursor.** It fails the read ahead of each read of a Scope row, with the kind
  `Unavailable` and the text `a row of the source index is no source cursor`. A full page of 11 rows is still refused
  first, with its landed text.

No road of the service writes either row. A damaged root can hold the first. Where that root's page of the source index was
short and the rest of the snapshot read, the launch passed over a cursor whose scope had no parent and whose label did not
open with `p-`, and it started a session with a table that lacked that row.

The SQLite store gives no page with the second row. Its `records_with` selects the rows of the cursor's kind and fails the
whole read on a selected row that does not decode and check as a cursor. A launch ended at that error before this entry,
and it still does. The new refusal is for each store that breaks the port's rule and answers the source index with
another record in a page that reads, as the double of the unit cases does.

Now no session starts over either row, by the rules that file 607 gives for each failure of the snapshot: the launch
spends a grant and commits no step, and the first launch behind the row's repair goes on.

`crates/tod/src/burst.rs`, `footprint.rs` and `recovery.rs` store cursors over parentless scopes or over scopes with no
row. Each does so in the directory of one run, and no service launches over that directory.

## The sentences this replaces

Each is quoted whole from file 607.

- Old: "A cursor whose scope has no parent is passed over where its label does not open with `p-`, which each project's
  label does." New: A cursor beside `intake` and `triage` whose scope has no parent fails the snapshot, whatever its label.
- Old: "Two rows are passed over and not refused, since landed cases launch over them. The fixture of the target
  `acceptance_p7` registers a source, `held`, over a scope with no parent. A unit case of the snapshot answers each index
  with an event, so a row that is no cursor is passed over too. A start refuses a root that holds either." New: Two rows
  that a start refuses fail the snapshot too: a cursor under a further label over a scope with no parent, and a row of
  the source index that is no cursor. The target `acceptance_p7` registers its held source as `intake`. The double of the
  snapshot's unit cases answers the source index from rows of its own, and each landed case gives it none.
- Old: "It also takes a Scope row that did not read for one that is no project's, and the launch must tell the two apart."
  New: For a cursor beside `intake` and `triage`, `serve::projects::listed` takes a Scope row that did not read for one
  that is no project's. The launch refuses each of these. A failed read of the Scope row keeps the store's own error. An
  absent row and a scope that is not below the triage root fail with one landed text, which names the scope's id.
- Old: "The two do not agree on every row: `scopes` takes the triage scope's id from its page and does not judge that
  scope, passes over the two rows above, and checks each project's parent, name, source label and compartment." New: The
  two do not agree on every row: `scopes` takes the triage scope's id from its page and does not judge that scope. It
  refuses the two rows above, as a start does, and checks each project's parent, name, source label and compartment.
- Old: "For a row at fault the error holds the scope's id." New: For a row at fault the error holds the scope's id, except
  for a row that is no cursor, where it holds a fixed text and no id.

## The judged files that change

| File | Change | Reason |
|---|---|---|
| `crates/tod/tests/p7/world.rs` | the held source is registered as `intake`, in the place of `held` | production gives the held source that name, and the launch now refuses `held` |
| `crates/tod/tests/support/triage_inputs_doubles.rs` | `Away` answers the source index from a field `sources`, and each other index as before | the double answered the source index with an event, which the launch now refuses |
| `crates/tod/tests/acceptance_p7.rs` | the run log of a quiet ends with two runs of its task; the two rows of a build that admits no replay also run through the rig's `replay`; one new case holds that the run log has the one run of a delivery's task, from its submit on | a needless run of another task, and a rig that refuses the case's input, passed |
| `crates/tod/tests/p7/cost.rs` | the writer of a measure's line checks its flush, and one case holds a flush that fails | a line that never left its buffer passed |
| `crates/tod/tests/acceptance_p8.rs` | the counting intake counts `last`; one new case holds that it counts each of two calls | a command that calls `last` passed |
| `crates/tod-kernel/tests/acceptance_p8_alerts.rs` | the notes behind the first episode are the first alone; one new case takes in six waiting deliveries by one call; another holds that the end of an old-work episode leaves each stored note at its version while a young event waits | an intake that stops at four deliveries a call passed, and no check read the stored notes between the end of the episode and the next backlog |
| `crates/tod-sim/tests/acceptance_p9_report.rs` | each threshold line, those with `threshold=not-met` among them, is compared with its line end in the report's bytes | `str::lines` drops a carriage return ahead of the line end |

No assertion of these files leaves, loosens or changes its expected value.

One unit case outside that list states the arm that leaves, so its assertions change. It is
`the_launch_s_table_ends_at_a_project_whose_parent_is_not_the_triage_root` in `crates/tod/src/serve/projects/tests.rs`:

| Old | New |
|---|---|
| with `held-20` over a root scope stored, the table reads whole | the table reads whole over `intake`, `triage` and two projects, and with `held-20` stored behind that the read fails and names its scope's id |
| a project below the scope of `held-20` fails the read | a project below the scope of `intake` fails the read |
| with the scope of `held-20` put back at the root, the table reads whole | the table reads whole over a second root that never held that row |

Its other assertions stand. The lead of the campaign ruled on 30 December 2026 that the case changes in this form.
