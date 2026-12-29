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
   file's word and reason. The health file and `tod status` take no new word.
3. **The bound on the word.** Each pass that takes in tries an unread delivery again. So where the unread delivery
   writes into the held compartment, the word ends behind the first pass that takes it in. Behind the reader's end
   that is the rest of the pass at work, one wait of the loop, 5 s at most, and that pass. A pass with no take-in of
   that source lengthens it, such as one that starts a run, one whose read of the clock or of the store's pause
   failed, or one of a run in progress inside 1,000 ms of the last take-in. A put that nothing tries again, such as an
   entry of an ended run, can leave a compartment held behind the reader's end. With nothing unread the document then
   reads `healthy`.
4. **The order of the reasons.** A document reads one reason: the file's, then `log_pass_held`, then
   `operations_unheld`, which issue #660 adds. That one stands until a cancel and would hide each held pass, which ends
   alone. The change that lands second holds the order by a case.
5. **The lines.** They go through `said`, the service's writer of standard error, behind the post of the pass's
   document:

   - `tod serve: blobs: compartment <32 hex digits>: its log stands at its cut's length and a connection outside the service holds the pass: no new payload is taken in until it ends`
   - `tod serve: blobs: compartment <32 hex digits>: the pass ran and the take-in goes on`

   The first is written at the pass in which the document's word begins, and the second at the pass in which it ends,
   for each compartment that the word covers. A compartment that joins or leaves while the word stands takes its line
   at that pass. A state that stays prints nothing more. A standard error that takes no byte costs the loop 5 s a line
   at most, by the wait of `said`, but for a regular file with no thread to write it, where that write has no bound.
   It delays no document of that pass. The next document, or on a fault the write of `unhealthy`, stands behind that
   wait. A line names no path, no process and no stored byte.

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
- A refused put waits up to the handle's busy timeout, 5 s, so the first document with the word stands behind that
  wait and the rest of its pass.
- No reader in the repository stops or restarts on the document's `status` or on a line of standard error.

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
| `386-a-start-drops-the-logs-cached-pages-under-a-sole-write-lease.md`: "The health document keeps its members and its six reason words." | It keeps its members. Its reasons are the six words under `unhealthy`, the progress of entry 428 under `starting` and `log_pass_held` under `degraded`. |
| `428-a-start-whose-check-walks-its-range-says-so-in-the-health-fi.md`, which quotes the first half of the first row: "`219-the-health-document-is-built-by-the-loop-from-its-last-pass.md`, lines 17 to 19: "The document's `status` and `reason` are those of the file's last successful write at the post that built it" stands to the letter, by the one function `reason` and the field `written`." | It stands for every document but one that reads `degraded`. |
| The same entry: "So the document's `reason` is that of the file's last successful write at every post, behind a progress write that failed as well, and the document keeps its members and every value but the `reason` under `starting`." | It stands for every document but one that reads `degraded`, and its half on a progress write stands whole, since the word needs a file that reads `healthy`. |
| The same entry, "The values of `reason`", the row "`healthy` \| null" of its table | It stands for the health file. The document reads `degraded` with `log_pass_held` over such a file where a compartment is held beside an unread delivery. |
| The same entry, on entry 386: "The health document keeps its members and its six reason words." holds with the six words read as those of `unhealthy`; under `starting` the document's reason is null or the progress of decision 428's last successful write. | It stands, with `log_pass_held` under `degraded` beside them. |
| `570-the-source-of-the-health-document-states-the-bound-on-pendin.md`: "`status`, `reason` and every landed sentence on `healthy` stay: the word does not fall past the bound. A word that fell would tie a deployment's one read of it to a backlog at one instant, on a figure that sound work has passed." | They stand for `old_work`, which moves no word. The document's word now falls on another ground, a held pass beside an unread delivery, and a deployment's one read of the document can meet `degraded`. The health file keeps `healthy`. |
| `570-the-source-of-the-health-document-states-the-bound-on-pendin.md`, of its cases: "Each also reads `status` and `reason` as the last write of the health file left them." | It stands. No compartment is held in those cases. |
| `600-a-blob-compartment-puts-off-the-copy-of-its-log-while-arriva.md`: "Read once from outside on `62be015734dc`, 480 posts a second, each timed from its own slot: the log was cut 2.06 s behind the bound, 1,354 posts took over 100 ms, the longest 2,476.5 ms, and one read of the health document that fell into the pass took 2,225 ms and read healthy." | It stands. A pass that runs holds no compartment, and the document of such a pass still reads `healthy`. |
| The same entry quotes `292-a-handle-runs-every-checkpoint-itself-and-each-copies-every.md`: "A reader behind the log's end holds the whole pass back, where it made the engine's stop short; the log's file then grows to the bound and one transaction's frames for each handle that writes, and at the bound a whole truncating pass empties it, while a held-back one refuses the put." | It stands. Beside an unread delivery the refused put now shows in the document and on standard error. |
| `docs/runbook/a-start-refused-by-the-word-rows.md`: "The health file, standard error and the `status` of the health document (`GET /v1/health`; `HealthFile::document`, `crates/tod/src/serve/health.rs`) do not tell it." | It stands for the record store's log, which it speaks of. The page gains one sentence on a compartment's log. |
| `docs/runbook/the-replacement-word.md`: "A healthy service with a stale source and `unread` above 0 has a backlog; those readings do not establish a size limit or a blocking reader." | It stands for a document that reads `healthy`. `degraded` with `log_pass_held` says that a connection held the pass of a compartment that has had no commit since. |

## The cases

- `a_compartment_is_held_from_a_put_refused_at_the_bound_to_its_next_commit` (`crates/tod-blob-fs/src/tests.rs`)
  lowers the handle's cut length and reads `pass_held` behind each put of item 1 but a busy probe, and behind a
  connection that the handle retired. `at_the_bound_a_locked_pass_refuses_the_put_and_a_failed_restore_quarantines`
  reads it at a locked pass too.
- `a_held_pass_degrades_a_healthy_document_beside_an_unread_delivery_alone` (`crates/tod/src/serve/health.rs`) builds
  the document for each status of the file, held and not, with `unread` null, 0 and 1 on each of two sources and on a
  project.
- `each_held_compartment_is_told_once_at_its_begin_and_once_at_its_end` (`crates/tod/src/serve/run.rs`) reads the lines
  that each pass of one and of two compartments gives.
- `the_document_and_two_lines_tell_it_and_the_health_file_keeps_its_bytes` (`crates/tod/tests/serve.rs`) runs the loop
  in a child process beside a reader, with the log's file set to 256 MiB, and reads the document and the health file's
  bytes behind each pass and all of standard error. A held compartment with nothing unread gives no word and no line
  there, a pass that puts nothing keeps the state, and the loop's own refused put begins it.

None of these cases holds a busy probe, the wait of a refused put, a standard error that takes no byte, or a reader in
another process. A host row at the landed bound with a reader outside the service is read on the change's head and
stands in its description.

## The ruling

The decision panel rules on one point ahead of the landing: the word `degraded` for this change and for issue #660
alike, the reason `log_pass_held` with its order beside `operations_unheld`, and that no alert is stored. The ruling
joins this entry with its date.
