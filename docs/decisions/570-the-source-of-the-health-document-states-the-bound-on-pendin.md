# The source of the health document states the bound on pending work and the pass's verdict on it
Area: Service

The one object of `sources` in the answer of `GET /v1/health` gains two members, last in the object and behind
`unread`:

- `pending_after_ms`: the `pending_after_ms` of the source cursor of `intake`, as the pass read it. This is the bound
  past which the kernel calls a pending event old work.
- `old_work`: `true` where the pass read an oldest pending event and `at_ms` less that event's time is more than
  `pending_after_ms`; `false` where that age is at or under the bound, and where the pass read the store's clock, the
  cursor with its scope and `intake_health` and nothing is pending.

The document stays at `v` 1. The top level keeps its fifteen members and the gate its two, and no landed member moves
or changes its value. The entry `219-the-four-endpoints-what-each-answer-promises-and-the-sender.md` lets the service
add a member under `v` 1, and a reader ignores a member it does not know.

The reason: the document showed the age of the oldest pending event and no bound for it, so a service whose loop fell
behind answered `healthy` with nothing that called its work old. One was read with 19,277 events pending, the oldest
333 seconds old.

## The verdict is the pass's own

`Stepper::figures` compares `oldest_pending_age_ms` with the bound by the rule that the kernel's `conditions` holds for
old work: more than the bound, and an age equal to it is not old. It reads no stored alert. The loop calls
`raise_alerts` once in 30,000 ms of store time and drops its answer, so the onset that the cursor stores in
`pending_alert_at` can lag a pass, outlive the old work or be absent.

The pass takes the bound from the cursor that it already reads for the pause of the source's scope. It makes no further
read, and the handler reads no store, as before.

A pause is not exempt. Under a pause of the store and under a pause of the source's scope the verdict follows the same
rule, beside `paused` and the state `paused`.

## Nulls

- `pending_after_ms` is null where the read of the cursor and its scope fails. `state` reads `unreadable` beside it, as
  before.
- `old_work` is null where that read, the read of the store's clock or `intake_health` fails.

Each null stands as a member. A null `old_work` says that the pass has no verdict, and a reader does not take it for
`false`.

A failed read of the store's own pause leaves both members as the other reads give them. The ticket's list of the reads
that make a null does not name that read. This is a reading of the builder that the campaign's lead took.

## What stays

`status`, `reason` and every landed sentence on `healthy` stay: the word does not fall past the bound. A word that fell
would tie a deployment's one read of it to a backlog at one instant, on a figure that sound work has passed. The health
file keeps its eight members and its bytes. The five words of `state`, `raise_alerts` with its notes and the lines of
`tod status` stay as they are.

The end of the spool's range is not covered. A refused post makes no event, so no age tells it. A delivery that the
spool holds unread has no age either, so `old_work` can read `false` while `unread` grows. The reader's rule of
`417-the-health-document-counts-the-spool-s-unread-deliveries.md` stands.

## Two limits

1. The bound of a new cursor is 60,000 ms. It is a working figure that rests on no measurement
   (`70-the-old-work-threshold-of-60-000-ms-is-a-working-assumption.md`), and the member shows it. No gate and no
   program of a deployment reads `old_work` as a health verdict until a deployment's reading replaces that figure.
2. The verdict is the pass's own and not the stored alert's: at one instant the onset in the cursor and the old-work
   note can say otherwise than `old_work`.

A document without the two members comes from an earlier build, and a null comes from a pass that could not read. A
reader of an earlier build keeps judging the age against a figure of its own, and so does a deployment's alarm for as
long as the first limit holds.

## The sentences this entry extends or narrows

Each quoted text keeps its bytes where it stands.

- `219-the-health-document-is-built-by-the-loop-from-its-last-pass.md`: the list of the members of `sources`, "one
  object for the source `intake`, with `source`; `state`, a word of the kernel's status line (`quiet`, `busy`, `stale`,
  `unreadable`, `paused`) from `Kernel::intake_health` and the pause of the source's chain, the store's pause or the
  pause of the scope that the intake cursor names, by `SourceState::of`, as the status line judges it; `accepted`, the
  appends that the spool took for the source, repeats included, read as the source's last position less the spool's base
  on the loop's handle, which holds across a kill of the process and a start on the same root, as the endpoint cases
  read it; `pending`, the source's events that the store holds `Pending`; and `oldest_pending_age_ms`, `at_ms` less the
  store's time of the oldest pending event, or null where none is pending." The entry of #370 added
  "`append_failure_kind` and `append_failure_age_ms`, null where none, in the document's source object", and the entry
  of #417 added "`unread`, behind the two members that the entry of #370 added". The list now gains
  `pending_after_ms` and `old_work`, behind `unread`.
- The same file: "A figure whose read fails at a pass reads null in that document, and `state` then reads
  `unreadable`" holds for both members, for the reads of the store's clock, the cursor with its scope, and
  `intake_health`. "An empty source's null `oldest_pending_age_ms` is no failed read" stands, and `old_work` reads
  `false` beside that null where the pass also read the cursor with its scope.
- `417-the-health-document-counts-the-spool-s-unread-deliveries.md`: "The member stands last in the source, behind
  `append_failure_age_ms`" is narrowed: `unread` keeps its place and the two members stand behind it.
- `223-every-start-calls-the-connections-writer-outside-the-build-o.md`: "so a deployment's alarm reads the age" stands.
  The bound of 120 s that it names is that alarm's own and not `pending_after_ms`.
- `539-the-reports-read-adds-each-line-s-time-and-its-task-s-cost.md`: "The health document gains no member." is a
  sentence on that change, and this entry names it so that it is not read as a rule.

## The cases

Four cases in `figures_of_a_pass` of `crates/tod/tests/endpoints.rs` hold the rules above, over the stepper and a store
whose clock the case moves, with a stored bound of 20,000 ms:

- `the_source_shows_the_cursors_bound_and_reads_old_work_1_ms_past_it`: the stored bound, the comparison at the bound and
  1 ms past it, and no stored onset.
- `an_empty_source_reads_no_old_work_beside_a_stored_onset_with_no_further_store_call`: `false` where nothing is pending,
  also beside a stored onset, in nine store calls a pass, as before this change; and null there behind a failed read of
  the clock or of the cursor's scope.
- `old_work_reads_true_under_each_pause_and_the_loop_leaves_the_health_file`: both pauses, and the file's bytes behind a
  pass of the loop.
- `a_failed_read_of_the_clock_the_summary_or_the_cursors_root_reads_null_old_work`: the nulls beside a pending event, and
  the same nine store calls where no read fails.

Each also reads `status` and `reason` as the last write of the health file left them.

## The landed lines of the cases that change

- The list of the source's members in `ep_11_health_is_the_last_pass` gains the two names.
- `the_handler_answers_the_slots_document_with_no_store_call` also compares the bytes of the source and of the gate, so
  the order of their members is pinned.
- The literal of the pass's figures gains the two fields in four cases: `a_shown_document_answers_200_with_its_bytes`,
  `the_handler_answers_the_slots_document_with_no_store_call`,
  `the_document_holds_the_hosts_clock_and_the_span_of_a_store_ahead` and
  `a_progress_line_is_written_for_a_higher_tenth_alone_and_only_under_starting`.
