# The health document and two lines tell a reader that holds a compartment's pass
Area: Service

A put that writes beside a compartment's log of 256 MiB (`LOG_BOUND`, *the cut's length*) runs a truncating pass
first. A process outside the service that reads the compartment's main file, such as a backup, a check or an
operator's `sqlite3`, holds that pass, and each such put is refused until the reader ends. The loop then takes in no
delivery with a new payload for that compartment. An outside reading of 29 December 2026, one row on one host under 64
posts a second, saw 5,463 posts answered 202 and unread over 89 s, while the health document read `healthy` at each of
87 readings, no alert stood and no line was printed. No delivery was lost, and the backlog drained in 108 s behind the
reader's end.

From this change the document (`GET /v1/health`) reads `degraded` with the reason `log_pass_held` in that state, and
standard error takes one line at its begin and one at its end.

## The rule

1. **The adapter's word.** A compartment of `FsBlobStore` is *held* from a put at the cut's length whose pass is
   refused as busy, so that the put answers `Unavailable` with the handle left usable, to the next put of that
   compartment that commits. `FsBlobStore::pass_held` gives the held compartments in ascending order from the handle's
   own state under its lock. It asks neither the engine nor the file system. The state names compartments and stands
   beside the open ones, so a connection that the handle retires leaves it. A put below the cut's length sets nothing,
   and its commit ends the state as any commit does. Nothing else changes it: a put that answers `Ok` with nothing to
   write, a busy probe or `BEGIN`, a pass below the cut's length that a reader puts off, the pass of a first use, a
   put of another compartment, and a put of a quarantined handle.
2. **The document.** Behind each step the loop reads `pass_held` once and hands it to the function that builds the
   document. The document reads `"status":"degraded","reason":"log_pass_held"` where a compartment is held, a listed
   source or project reads `unread` above 0 and the file's last successful write is `healthy`. Every other member
   keeps its value, and the answer stays 200. Where that write is `starting` or `unhealthy`, the document reads the
   file's word and reason. The health file and `tod status` take no new word. The last document of a fault takes no new
   reading of `pass_held` ("The limits").
3. **The bound on the word.** Each pass that takes in tries an unread delivery again. So where the unread delivery
   writes into the held compartment, the word ends behind the first pass that takes it in. Behind the reader's end
   that is the rest of the pass at work, one wait of the loop, 5 s at most, and that pass. A pass with no take-in of
   that source lengthens it, such as one that starts a run, one whose read of the clock or of the store's pause
   failed, or one of a run in progress inside 1,000 ms of the last take-in. A put that nothing tries again, such as an
   entry of an ended run, can leave a compartment held behind the reader's end. With nothing unread and no operation
   unheld the document then reads `healthy`.
4. **The order of the reasons.** A document reads one reason: the file's, then `log_pass_held`, then
   `operations_unheld`, which issue #660 adds. That one stands until a cancel and would hide each held pass, whose reader
   ends without the service. The order has a cost. A compartment that a put with no second try left held stays held
   behind the reader's end, until its next commit. Over a file that reads `healthy`, such a state hides
   `operations_unheld` at each post where any listed source or project reads `unread` above 0. The case
   `a_held_pass_hides_an_unheld_operation_until_the_delivery_is_in` (`crates/tod/tests/serve.rs`) holds the order of the
   three words, and in it the document names the held pass alone while both states stand, which hides that an operation
   is unheld, and `tod status` lists that operation.
5. **The lines.** They go through `said`, the service's writer of standard error, behind the post of the pass's
   document:

   - `tod serve: blobs: compartment <32 hex digits>: a connection outside the service refused the pass at its log's cut length when it was last tried: no new payload is taken in while that connection stands`
   - `tod serve: blobs: compartment <32 hex digits>: the service no longer reports a held pass`

   The first is written at the pass in which the document's word begins, and the second at the pass in which it ends,
   for each compartment that the word covers. A compartment that joins or leaves while the word stands takes its line
   at that pass. A state that stays prints nothing more. A standard error that takes no byte costs the loop 5 s a line
   at most, by the wait of `said`, but for a regular file with no thread to write it, where that write has no bound.
   It delays no document of that pass. The next document, or on a fault the write of `unhealthy`, stands behind that
   wait. A line names no path, no process and no stored byte. The last document of a fault prints neither line ("The
   limits").

## Why no alert is stored

An alert is a note whose text is put into the blob store of the scope's compartment, the store that refuses new
payloads in this state. So the first such alert of a compartment could be stored only behind the state that it names.
A later one, whose text is a row by then, could be stored at once, and a tell that the first state lacks is no tell.
For the same reason the stale alert of a source in that compartment is not stored while the state stands, where its
text was never stored before.

## The limits

- The document says that a connection held the pass at the last refused put, and not which process. `fuser` or the
  system's own list tells that.
- The first use of a compartment has no word. The start opens each source's compartment itself, and beside such a
  reader it is refused with a line of its own.
- The logs of the record store and of the spool have no word. The runbook's entry on a hold of the record store's log
  stands.
- No end line is printed where the process ends while a compartment is held.
- On a fault the loop writes `unhealthy` with the reason `stores` and posts one last document (`ended`,
  `crates/tod/src/serve/run.rs`). It is built by item 2 from the held compartments that the last step read, none ahead of
  the first reading, and from figures that it samples anew. It prints no begin line and no end line, since the process
  ends there. The step before it can still have printed one, and the service
  still prints the fault's own line. Where the write of `unhealthy` succeeds, that document reads `unhealthy` with
  `stores`. Where it fails and the file's last successful write is `healthy`, a held compartment beside a listed source
  or project with `unread` above 0 gives `degraded`. The last reading is kept there, and no new one taken, so that one
  rule builds every document.
- With several compartments the document has one word, and the lines name each. An operator who reads no document sees
  the lines alone.
- The lines follow the document's word, so an end line can stand while its compartment is still held: where the last
  unread delivery needed no new payload or belonged to another compartment, or where the read of `unread` failed at
  that pass. The word and a begin line come back at the next pass that reads a delivery unread beside the held
  compartment.
- The document asks for any held compartment and any listed source with a delivery unread, and does not pair the two.
  So a compartment that a put with no second try left held gives the word and both lines again behind the reader's
  end, each time that a post finds a delivery of any listed source unread. That lasts until the next commit of that
  compartment.
- A compartment can be held while no delivery waits. A run puts payloads into it too: a model call's request and its
  answer, an effect's payload, a tool's input and a question's text. Each such put with a new payload is then refused
  while the reader stays, under a document that reads `healthy` and with no line. A run's read loses nothing, since it
  puts no payload. The peer of a session ends its run with no step behind such a refusal, and the task is granted again.
  So a claim of the task can pay its model calls again: those that were answered ahead of the refusal, and the one whose
  answer was the refused put. A request whose own put is refused is not sent.
- A refused put waits up to the handle's busy timeout, 5 s, so the first document with the word stands behind that
  wait and the rest of its pass.
- No code of the repository stops or restarts on the document's `status` or on a line of standard error. An operator who
  follows the runbook does read those lines: step 7 of `docs/runbook/a-start-refused-by-the-word-rows.md` takes the
  newest line that opens with `tod serve: ` for a refusal. By this change that step passes over the lines of a running
  service, those that open with `tod serve: blobs: compartment ` and the landed line of a session that is not launched,
  and step 2 of the page and point 2 of `docs/runbook/the-way-back-from-a-configured-root.md` read by it. No refusal of
  a start opens so: it opens with `tod serve: ` and one of the reason words, `root: `, `agent: ` or
  `another process holds the root`.

## The landed sentences on these words

Every landed entry keeps its bytes. Each sentence is quoted whole.

| Landed sentence | What holds now |
|---|---|
| `219-the-health-document-is-built-by-the-loop-from-its-last-pass.md`: "The document's `status` and `reason` are those of the file's last successful write at the post that built it: between a rename of the health file and the post that follows it, a read answers the document of the earlier status." | They are, but where that write is `healthy`, a compartment is held and a listed source or project reads `unread` above 0: the document then reads `degraded` with `log_pass_held`. |
| The same entry: "Only the health module builds a document's bytes, from the health file's last successful write and the pass's figures." | It builds them from the held compartments of the pass too. |
| `219-the-four-endpoints-what-each-answer-promises-and-the-sender.md`: "Under `v` 1 the service may add a member to any answer and a value to `status`, `reason` and a source's `state`, and a reader ignores a member it does not know." | It stands. `degraded` is such a value of `status` and `log_pass_held` one of `reason`. |
| `219-health-reports-producer-failures.md`: "The document gains no member, and its `status`, its `reason` and the source's `accepted` keep their meanings." | It stands for that change. By this one `status` and `reason` gain a value each. |
| `368-the-host-s-clock-the-service-line-and-the-count-of-passes.md`: "The held line of a word and the answer of the operator's endpoint carry no `service` line: under a live service the command ends at status 3 ahead of any read, and the endpoint answers inside the live service, whose health document gives that process's `status`, `reason` and `pid`." | It stands. The document can read `degraded` while the file reads `healthy`. |
| The same entry: "The longest wait between two passes of an idle service is one wait of `run::IDLE`, 5,000 ms, and the loop has no other wait of its own." | At a pass that prints a line of this entry the loop also waits for that write, up to 5,000 ms a line but for the regular file of the next row, as it does for the line of a failed sweep by `552-the-runner-s-word-ends-the-loop-s-wait-and-the-loop-hands-ov.md`. |
| `552-the-runner-s-word-ends-the-loop-s-wait-and-the-loop-hands-ov.md`: "The loop waits for the write as the worker does for the line of a failed launch: up to 5,000 ms on a full pipe, and with no bound on a regular file with no thread to write it." | It stands, and holds for the lines of this entry too, since `said` writes them. |
| `392-the-loop-ends-unhealthy-at-the-eighth-failed-read-of-the-sto.md`: "The loop then ends as it ends on a handle's fault, by the lines that stand: it writes `unhealthy` with the reason `stores`, posts the health document and answers 1, at the eighth step itself and ahead of any further wait." | It stands for the loop's idle wait. At a step that prints a line of this entry the write of `unhealthy` stands behind the write of each line, up to 5,000 ms a line but for the regular file of the row above. |
| The same entry: "A handle's fault is read first, so a store that names a fault ends the loop at once with the fault's own line." | It stands, and a handle's fault is still read ahead of the count. At a step that prints a line of this entry both reads stand behind the write of each line, by the same bound. |
| `306-a-dead-spool-handle-ends-the-host-as-a-store-s-fault-does.md`: "The loop takes no further step behind a failed write of its own: it reads the three handles behind that step, behind at most one raising of the alerts and the stop point." | It stands, with the write of each line of this entry between the raising of the alerts and the stop point, at a step that prints one. |
| `216-the-service-s-entry-is-library-code-of-the-package-tod.md`: "After an idle pass, a quiet pass, `Unread` or a paused take-in that stored nothing it waits; after every other outcome it steps again at once." | It stands but for the write of each line of this entry, at a step that prints one. |
| `219-the-loop-takes-no-idle-wait-behind-a-page-of-repeats.md`: "From this change it steps again at once behind an idle step that moved the stored cursor of the source `intake` while the cursor still stands below the spool's last position: the step took in a page whose deliveries all repeat stored keys, and the spool holds deliveries behind that page." | It stands with the same exception. |
| `276-a-held-run-s-pass-takes-in-at-a-bound-of-1-000-ms.md`: "The service of #216 keeps the rule: its bound is 60,000 ms and its longest wait between two passes is 5,000 ms." | The bound stands. Each line that a pass prints can add up to 5,000 ms between two passes, but for the regular file above. With one line in each of the rule's three gaps the sum is 31,000 ms and the longest pass, which keeps the rule. |
| `589-a-seeking-pass-spares-the-commit-of-a-fresh-good-check.md`: "The service keeps the rule: at 5,000 ms between two passes the sum is 16,000 ms plus its longest pass, and 60,000 ms less the bound of 937 ms leaves that pass up to 43,063 ms." | It stands where no pass of the three gaps prints a line. Each line there takes up to 5,000 ms of those 43,063 ms, but for the regular file above. |
| `427-the-status-1-line-is-written-on-the-calling-thread-to-a-pipe.md`: "`serve::said` prints the one line of an end of the service at status 1, `tod serve: <text>` and a line end, whose texts `367-a-refused-start-and-a-loop-s-fault-print-one-line-that-names.md` gives." | It also prints the two lines of this entry, behind which the service goes on, as it does the line of a failed launch by `551-the-launch-hook-the-error-stream-s-setting-and-the-triage-ar.md`. |
| `386-a-start-drops-the-logs-cached-pages-under-a-sole-write-lease.md`: "The health document keeps its members and its six reason words." | It keeps its members. Its reasons are the six words under `unhealthy`, the progress of entry 428 under `starting`, and `log_pass_held` and `operations_unheld` under `degraded`. |
| `428-a-start-whose-check-walks-its-range-says-so-in-the-health-fi.md`, which quotes the first half of the first row: "`219-the-health-document-is-built-by-the-loop-from-its-last-pass.md`, lines 17 to 19: "The document's `status` and `reason` are those of the file's last successful write at the post that built it" stands to the letter, by the one function `reason` and the field `written`." | It stands for every document but one that reads `degraded`. |
| The same entry: "So the document's `reason` is that of the file's last successful write at every post, behind a progress write that failed as well, and the document keeps its members and every value but the `reason` under `starting`." | It stands for every document but one that reads `degraded`, and its half on a progress write stands whole, since the word needs a file that reads `healthy`. |
| The same entry, "The values of `reason`", the row "`healthy` \| null" of its table | It stands for the health file. The document reads `degraded` with `log_pass_held` over such a file where a compartment is held beside an unread delivery. |
| The same entry, on entry 386: "The health document keeps its members and its six reason words." holds with the six words read as those of `unhealthy`; under `starting` the document's reason is null or the progress of decision 428's last successful write. | It stands, with `log_pass_held` under `degraded` beside them. |
| `570-the-source-of-the-health-document-states-the-bound-on-pendin.md`: "`status`, `reason` and every landed sentence on `healthy` stay: the word does not fall past the bound. A word that fell would tie a deployment's one read of it to a backlog at one instant, on a figure that sound work has passed." | They stand for `old_work`, which moves no word. The document's word now falls on another ground, a held pass beside an unread delivery, and a deployment's one read of the document can meet `degraded`. The health file keeps `healthy`. |
| `570-the-source-of-the-health-document-states-the-bound-on-pendin.md`, of its cases: "Each also reads `status` and `reason` as the last write of the health file left them." | It stands. No compartment is held in those cases. |
| `600-a-blob-compartment-puts-off-the-copy-of-its-log-while-arriva.md`: "Read once from outside on `62be015734dc`, 480 posts a second, each timed from its own slot: the log was cut 2.06 s behind the bound, 1,354 posts took over 100 ms, the longest 2,476.5 ms, and one read of the health document that fell into the pass took 2,225 ms and read healthy." | It stands. A pass that runs holds no compartment, and the document of such a pass still reads `healthy`. |
| The same entry quotes `292-a-handle-runs-every-checkpoint-itself-and-each-copies-every.md`: "A reader behind the log's end holds the whole pass back, where it made the engine's stop short; the log's file then grows to the bound and one transaction's frames for each handle that writes, and at the bound a whole truncating pass empties it, while a held-back one refuses the put." | It stands. Beside an unread delivery the refused put now shows in the document and on standard error. |
| `660-an-effect-refused-for-a-missing-payload-raises-one-alert-and.md`: "While the list holds an alert and the file's last write reads `healthy`, the document reads `"status":"degraded","reason":"operations_unheld"`." | It does, but where a compartment is held and a listed source or project reads `unread` above 0: the reason is then `log_pass_held`. |
| The same entry, of the document's word: "It starts at the first read behind the first refused dispatch, or at the first pass of a start over a root that holds the note. It ends at the first read behind the settle or the cancel." | They stand for the answer that the loop keeps of that read. While a held pass stands beside an unread delivery, the document reads `degraded` with `log_pass_held`, also ahead of that start and behind that end. |
| The same entry: "It trails by a period, the pass under way and one idle wait of 5 s, and by as much again for each failed read." | It stands where no pass of that time prints a line of this entry. Each such line adds up to 5,000 ms, but for the regular file above. |
| The same entry: "So behind a cancel through the operator endpoint `tod status` lacks the task's `kind=unheld` lines at once, and the document keeps the word until the first pass that stands 30,000 ms or more behind the loop's last read." | It stands with the exception of the row on the word's start and end. |
| The same entry: "*A read that fails keeps the document's last word.*" and "A failed read of the unheld alerts that leaves the store's handle usable shows nowhere in the document, which keeps its last word." | The loop keeps the last answer of that read. The document's word can still change at that pass, where `log_pass_held` begins or ends. |
| The same entry: "`tod status` then names the bound by `kind=restarts`, and the document reads `healthy` while the read lists no other operation." | It stands where no compartment is held beside an unread delivery. |
| The same entry, on entry 219: "The document then reads `degraded` with `operations_unheld`." | It stands with the exception of the first row on entry 660. |
| The same entry, on entry 219: "Now: from those two and that last answer." | It builds them from the held compartments of the pass too. |
| The same entry, on entry 306: "Now: behind at most one raising of the alerts, one read of the unheld alerts and the stop point." | It stands, with the write of each line of this entry between that read and the stop point, at a step that prints one. |
| The same entry, on entry 386: "Now: the document has a seventh reason word, `operations_unheld`, under `degraded` alone." | `log_pass_held` is the eighth, under `degraded` too. |
| The same entry, on entry 428: "Now: it stands for `starting`, for `unhealthy`, and for `healthy` while the list is empty." | It stands for `healthy` while the list is empty and no compartment is held beside an unread delivery. |
| The same entry, on entry 428: "It stands, and under `degraded` the reason is `operations_unheld`." | Under `degraded` the reason is `log_pass_held` or `operations_unheld`. |
| The same entry, on entry 570: "The document's `status` rests on stored notes, by the read of the unheld alerts." | It rests on the held compartments of the pass too, which no store holds. |
| `docs/runbook/a-start-refused-by-the-word-rows.md`: "The health file, standard error and the `status` of the health document (`GET /v1/health`; `HealthFile::document`, `crates/tod/src/serve/health.rs`) do not tell it." | It stands for the record store's log, which it speaks of. The page gains one sentence on a compartment's log, and step 7 and step 2 of it read past the lines of a running service. |
| `docs/runbook/the-replacement-word.md`: "A healthy service with a stale source and `unread` above 0 has a backlog; those readings do not establish a size limit or a blocking reader." | It stands for a document that reads `healthy`. `degraded` with `log_pass_held` says that a connection held the pass of a compartment that has had no commit since. |

## The cases

- `a_compartment_is_held_from_a_put_refused_at_the_bound_to_its_next_commit` (`crates/tod-blob-fs/src/tests.rs`)
  lowers the handle's cut length and reads `pass_held` behind each put of item 1 but a busy probe, and behind a
  connection that the handle retired. It tells each refused put by the text of its step, and counts the pass that a
  reader puts off and the pass of a first use. `at_the_bound_a_locked_pass_refuses_the_put_and_a_failed_restore_quarantines`
  reads it at a locked pass too.
- `a_held_pass_degrades_a_healthy_document_beside_an_unread_delivery_alone` (`crates/tod/src/serve/health.rs`) builds
  the document for each status of the file, with no compartment held and with two, over all 27 triples of `unread` null,
  0 and 1 on two sources and a project.
- `each_held_compartment_is_told_once_at_its_begin_and_once_at_its_end` (`crates/tod/src/serve/run.rs`) reads the lines
  that each pass of one and of two compartments gives, and those of a compartment that joins another.
- Three cases of `crates/tod/tests/serve.rs` run the loop in a child process beside a reader, with the log's file set to
  256 MiB. Each reads the kind of the step, the document and the health file's bytes behind each pass, the last document
  and all of standard error.
  - `the_document_and_two_lines_tell_it_and_the_health_file_keeps_its_bytes`: a held compartment with nothing unread
    gives no word and no line, a pass that puts nothing keeps the state, and the loop's own refused put begins it. The
    loop then ends beside a held compartment and prints no end line.
  - `a_paused_and_an_unread_step_tell_it_and_a_stop_beside_it_prints_no_end`: the word and both lines behind a step whose
    read of the store's pause fails and behind a paused one, and a stop that is asked beside a held compartment. It also
    holds the end line where the word ends and its compartment is still held: the last unread delivery there is a repeat
    whose payload is stored.
  - `a_fault_beside_it_posts_from_the_last_reading_and_prints_no_end`: the last document of a fault, with the write of
    `unhealthy` made and with it failed.
- `a_held_compartment_stays_held_through_each_call_that_commits_nothing_there` (`crates/tod-blob-fs/src/tests.rs`): a
  busy `BEGIN` behind a whole pass begins no held state. A refused batch begins one. The reader's end, a read of a
  payload and a busy `BEGIN` keep it, and a batch's commit ends it. `pass_held` runs no statement of the engine.
- `a_failed_commit_keeps_a_compartment_held_and_a_failed_copy_behind_a_commit_does_not` (the same file): a put whose
  `COMMIT` fails keeps the state, and a put that commits ends it where the copy of the log behind that commit fails.
- `a_probe_that_a_shared_cache_locks_holds_no_compartment` (the same file): a put at the cut's length whose probe for
  the payload is refused as busy sets nothing.
- `a_held_pass_beside_an_unread_delivery_degrades_whatever_each_other_figure_reads` (`crates/tod/src/serve/health.rs`):
  the document reads the word where the store's clock or its pause did not read, where the store is paused, and where
  the source's last append failed.
- Two cases in the module `the_lines_of_a_held_pass` of `crates/tod/tests/serve.rs` run one pass of the loop in a child
  process. They read which compartment each line names and leave its words to the cases above.
  - `two_held_compartments_take_a_begin_line_each_ahead_of_the_loops_next_step`: each of two held compartments takes its
    begin line at that pass, in ascending order.
  - `a_standard_error_that_takes_no_byte_delays_no_document_and_does_not_stop_the_loop`: standard error is a full pipe,
    and the document with the word is out ahead of the line. Where the pipe is then drained, the line follows. Where it
    stays full, the wait of `said` ends and the loop goes on to its end at status 0.

None of these cases holds the wait of a refused put or a reader in another process. Box 4 of issue #670 asks for that
reader: a host row at the landed bound of 256 MiB, read on the change's head by a session that built none of it. The
change's description holds that row or says that it is owed.

## The ruling

The decision panel ruled on 29 December 2026 that the form is admitted as built: the word `degraded` for this change and
for issue #660 alike, the reason `log_pass_held` with its place in the order, the condition on `unread`, and that no alert
is stored. It admitted the two lines in the words of item 5, which replace those of issue #670:

- **The begin line.** What it knows is the last refused pass, so it tells that try and claims no present hold.
  Unrelated traffic can bring the line behind the reader's end.
- **The end line.** What it knows is that the service no longer reports a held pass, so it claims no pass and no
  take-in. The line can stand while a delivery still waits, where the read of `unread` failed at that pass, or while its
  compartment is still held.

## What a later ticket may take

A later ticket may print the lines by the held set and not by the document's word, or pair the held compartment with the
source whose delivery is unread. Until then the limits above that name those states stay.
