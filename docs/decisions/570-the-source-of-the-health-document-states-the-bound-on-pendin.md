# The source of the health document states the bound on pending work and the pass's verdict on it
Area: Service

The one object of `sources` in the answer of `GET /v1/health` gains two members, last in the object and behind
`unread`:

- `pending_after_ms`: the `pending_after_ms` of the source cursor of `intake`, as the pass read it. This is the bound
  past which the kernel calls a pending event old work. It is a JSON number over the whole range of an unsigned 64-bit
  integer, and a reader of 64-bit floats can round one above 2^53 - 1.
- `old_work`: `true` where the pass read an oldest pending event and `at_ms` less that event's time is more than
  `pending_after_ms`; `false` where that age is at or under the bound, and where nothing is pending, the pass read the
  store's clock and `intake_health`, and the cursor with its scope read as a root scope. The service compares in 64
  bits, whatever number type its reader holds.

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

The verdict counts the store's time and is as old as the document that holds it:

- While the store's clock stands still ahead of the host, each event's age stays the same. The verdict can still
  change between passes: handling the last old event clears `old_work`, and changing the cursor's bound can change
  the verdict for the same pending event.
- The handler answers the last posted document, so the last verdict stands for as long as a pass does not end, and a
  pass's own time has no bound.

The reader's rules of `368-the-host-s-clock-the-service-line-and-the-count-of-passes.md` hold for `old_work` as they
hold for the ages: `store_ahead_ms` for a store ahead of the host, and `passes` across two reads of one process that lie
further apart than the idle period. A `store_ahead_ms` of 0 does not show that the store's time moves: behind a
backward step of the system's clock under a live process it reads 0 while `host_ms` and `at_ms` stand still and `passes`
rises.

## Nulls

- `pending_after_ms` is null where the cursor of `intake` or its scope does not read as a root scope: a read that fails,
  an absent row, a row of another kind, or a scope that `setup::intake_root` does not take, such as one with a parent.
  `state` reads `unreadable` beside it, as before.
- `old_work` is null there, and where the read of the store's clock or `intake_health` fails.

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

A document without the two members comes from an earlier build, and a null comes from a pass that lacked what the member
needs. A reader of an earlier build keeps judging the age against a figure of its own, and so does a deployment's alarm
for as long as the first limit holds.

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
  `unreadable`" holds for each member for its own reads: for `pending_after_ms` the cursor with its scope, and for
  `old_work` that pair, the store's clock and `intake_health`. Both also read null beside `unreadable` where that pair
  reads and is no root scope. "An empty source's null `oldest_pending_age_ms` is no failed read" stands, and `old_work`
  reads `false` beside that null where the pass also read the store's clock and the pair is a root scope.
- `417-the-health-document-counts-the-spool-s-unread-deliveries.md`: "The member stands last in the source, behind
  `append_failure_age_ms`" is narrowed: `unread` keeps its place and the two members stand behind it.
- `223-every-start-calls-the-connections-writer-outside-the-build-o.md`: "so a deployment's alarm reads the age" stands.
  The bound of 120 s that it names is not `pending_after_ms`. The repository records a bound of that figure as the one
  that #209 sets for a host on `oldest_pending_age` under the load `burst` (`220-what-each-load-s-figures-claim.md`),
  which is a criterion of that load and no threshold of an alarm.
- `539-the-reports-read-adds-each-line-s-time-and-its-task-s-cost.md`: "The health document gains no member." is a
  sentence on that change, and this entry names it so that it is not read as a rule.

## The cases

Five cases in `figures_of_a_pass` of `crates/tod/tests/endpoints.rs` hold the rules above, over the stepper and a store
whose clock the case moves, with a stored bound of 20,000 ms:

- `the_source_shows_the_cursors_bound_and_reads_old_work_1_ms_past_it`: the stored bound, the comparison at the bound, also
  beside a stored onset, and 1 ms past it with no stored onset. At both ages the kernel's own `Kernel::status` holds an
  old-work alert exactly where `old_work` reads `true`.
- `an_empty_source_reads_no_old_work_beside_a_stored_onset_with_no_further_store_call`: `false` where nothing is pending,
  also beside a stored onset, under a pause of the source's scope and in the state `stale`, in nine store calls a pass, as
  before this change; and null there behind a failed read of the clock or of the cursor's scope.
- `old_work_reads_true_under_each_pause_and_the_loop_leaves_the_health_file`: both pauses at the bound and past it, and the
  loop's own document and the file's bytes past the bound under each pause and under none.
- `old_work_reads_true_beside_a_stale_source_a_stored_failure_and_a_refused_append`: both members in the states `stale` and
  `unreadable` where no read of the pass failed.
- `a_failed_read_of_the_clock_the_summary_or_the_cursors_root_reads_null_old_work`: the nulls beside a pending event and a
  stored onset, the values that stand behind a failed read of the store's pause or of the spool, a bound that changes
  between two passes, and the same nine store calls where no read fails.

Each also reads `status` and `reason` as the last write of the health file left them.

## The landed lines of the cases that change

- The list of the source's members in `ep_11_health_is_the_last_pass` gains the two names.
- `the_handler_answers_the_slots_document_with_no_store_call` also compares the bytes of the source and of the gate, so
  the order of their members is pinned.
- The literal of the pass's figures gains the two fields in four cases: `a_shown_document_answers_200_with_its_bytes`,
  `the_handler_answers_the_slots_document_with_no_store_call`,
  `the_document_holds_the_hosts_clock_and_the_span_of_a_store_ahead` and
  `a_progress_line_is_written_for_a_higher_tenth_alone_and_only_under_starting`.
