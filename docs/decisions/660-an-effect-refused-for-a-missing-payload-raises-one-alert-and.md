# An effect refused for a missing payload raises one alert and degrades the health document
Area: Service

A stored operation whose payload its compartment's file lacks cannot be sent: `dispatch` answers `PayloadMissing`. The
service claimed the operation's task at each lease's end, the run's effect was refused, and no line that an operator reads
named it. The restart bound's alert came at eight grants and named the bound. Now the first such refusal raises one alert of
a new kind. While the read below lists it, the answer of `GET /v1/health` reads `degraded`, and `tod status` prints one line
with the task and the way out. No stored operation changes, and the claim stays as landed.

*The document* is the answer of `GET /v1/health`. *The file* is `var/tod/health.json`. *The period* is `ALERTS_MS`, 30,000 ms
of store time.

This is the form as built. The decision panel ruled on 29 December 2026 that its four points are admitted as built: the kind
with its code and its text; the document's word with its reason, in the document alone; the line of `tod status`; that the claim
and the stored operation stay as landed.

## The kind

`AlertKind::OperationUnheld` has the code 6 and the text `tod alert v1: operation unheld`. `Alert::OperationUnheld { task,
onset, operation }` has the task's key as its subject and the operation's `created_at` as its onset. The digest of its id
takes the operation id's 32 bytes as the field behind the subject. It takes no time of a refusal and no grant, so one
operation has one id at every evaluation. For the task id of sixteen bytes `5a`, the operation id of thirty-two bytes `a5` and
the onset 1,700,000,060,000 ms, the id is `018bcfe65260c9b642de62dfa02a5722`.

The note is `Alert::note` as landed, in the operation's scope and compartment. No stored field holds a kind: the code stands
in the id's digest alone, and a note keeps its stored form and its level. An earlier build decodes such a note as any note.
It looks notes up at the ids of its own five kinds, so it lists nothing for this one and refuses nothing.

## Where it is raised

`dispatch` is the first to read the payload, at its mark. In the kernel's crate `effect_request` of the relay alone calls it,
and the service runs that caller. Behind the answer `PayloadMissing` the relay calls `Kernel::raise_unheld`. That function
looks for the note, puts the text into the compartment's blob store and commits the note alone under `Expect::Absent`, with no
fence and no check. Where the note stands it writes nothing. The relay drops its answer, so a failed put or commit changes
neither the run's answer nor its end, and the next refused dispatch raises the note. A failure that quarantines the store's
handle ends the loop as any store fault does, and the next refused dispatch then comes behind a restart.

Reasons:

- *The note is the record of the cause.* The run ends `PeerGone` where its peer leaves, as it does for a peer that went away
  for any other reason. The note tells the two apart for a reader of the record.
- *`EndCause` gains no value.* No end of a run is stored, and no landed line reads an end by its cause.
- *No trace entry is put.* A failed entry that names an operation still stored `Dispatched` would stand, to the oracle of
  invariant 11, as that operation's error fact, and would hide a missing one.
- *A caller of `dispatch` itself raises nothing.* The drill and the roles of the simulation that call it are such callers.

## The read

`Kernel::unheld_alerts` answers the standing alerts of this kind, each as recorded. For each source cursor it reads the page
of the first 64 pending events by id, the earliest taken in first. It reads each task that such an event is bound to once, and
passes over an absent task and one stored `Cancelled`. Of each other task it reads the operations by
`IndexEntry::OperationTask`, and lists each one stored `Intended` or `Dispatched` whose note stands. An alert leaves the list
where its operation is settled or its task is cancelled, with no wait for the event's retiring.

`Kernel::status` makes the same read over the cursors that it has read, behind the restart alerts. A status still makes one
read of the source index and none of the claimable index. A failed read ends the status as a failed walk does. So does a page
of pending events that holds more than 64 rows or whose ids do not rise, and a row of a task's operations that names another
task: each ends the read with `Unavailable`.

## The line of `tod status`

One line for each listed operation, behind the lines of the restart alerts:

`alert kind=unheld subject=<task> onset_ms=<n> recorded=yes reason=operations_unheld cancel=tod_cancel_through_the_front_or_with_service_stopped`

The exit status and every other line are the landed ones. The line and the alert's text name no path, no payload's hash and no
stored byte. The last field is the way out: beside a running service a plain `tod cancel` ends at status 3 and changes nothing,
while the same cancel through the operator endpoint, or with the service stopped, cancels the task.

## The document

The loop makes the read where it raises the alerts: at its first pass, and then at the first pass a period or more behind the
last. While the list holds an alert and the file's last write reads `healthy`, the document reads
`"status":"degraded","reason":"operations_unheld"`. Every other member is the landed one, in an answer of 200.

- *The file keeps its words and its reasons.* It reads `healthy`, and so does the `service` line of `tod status`.
- *One reason.* Where the file reads `unhealthy` or `starting`, the document reads the file's word and reason.
- *The word follows the read.* It starts at the first read behind the first refused dispatch, or at the first pass of a start
  over a root that holds the note. It ends at the first read behind the settle or the cancel. It trails by a period,
  the pass under way and one idle wait of 5 s, and by as much again for each failed read. `tod status` reads the state at
  once. So behind a cancel through the operator endpoint `tod status` lacks the task's `kind=unheld` lines at once, and the
  document keeps the word until the first pass that stands 30,000 ms or more behind the loop's last read. The request wakes the
  loop, but a pass inside the period makes no read.
- *A read that fails keeps the document's last word.* A failure that quarantines the store's handle ends the loop as any store
  fault does, and the file and the document then read `unhealthy` with `stores`.

No reader in the repository stops or restarts on the document's `status`. The front relays the body unparsed, `tod status` and
the runbook's steps read the file, and the deployment's cases and one page of the stress fixture read `healthy` on sound roots.

The reason is the name of a member that ticket 653 plans for its check of a stopped root, `operations_unheld`, "the operations
whose payload is not held". The kind of the line is `unheld`. The words are one state's name on both roads.

## Limits

- A task whose pending event stands behind the first 64 of its source is listed once the backlog drains to it. The page holds
  the pending events that were taken in first. One worker binds events in that order. The index of its claims lists a task that
  no claim took at its creation, and a claimed one at one millisecond past its lease's expiry. So the page leaves such a task's
  operation out only while 64 events ahead of its own are still pending too. Once the oldest of them is older than the cursor's
  `pending_after_ms`, 60,000 ms at a new cursor, the source's old-work alert stands and its `old_work` in the document reads
  true. The raise reads no page, so the operation's note is stored as for a listed one.
- A task with no pending event bound to it, as one whose event a step handled, is not listed. For a task of either kind the
  claim's refusal at the restart bound raises the landed alert once 8 grants stand with no committed step between them, and
  `Kernel::status` lists that one. `tod status` then names the bound by `kind=restarts`, and the document reads `healthy` while
  the read lists no other operation. A later ticket takes the tasks of the restart walk into this read. A task whose runs commit
  a step between two refused dispatches is listed only while a later event pends for it, so the document's word can come and go.
  Its note stands.
- Where a run makes a model call ahead of the refused effect, each repeated claim of the task pays that call again when its run
  makes it again. Each claim's run has an id of its own, and the kernel answers no call from an earlier run's entries. Eight
  grants with no committed step between them come at the pace of the leases. From the restart bound on, each further grant comes
  behind a rest of 10 to 320 lease terms, by `337-claim-grants-a-task-at-the-restart-bound-behind-a-rest.md`, and pays again.
  A committed step sets the count of grants back to 0.
- On a root with no such operation the read costs, each period and twice a `tod status`: a page of each source's pending
  events; for each bound task one read of it and one paged read of its operations; a note's read for each of those stored
  `Intended` or `Dispatched`; in the loop, a read of the source index. No time is measured.
- The alert tells a dispatch that was refused. It reads no payload, so an operation that no run has tried to send is a matter
  of ticket 653's check alone. The return of the payload alone takes no operation off the list. A step or a registration
  refused for an event's payload raises nothing here.
- The put of the text and the commit of the note are two acts. Where the commit fails, the text can stand in the blob store
  with no note that names it. The next refusal puts the same bytes again.
- A task stored `Done` is read as any other that is not `Cancelled`. The kernel's verbs store no task `Done` while one of its
  operations is not `Confirmed`, and they request no effect for a task that is `Done`. A store that holds such a row was
  changed by other means. The operation is listed, and the cancel that its line names is refused, since a `Done` task takes no
  other state.

## The sentences this ends or narrows

Each quoted text keeps its bytes where it stands. They were found by the words `alert`, `recorded=`, `health document`,
`PayloadMissing` and `run-side verb` over this directory. Each row gives the old sentence and then how it reads now.

- `70-an-alert-is-a-note-whose-id-derives-from-the-facts-of-its-on.md`: "`crates/tod-core/src/records/alert.rs` holds
  `AlertKind` (`StaleIntake`, `OldWork`, `Pause`, with the codes 1, 2 and 3) and `Alert`, one variant for each kind". Now:
  the codes run 1 to 6, with `Budget`, `RestartBound` and `OperationUnheld` behind those three.
- The same file: "Each kind has one text with no evaluation time: `tod alert v1: stale intake`, `tod alert v1: old work` and
  `tod alert v1: pause`." Now: `tod alert v1: operation unheld` stands beside them and the texts of the two later kinds.
- The same file: "For a pause, field 3 is the store version that the pause's commit expects of the store's scope, in 8
  little-endian bytes, 0 where the record is absent." It stands for a pause. For an unheld alert, field 3 is the operation
  id's 32 bytes.
- The same file: "`Alert::note(scope, compartment, at)` builds the alert's `Note` from the subject's scope and compartment
  and the store's time". Now: for an unheld alert the caller passes the operation's scope and compartment.
- `71-the-command-line-its-exit-statuses-and-its-lines.md`: "alert kind=stale|pending|pause subject=.. onset_ms=..
  recorded=yes|no" and "An alert's kind is `stale` for `StaleIntake`, `pending` for `OldWork` and `pause` for `Pause`, and
  its subject is the source's name or `store`." Now: `unheld` stands for `OperationUnheld`, its subject is the task id's 32
  lowercase hexadecimal digits, and its line ends with the fields `reason` and `cancel` behind `recorded=yes`.
- `71-the-operator-s-value-types-stand-in-the-kernel.md`: "`alerts` holds the pause's alert first, then each source's
  stale-intake and old-work alerts in name order." Now: `alerts` ends with the unheld alerts, behind the restart alerts.
- The same file: "then, for each condition that holds, a read of the note at its id, where an id out of range reads as not
  recorded." It stands for the other kinds. An unheld alert is listed only where its note stands, so it reads as recorded,
  and an operation whose alert has no id is not listed.
- `79-what-a-verb-puts-notes-trace-entries-and-the-spend-row-and-n.md`: "the kernel's verbs also put notes (`raise_alerts`
  and a budget refusal's alert), trace entries (the trace verbs) and the spend row (`reserve_spend` and `settle_spend`), and
  no verb puts a `Scope`." Now: the worker's relay also puts a note, the unheld alert's, behind a `dispatch` that answered
  `PayloadMissing`. `dispatch` itself puts none, and no verb puts a `Scope`.
- `81-sandbox-and-compute-join-the-wiring-and-a-call-note-s-id-is.md`: "codes that stand apart from the alert kinds' 1 to 4
  with ticket 79's `Budget`." Now: the alert kinds' codes run 1 to 6 and stand apart from 16 and 17.
- The same file: "A note found at `Alert::id` of a known kind, subject and onset, with a pause's expected scope version or a
  budget alert's observed scope version, is that alert's note". Now: for an unheld alert, with the operation's id.
- `82-the-worker-is-a-value-its-caller-steps-and-its-relay-answers.md`: "The relay answers each request with one run-side
  verb under the worker's lease, acting as the lease's task, and decides from typed requests and stored rows; it decodes no
  byte that a run supplied." Now: behind an effect whose `dispatch` answered `PayloadMissing` the relay also calls
  `raise_unheld`, which is no verb of a run and takes no lease. The run's answer stays the one that `PayloadMissing` had.
- `215-the-sentences-that-the-pause-and-the-bound-in-claim-end.md`: "The other kinds keep their words and subjects." It
  stands, and `unheld` joins them with the task's id as its subject.
- The same file: "`alerts` ends with one restart alert for each due task at the bound in the index's order, and the read then
  looks up the note of each alert." Now: behind those lookups the read makes the read of the unheld alerts, and `alerts` ends
  with them.
- The same file: "`claim` also puts a note, the restart alert's, beside those writers." It stands, and the relay is one more
  writer.
- The same file: "the alert kinds' codes run 1 to 5, and they still stand apart from the call codes 16 and 17." Now: 1 to 6.
- `216-the-service-s-entry-is-library-code-of-the-package-tod.md`: "The loop calls `raise_alerts` for the source `intake` at
  its first step and again at the first step at which the store's clock reads 30,000 ms or more past its reading at the last
  call, judged by the elapsed store time, so a reading at the clock's ceiling makes no call due early." It stands with the
  sources that later entries added. At the same steps, behind those calls, the loop reads the unheld alerts.
- `219-the-health-document-is-built-by-the-loop-from-its-last-pass.md`: "The document's `status` and `reason` are those of the
  file's last successful write at the post that built it: between a rename of the health file and the post that follows it, a
  read answers the document of the earlier status." Now: they are, unless that write reads `healthy` and the last answer of
  the read of the unheld alerts held one. The document then reads `degraded` with `operations_unheld`.
- The same file: "Only the health module builds a document's bytes, from the health file's last successful write and the
  pass's figures." Now: from those two and that last answer.
- `306-a-dead-spool-handle-ends-the-host-as-a-store-s-fault-does.md`: "The loop takes no further step behind a failed write of
  its own: it reads the three handles behind that step, behind at most one raising of the alerts and the stop point." Now:
  behind at most one raising of the alerts, one read of the unheld alerts and the stop point.
- `370-tod-status-judges-a-service-s-data-directory-as-a-start-does.md`: "The kernel's alert is a closed type of five
  variants, each with one fixed kind, code and text, and `raise_alerts` plans the first two alone; a variant that the service
  pushed into its copy of the status would say something else under that kind, and a sixth variant is a change of the core's
  alert record." Now: of six variants, and a seventh is such a change.
- `384-an-event-s-payload-is-read-in-full-before-the-event-moves-to.md`, of what it leaves for later tickets: "the service's
  line for `lost` and for a turn refused with `PayloadMissing`". Now: for an effect's turn, `tod status` prints a line. A
  line for `lost` and for the turn of a step or a registration stays left.
- `386-a-start-drops-the-logs-cached-pages-under-a-sole-write-lease.md`: "The health document keeps its members and its six
  reason words." Now: the document has a seventh reason word, `operations_unheld`, under `degraded` alone. The file keeps
  its six.
- `392-the-loop-ends-unhealthy-at-the-eighth-failed-read-of-the-sto.md`: "A turn that the kernel refused for a payload the
  blob store does not hold prints no line yet." Now: where the turn is an effect's, `tod status` prints one line for the
  operation. The service's own standard error still prints none.
- The same file: "the alerts' raising and the health document's figures are reads that the document already shows as
  `unreadable`, and the cursor's reads reach the loop as an idle step." It stands for those reads. A failed read of the
  unheld alerts that leaves the store's handle usable shows nowhere in the document, which keeps its last word.
- `419-the-tasks-at-the-restart-bound-are-a-third-due-entry.md`: "`Kernel::status` and the two reads of `tod status` keep
  their code: each read is one page where fewer than 64 due tasks stand at the bound, where it was one page for every 64 due
  claimable tasks." It stands for the walk of the restart alerts. Each status now also makes the read of the unheld alerts.
- The same file: "Behind the sources the read walks every page of `DueIndex::AtRestartBound` through `at`; `alerts` ends as
  before." Now: `alerts` ends with the unheld alerts.
- `428-a-start-whose-check-walks-its-range-says-so-in-the-health-fi.md`, of the sentence of 219 on the document's `status` and
  `reason`: "stands to the letter, by the one function `reason` and the field `written`." Now: it stands for `starting`, for
  `unhealthy`, and for `healthy` while the list is empty.
- The same file, of the sentence of 386: "holds with the six words read as those of `unhealthy`; under `starting` the
  document's reason is null or the progress of decision 428's last successful write." It stands, and under `degraded` the
  reason is `operations_unheld`.
- `570-the-source-of-the-health-document-states-the-bound-on-pendin.md`: "`status`, `reason` and every landed sentence on
  `healthy` stay: the word does not fall past the bound." It stands for old work. The word falls for an unheld operation,
  which no backlog makes.
- The same file: "It reads no stored alert. The loop calls `raise_alerts` once in 30,000 ms of store time and drops its
  answer, so the onset that the cursor stores in `pending_alert_at` can lag a pass, outlive the old work or be absent." It
  stands for `old_work`. The document's `status` rests on stored notes, by the read of the unheld alerts.

`219-the-four-endpoints-what-each-answer-promises-and-the-sender.md` lets the service add a value to `status` and to `reason`
under `v` 1, so the document stays at `v` 1. The runbook's pages keep their bytes.

## The cases

- `an_effect_refused_for_a_missing_payload` of `crates/tod/tests/serve.rs`, three cases over the loop, the operator endpoint and
  `GET /v1/health`: the first refusal, the document and the line, the second refusal and the cancel; a start over a root that
  holds the note; and a paused root of both sources.
- `an_unheld_operation_degrades_the_document_of_a_healthy_file_alone` of `crates/tod/src/serve/health.rs`: the file's reasons
  ahead of the word, and every other member's bytes.
- `a_failed_read_of_the_unheld_operations_keeps_the_documents_last_word` of `crates/tod/tests/endpoints.rs`.
- `crates/tod-kernel/tests/unheld_operations.rs`: the read's bounds, the pages and rows that end it, and each failed act of the
  raise under the relay: the look for the note, the clock's read, the put of the text and the commit.
- Two cases of `crates/tod-core/src/records/alert/tests.rs`: the code, the text, the known answer, the note and the frame.
- In `crates/tod-kernel/tests/unheld_operations.rs`, `a_dispatch_refused_for_any_other_cause_raises_no_note` holds that a
  dispatch which ends with one of six other errors puts no note, `a_step_or_a_wait_refused_for_an_event_s_payload_raises_no_note`
  that a step or a registration refused for an event's payload puts none, and
  `a_cancelled_task_is_off_both_reads_while_its_event_pends` that `Kernel::unheld_alerts` and `Kernel::status` leave out the
  noted operation of a cancelled task. Over a paused root,
  `a_paused_root_of_both_sources_tells_each_operation_and_follows_the_cancel` of `crates/tod/tests/serve.rs` holds a line for
  each of two operations of one task, no line behind the cancel and the document's word until the period ends, and
  `the_unheld_operations_are_read_once_a_period_whatever_the_other_alerts_answer` of `crates/tod/tests/endpoints.rs` holds that
  the loop makes the read at its first pass, also where the raise of the other alerts fails, and not again inside the period.
