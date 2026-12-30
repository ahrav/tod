# Seven measure cases read a stopped root by reads alone and print the judge's line
Area: Measures

Ticket 658, an addition to the service of issue #209. The campaign's contract opens a later package on an entry measure. For
each of seven names its judge runs `cargo test -p tod -- measure::<name> --nocapture --exact`, takes each line that is
`tod-measure ` and one JSON object, keeps the objects whose `measure` is the name, and reads `value` and no other member. A
name with no such line has no value.

The target `measures` of the package `tod` holds one case for each name. A case reads the root that `TOD_MEASURE_ROOT`
names, an absolute path of a data directory, and prints one line. It writes nothing. The judge's value comes from a copy of
a deployed root, taken with the service stopped. The seven commands run one behind another, since each holds the root's lock
alone. A root that a test made moves no measure.

## The variable, the line and the refusals

With the variable unset a case returns at once and passes. It makes no root and prints no line that holds `tod-measure`, so
the judge reads no value.

With the variable set a case prints a newline on standard output and then one line on standard error, with `<n>` a whole
number:

    tod-measure {"measure": "<name>", "value": <n>}

One name has a third member, last, which the judge leaves unread:

    tod-measure {"measure": "relationship_rediscoveries", "value": 0, "absent": "claim"}

A root that is refused fails the case. The panic's message is one line, and no `tod-measure` line stands on either stream.

| Root | Message |
|---|---|
| another process holds its lock | `tod check: the root is not stopped: another process holds its lease` |
| the mark of a restore stands, or the root no longer names the locked directory | `tod check: the stores did not open` |
| the lock fails, or the build's `READ_FLAGS` is 0 | `tod check: the stores did not open: the root: <kind>` |
| no record store | `the root did not read: no record store` |
| a walk that is not judged | `the root did not read: ` and the reason that `tod check` gives |
| a walk that finds a fault | `the root did not read: a fault of the walk: tree=<tree> page=<n>` |
| a row whose kind or body does not decode | `the root did not read: an undecoded row` |
| a whole line of the sink outside its form | `the root did not read: line <n> of the sink stands outside its form` |
| a failed read | `the root did not read: a read failed: <kind>`, with `the sink: ` ahead of the reason for the sink |
| a stored claim, for `relationship_rediscoveries` alone | `the root did not read: a stored claim` |

## What a case reads

A case takes the root's lock by the steps of `tod check` (file
`610-the-word-check-judges-a-stopped-root-s-record-store-and-writ.md`, steps 1 to 3) and holds it until its last read. Those
steps stand in the binary, so `crates/tod/tests/measures/reader.rs` holds a copy of them over the same library functions.
Beneath the lock's descriptor it reads:

- the record store's main file and log, opened for reading with `READ_FLAGS`, by one walk of `read_trees`. Each row's body is
  decoded under its kind. A commit that stands in the log alone is read;
- the sink's bytes. A whole line has to have the form that `FileDestination` writes: a key of 32 bytes, a payload whose hash is
  the line's own, and the line's ordinal as its receipt. A part line at the end is left out;
- by metadata, the lengths of the record store's main file and log, and of each compartment's.

It opens no store and no engine connection and makes no file. A link at `records`, at `blobs` or at one of the files
that it reads is a failed read, and so is an entry of another kind than the name asks. Each case makes all of these
reads, so a root that does not read refuses all seven alike.

## The values

*The end* is the greatest `created_at` of a stored event. *The window* is the 86,400,000 ms ahead of the end, with both
bounds inside. A task's *arrival* is the least `created_at` of the events whose `task` names it. Its *first run* is the least
`created_at` of the trace entries of kind `checkpoint` whose `task` names it. No value reads the wall's clock.

| Name | Rows | Value |
|---|---|---|
| `projects_onboarded` | source cursors, scopes | the count of cursors whose scope row names, as its parent, the scope of the cursor of the source `triage`; 0 with no such cursor |
| `projects_spanned` | the sink's whole lines | the greatest count of distinct names over `home` and `cited` of one judgment; 0 with none |
| `cross_project_changes` | the sink's whole lines | the count of judgments with two or more such names |
| `relationship_rediscoveries` | claims | 0 with the member `absent` |
| `contention_delay_s` | events, trace entries, tasks | over the tasks whose arrival stands in the window, the wait at rank `ceil(0.95 n)` in ascending order, in whole seconds rounded down; 0 with no task |
| `runs_over_host` | events, trace entries, tasks | the time inside the window in which two or more tasks are late together, whenever they arrived, in whole seconds rounded down |
| `hot_bytes_over_limit` | none; lengths of files | the count of stores above their limit |

**The wait.** A task's wait runs from its arrival to its first run. A task with no first run waits to the end where its row
stands `Pending` under the initial fencing token. Any other task with none is left out: a claim whose wake failed ahead of the
entry, and a task that was cancelled ahead of a run.

**The first run stands in the place of a claim's time,** which no stored row holds. The wake behind each grant stores the
run's checkpoint entry ahead of the submit. So a wait reads a little above the true wait to the claim, and it ends at a first
wake whose submit was refused.

**A pause and a stop count as waits.** No stored row times either, so a wait that spans one holds it whole. A task that was
bound ahead of a pause and not yet claimed waits through it, up to the last stored event, also where the pause still stands
at the stop. An event with no correlation that is taken in under a standing pause is bound to no task until the pause ends
(`Kernel::bind_plan`). It moves that end, and an event with no task gives no wait. A root whose only events came in under a
standing pause reads 0 for both values of the waits.

**A task is late** from 60,000 ms behind its arrival up to its first run. 60 s is the plan's contention figure. A second in
which three tasks are late counts once. An arrival within 60,000 ms of the largest time is late for no time.

**What an ordinary first burst reaches.** With one session at a time both values of the waits come to the contract's bounds,
60 and 1, with nothing wrong. By arithmetic: ten bundles that arrive together, with sessions of 60 s one behind another, give
waits of 0 to 540 s, so `contention_delay_s` reads 540. Two or more of them are late from second 60 to second 480, so
`runs_over_host` reads 420 once a later event has moved the end behind that span. Each value tells how long work stood and
nothing of the cause.

**A record kind that the root does not hold.** No code of the service writes a claim. A count of 0 would say that a reader
looked for repeated relationships and found none. So the line says 0 for the judge, whose bound of 2 stays unmet, and names the
kind that is absent. A root that holds a claim is refused, since this reading counts nothing on it: the package that writes
claims brings the count.

**A later package that stores change sets** may change `cross_project_changes` by a ruling of its own. Today the value is the
reading of ticket 607, a repeat whose report stands under another project.

**What the values leave out:** an event bound to no task; a delivery's time in the spool; a task's later waits
behind a park; the time behind the last stored event, for `runs_over_host` and, where a task has no first run, for
`contention_delay_s`, so ten bundles that arrive in one commit at a service that then claims none read 0; a part
line of the sink; a payload that is no JSON or holds neither member, which names no project; and allocated blocks,
since a copy keeps lengths alone. The root stores later times than its last event, a source's `checked_at` and a
checkpoint's own among them. Neither wait ends at one of them where a task has no first run, so a backlog that stands
behind the last arrival reads low.

## The two limits

A store is above its limit where the lengths of its main file and of its log sum to more than:

| Store | Limit in bytes | Allocated beside it |
|---|---|---|
| the record store | 58,277,888 | 58,281,984 |
| each compartment under `blobs` | 82,993,664 | 83,001,344 |

Both were read on 29 December 2026 at `ea7c52eec9b6` on XFS, in one run of `footprint::footprint` over the fixed mix's 100,000
events, inside the run in which `hot_bytes` counts the allocated bytes, 382,185,472. The first is the length of the record
store's main file. The second is the greatest of the four compartments' sums. No log stood beside a store at that run's end.

They are the largest stores on which the six bench measures were taken. A root past one of them stands outside what was
measured. That says nothing of a loss of speed at that size, and it can come from the log alone. A store's log keeps its
greatest length while the store is open, also where a full checkpoint has copied its frames into the main file, until a
truncating checkpoint or the last close. So a root behind a kill can read above a limit where the same rows behind a clean
stop do not.

The constants stand in `reader.rs`, and a change of the fixed mix or of a store's layout asks a new reading. An assertion
beside them stops the build of the target where the mix's count of events or the record store's layout is another one. It
reads no size of a payload, no other constant of the mix and no layout of a compartment, and it shows neither length.

## The cases

They stand in `crates/tod/tests/measures.rs` and in `values.rs` and `stopped.rs` of its directory. Each but the case of the
lock's steps starts a measure case as a child, with the variable naming a made root, stopped, or unset.

| Case | What it holds |
|---|---|
| `a_repeat_across_two_projects_reads_2_2_and_1_and_each_case_prints_its_line_on_standard_error` | 2, 2 and 1 from the health document and the sink's lines, and the same from three children, with the streams apart and joined |
| `the_delay_reads_the_window_s_tasks_from_the_first_event_to_the_first_run` | one task with three events, three runs and an entry of another kind, stored out of the order of their times; an arrival 1 ms ahead of the window with a later event inside, and one at the window's first bound; four tasks left out; an unclaimed task; nineteen counted tasks, where one left-out task that counts as a wait of 0 moves the value |
| `the_delay_of_twenty_tasks_is_the_wait_at_rank_19_in_whole_seconds` | the rank at eleven and at twenty tasks, and the rounding |
| `the_rank_counts_each_task_with_an_event_and_a_wait_though_it_be_of_no_time` | 19 at nineteen counted tasks, with a cancelled task and an event bound to no task beside them; 18 with a wait of no time, and the same with a task that no event names; 19 with a task that has an event and a first run and no row |
| `the_shared_time_counts_once_the_time_in_which_two_or_more_tasks_are_late` | one late task, a wait of 60 s, two and three late tasks, a second span; two events bound to no task beside them; two tasks from ahead of the window that never ran, and two whose first runs stand behind its end |
| `an_arrival_within_60_s_of_the_largest_time_is_late_for_no_time` | two unclaimed tasks 1 s ahead of the largest time |
| `two_tasks_late_one_behind_the_other_share_no_second` | 0 for two tasks, one late from the instant at which the other's first run stands |
| `each_judged_bundle_of_the_service_has_a_first_run_and_a_pause_stands_in_its_wait` | the entries that the service itself writes, for two judged bundles behind a pause of 90 s; 0 for both values while the pause stands, with two events 90 s ahead of the last and none bound |
| `a_task_bound_ahead_of_a_standing_pause_waits_through_it_to_the_last_event` | 90 and 30 for two tasks that wait under a pause, with a later event bound to no task |
| `a_root_with_no_project_reads_0_for_each_measure_and_names_the_absent_kind` | the seven lines of such a root, and a root with no `triage` cursor |
| `a_moved_scope_and_a_payload_that_names_no_project_leave_the_other_counts` | a project's scope under another parent and a scope below `triage` with no cursor; a payload that is no JSON, one with neither member, one with three names, and a part line |
| `a_judgment_whose_line_lacks_its_newline_alone_is_left_out` | 1 and 0 for the two values of the judgments, where the sink's last line lacks its newline and no other byte |
| `each_judgment_counts_whatever_stands_behind_it_and_with_no_home` | two judgments of one payload with three names in `cited` and no `home`, each counted, and a judgment of one name behind them |
| `each_cursor_whose_scope_stands_one_step_below_triage_is_a_project` | a cursor whose scope stands two steps below `triage` is left out; two cursors of one scope count as two |
| `a_store_counts_from_one_byte_past_its_limit_by_its_file_and_its_log` | each limit and one byte past it; the record store and two compartments above; a further file of `blobs` that is no compartment's |
| `an_index_file_adds_no_byte_and_a_compartment_counts_once_by_its_log_alone` | the record store and a compartment at their limits, each with an index file of 32,768 bytes beside it; a compartment whose log alone passes the limit |
| `a_case_with_the_variable_unset_passes_and_prints_no_line` | the seven names |
| `no_case_changes_a_byte_beneath_the_root_it_reads` | the names and bytes of every file ahead of the first child and behind each, on a store at rest with no log and on one whose log holds a commit; no index file made; that commit is read |
| `no_case_makes_and_removes_a_name_beneath_the_root_it_reads` | the inode, the length and the change time of the root and of each entry beneath it, ahead of the first child and behind each |
| `a_held_root_refuses_each_case_with_the_word_s_line` | the seven names, and `tod check` of the built binary |
| `a_case_holds_the_root_until_its_last_read` | the case of `hot_bytes_over_limit` under `PTRACE_TRACEME`, stepped by its system calls: once the root's lock is free, a line outside the sink's form and a compartment past its limit are laid, and the value stays 0; a further run is refused, and one with the sink's own lines back reads 1 |
| `a_root_under_the_mark_of_a_restore_refuses_each_case` | a mark beside the root, beside a link and beside a link's target, each with the root free and held; an absent root; the word's own line on each |
| `a_mark_or_another_root_laid_behind_the_lock_refuses_the_case` | the case of `projects_onboarded` on a link to the root, under the same tracer: at the first stop at which the lock is held, a mark laid beside the root, a mark laid beside the link, or another directory put in the root's place; each is refused |
| `the_reader_takes_the_lock_by_the_steps_of_the_word_in_their_order_by_the_sources` | six steps of the lock, each once and in one order, in the text of the reader and of `check` |
| `a_store_cut_short_and_a_sink_line_outside_its_form_refuse_each_case` | the seven names on both |
| `a_stored_claim_refuses_the_case_of_the_relationships_alone` | the refusal, and six lines |
| `a_root_that_does_not_read_is_refused_with_its_reason` | a body and a kind that do not decode, a fault, an absent main file, alone and beside a link at the log's name, nine lines outside the sink's form beside one of the form, an absent sink and a directory at its name, an absent `blobs` and `records`, a link and a file at each of them, and a link at the log and at a compartment |

## The sentences of landed entries that this change ends

Each stands whole in its own file, which keeps its bytes. What holds now stands behind it.

`607-each-judgment-names-its-task-s-project-and-the-projects-whos.md`:

- "Three tests of a default build read the campaign's three project measures from those members, over a root that each test
  makes." Those three and four more read a root that `TOD_MEASURE_ROOT` names.
- "The target `measures` of the package `tod` stands in a default build and holds `measure::projects_onboarded`,
  `measure::projects_spanned` and `measure::cross_project_changes`." It holds four more names.
- "Each makes a root through one function and prints one line on standard error,
  `tod-measure {"measure":"<name>","value":<n>,"made":true}`:" Each makes no root and prints the line above, with no member
  `made`.
- The row "| `projects_onboarded` | the count of entries of the document's `projects` |". The count comes from the stored
  cursors and scopes.
- "They read the document that the health module builds, through `serve::run::Board`, and the lines of the sink's file." The
  three cases read stored rows and the sink's bytes. The asserting case reads the document and the lines.
- "One further case asserts 2, 2 and 1 through the same function, starts each measure case by its name and reads its output
  with the two streams separate and joined." It asserts them through a function of its own and hands each child its root.
- "So each case of the target that gains a project, the three measure cases among them, needs `CARGO_TARGET_TMPDIR` on XFS."
  The measure cases gain none and need no file system.
- "On another file system `cargo test -p tod -- measure::<name> --nocapture --exact` fails at the gain and prints no line."
  It passes with the variable unset, and with a root it prints the line on any file system.
- "The case writes a newline to standard output and flushes it before writing the measure record to standard error." and
  "Standard error contains exactly one line, and a reader that joins both streams sees the record at a line's start." Both
  hold where the variable names a root that reads. With the variable unset the case writes to neither stream. On a refused
  root it panics ahead of both writes, so standard error holds the panic's lines and no measure record.
- "Every reading of these tests is of a load that a test made, and each line says so." A line holds no such mark. A test's own
  root moves no measure, and the judge names a copy of a deployed one.

`610-the-word-check-judges-a-stopped-root-s-record-store-and-writ.md`:

- "The word is the one caller of `read_trees`." It is the one caller in the crates' sources. The measure cases are test code
  and call it too.
- "This is that word, and it is the one caller." The same holds.

`620-the-word-check-reads-across-a-stopped-root-s-stores-and-its.md`:

- "The change adds one parameter to `read_trees`, whose one caller is the word." The same holds.

## The landed test lines that change

- The three cases of ticket 607 in the module `measure` return at once with the variable unset. With it set they read the
  named root and print the line with no member `made`. Four cases stand beside them.
- `a_repeat_across_two_projects_reads_2_2_and_1_and_each_case_prints_its_line_on_standard_error` hands each child its made
  root and expects the new line. It keeps its reading of 2, 2 and 1.
- `one_default_build_target_holds_the_case_of_each_measure_of_the_projects` in `crates/tod/tests/features.rs` lists seven
  names and counts 7 cases, from three and 3. Its check of one default target stays.

## Limits

- A case holds every decoded row and the sink's bytes in memory, and nothing bounds its time.
- Behind the lock it leaves out four steps of `tod check`: the list of a start's main files, the first look at the listed
  pairs, the four reads of a pair and the refusal of a rollback journal. A root that the word refuses by one of them can
  give a value here, where the files that the case reads pass its own checks. Such are a root that its group or others can
  write to, one whose `spool` is no directory, and one with a link at an index file.
- It compares no file with an earlier look at it. The lock keeps a start and each word off, and no other program.
- It reads nothing across the stores and the sink. `tod check` does, so a copy is read by that word first.
- A copy that an operator took under a running service can read and give a value.
- The host needs procfs, as `tod check` does.
- No case sees an engine connection that opens the record store as immutable and drops its errors. It changes no byte and no
  value.
- Two cases hold the looks behind the lock, one by the order of the sources and one by behavior. A mark laid behind the last of
  those looks is not seen.

## The ruling

The decision panel ruled on 29 December 2026, on the form as built at `19a8c7d96c6b`: the seven values are admitted as built.
The points of the ruling stand in the order of the pull request's description:

1. A record kind that the root does not hold reads 0 with the member `absent`. A root that holds a claim is refused.
2. The first run stands in the place of a claim's time.
3. A pause and a stop count as waits. A task that was bound ahead of a pause and not yet claimed waits through it, up to the
   last stored event, also where the pause still stands at the stop. An event with no correlation that is taken in under a
   standing pause has no task and gives no wait.
4. An ordinary first burst reaches the bounds of both values of the waits with nothing wrong.
5. An unclaimed task waits to the last stored event, and no value reads the time of the stop.
6. The two limits are the lengths under "The two limits". The other form was 409,600,000 bytes, the budget of the bench measure
   `hot_bytes` for both stores together. The fixed mix fills 382,185,472 of it, and no reading of a store stands behind it.
7. The printed line, the refusals and the changed landed lines stand as this file has them.

The panel read point 3 in words that left out the task bound ahead of a standing pause. The words were corrected behind the
ruling, and the reading of a pause is the one that the panel admitted.

**A grade decides nothing by itself.** A grade of an entry measure opens no package and passes no milestone by itself, since a
ruling of the panel stands behind each.

**A day of few tasks gives its longest wait.** With fewer than twenty counted tasks in the window, the rank `ceil(0.95 n)` is
`n`, so `contention_delay_s` is the longest wait of them. The printed line does not say so. A member with the count of those
tasks would take the reader, its mount and the module `measure` past their bound of 320 lines of code.
