# The word check reads the payloads of operations and trace entries
Area: Operator commands

`tod check <root>` makes a fourth read behind its three. It reads the payload of each stored operation and of each stored
trace entry against the file of that row's own compartment, and a payload that is not held refuses the root. The word opens
no store, calls no engine, takes no lock beyond the landed one and writes no byte. This file adds to
`610-the-word-check-judges-a-stopped-root-s-record-store-and-writ.md`,
`620-the-word-check-reads-across-a-stopped-root-s-stores-and-its.md` and
`626-the-word-check-accounts-for-a-sender-s-record-of-its-deliver.md`, which describe the word. Three smaller changes of the
word stand here too, each by a ruling of the campaign's lead of 29 December 2026: a refusal by `receipt` or by `shared` names
tasks, a sender's record is not judged on a root that holds a project, and a changed file is told ahead of a read's reason.

A copy taken under a running service can hold an operation or a trace entry whose bytes no compartment's file has. Outside
measurements on one host, with the word of `10f9c96b6b51` and the draft of issue 620 laid on it, show it. Of 160 copies by
`rsync -a`, 3 held one operation stored as dispatched with no payload in any file, and so did 1 of 39 kept copies. None of
84 copies by `tar`, of 84 by `cp` and of 1,367 killed roots, images, served roots, bases and controls did. A start on each of
the three claimed that operation's task about once in 30 s for 120 s and was refused each time with `PayloadMissing`, while
the other tasks finished and the health document read healthy. Six copies of the same search held one trace entry whose bytes
no file has, and the one of them that was started served every task to rest. The word called each of these roots whole.

## The order

The word runs as entries 610 and 620 state it to the end of the three reads. A root that the walk ends, or that one of the
three reads refuses or does not judge, ends with its landed line, with the tasks behind `receipt` and `shared`, and the fourth
read does not run on it. Where the three find no class, the fourth read runs, then the account of a record, and then the second
look at the files. What is told comes in this order:

1. the second look: `a file changed under the walk`, or its own failed read;
2. the reason of a read that does not judge, the fourth among them;
3. the first class of the table under "The lines";
4. the account's reasons, then its rows and its counts.

The account runs only on a root that passes the four reads, so such a refusal stands with no row and no line of the account.

## Which rows name a payload

- *An operation* names one in every state, its `payload_hash` in its own `compartment`. The kernel's plan puts those bytes
  ahead of the row, and the send reads them and answers `PayloadMissing` where they are absent.
- *A trace entry* names one where its `payload_ref` is `PayloadRef::Stored`, in the entry's own `compartment`. The kernel
  puts those bytes ahead of the entry. A verb's entries name the blob of no bytes, which the set-up puts.
- `PayloadRef::Fetchable` points to bytes held outside the root. The read passes such an entry over and counts it nowhere.

`Stored::row` in `crates/tod/src/serve/across.rs` decodes trace entries beside its three kinds. A trace entry's body that does
not decode is `not judged: a stored body`, told where the fourth read runs: behind the second look and each landed end of the
walk and of the three reads, and ahead of the account's reasons, rows and counts.

## The read

For each compartment that an operation or a trace entry names, `payloads` walks that compartment's file, the function that
the first read calls for the events: the table `meta`, then the unique index on `hash`, in the main file with the log's
valid frames laid over. A payload in the log alone, in a whole commit, is held. A compartment with no file holds nothing, and
a hash in another compartment's file holds nothing. Each reason of that walk ends as not judged with `blobs: `, as the first
read prints it. Ahead of the read, a compartment's file that stands and that the word's list lacks ends as
`a file changed under the walk`, with no file opened by this read.

Each file is opened beneath the lock's descriptor, as those of the first read are, and both looks stamp it.

## The lines

Two members stand directly behind `shared`, on the line of a whole root and on the refusal of the fourth read alone.
`operations_unheld` counts the operations whose payload is not held, and `traces_unheld` the trace entries whose stored bytes
are not held. A pass, on standard output at status 0:

    check records=whole pages=<n> frames=<n> rows=<n> indexes=14 events=<n> unheld=0 pending_unheld=0 serves=<0|1> cursors=<n> apart=0 lines=<n> part=<n> receipt=<n> lineless=0 shared=0 operations_unheld=0 traces_unheld=0

With a record and every line `done`, entry 626's eleven members follow `traces_unheld=0` and end the line. A refusal by the
fourth read, on standard error at status 1 with nothing on standard output:

    tod check: events=<n> unheld=0 pending_unheld=0 serves=<0|1> cursors=<n> apart=0 lines=<n> part=<n> receipt=<n> lineless=0 shared=0 operations_unheld=<n> traces_unheld=<n> class=<operation|trace>

| Class | What fails | Counts |
|---|---|---|
| `payload`, `position`, `receipt`, `shared` | as entry 620 has them | as entry 620 has them |
| `operation` | an operation whose payload its own compartment's file lacks | `operations_unheld` |
| `trace` | a trace entry whose stored bytes its own compartment's file lacks, where no operation fails so | `traces_unheld` |

A landed refusal gains neither member. No line holds a hash, a path or the body of a stored row. Of stored values a line holds
`receipt=<n>`, the highest stored receipt. A refusal holds the positions of the first cursor that stands apart, where `apart`
is above 0, and behind `class=receipt` or `class=shared` the ids of at most two tasks.

The two members stand behind `shared` because entry 620 keeps that place for a later member. Entry 626 names a later member's
place behind `done`, on both lines of the account, and the panel ruled for the first. The other form puts both last on the
line, behind `done`. It ends the good end that both runbook pages read as "ends with `other=0 done=<n>`". Two new classes
stand, since the class `payload` would read beside `unheld=0`.

## The tasks of a refusal by `receipt` or by `shared`

A refusal whose class is `receipt` or `shared` names the task of each operation that the class counts, two at the most, in
the walk's order, as ` task=<id>` behind the class:

    tod check: events=<n> ... lineless=<n> shared=<n> class=<receipt|shared> task=<id> task=<id>

For `receipt` these are the operations whose receipt stands above the sink's whole lines. For `shared` they are those whose
receipt an operation earlier in the walk holds, so a pair of operations on one line names the later one's task. The line does
not tell which of the two has its report in the sink. An operation is named by itself, so one id stands twice where both are
of one task. The two operations of one refusal can be of two projects. Where `payload` or `position` leads, the line names no
task, whatever `lineless` and `shared` count.

The reason is the ruling's: an operator finds the scope of the task, and so the project, by the reports list and the status
word. The word prints no project's name. In this build neither of the two prints a task's id beside a scope. A report's line
opens with its operation's id, `facts` names no task, and `tod status` names a task in an alert of the kind `restarts` alone.
What pairs the two is a row for a later ticket.

## A record on a root that holds a project

`tod check <root> <record>` does not judge a record on a root that holds a project. It ends at status 1 with one line on
standard error, and nothing on standard output:

    tod check: not judged: a stored project

The root tells that it holds a project by a stored source cursor of a source other than `intake` and `triage`. A start admits
such a cursor for a project alone, and `Account` looks a delivery up under these two sources alone, so it can tell nothing of
another source's deliveries. The reason is the account's first, ahead of `a stored body`. It stands behind every end of the
word with one value. The record is still judged ahead of the lock, so a record that is refused ends at status 2 as before.
With one value the word prints on such a root what it prints on any other.

An outside reading at `ed2a3e7d515e` found why. On roots that hold two projects and were fed on the bare path, 193 of 194
lines that read `absent` named a delivery that the root holds. The bare path is the own path of a configured project that has
no path word, so each of those roots had one such project. Where each configured project has a path word, the gate refuses the
bare path, and with no configured project it is the ordinary intake. A path word is configuration alone, and no stored row
tells it. The account reads no project's source in any of the three. The account by project, a later ticket, lifts this end.

## A changed file ahead of a read's reason

The word keeps the answer of its reads as a value, makes the second look, and tells a reason of the reads behind it, as it
does with the walk's answer. A file that changes while the word reads can be what the read stumbles over, so the line names
the change. A reason is told where both looks agree.

## The ruling

The decision panel ruled on 30 December 2026 on the form as built at `f237283fb6a6`. It admits the three points as built:

1. a trace entry without its bytes refuses the root, as an operation does;
2. the two members stand directly behind `shared`;
3. the refusal has two classes of its own, `operation` and `trace`.

It also admits as built the three forms that the lead had ruled: the tasks that a refusal by `receipt` or by `shared` names,
the end of a record on a root that holds a project, and a changed file told ahead of a read's reason. No line of the code
changes for the ruling. The form returns to the panel where a killed root, an image or a sound copy gains a refusal in the
host rows, the readings of kept roots that box 10 of issue 653 asks for.

## What the operator does at the new end

A refusal by `operation` or by `trace` says that a stored row names a hash that the file of its own compartment does not hold,
or that this compartment has no file. It does not say how the root came to that state. The measured cause is a copy taken under
a running service. Such a copy is discarded as point 5 of `docs/runbook/a-copy-of-the-data-directory.md` has it, whatever a
start does on it. A compartment's file of an earlier moment and a compartment's log that was cut short end the same way. So
does a sound copy of a stopped root that lacks the payload already, and a further copy of that root ends so again: it comes to
"Any other end" behind the word, on that page and in `docs/runbook/a-start-refused-by-the-word-rows.md`, and is kept and handed
over as each page has it. Where point 4 of the page of a copy keeps a new root's directory as one that a start may have run on,
that holds as well, with its stop, its mark and its keeping.

*An only copy that ends at `class=trace`.* The line itself says `operations_unheld=0`: no operation lacks its payload, so the
root is not in the state that a start does not heal. No byte of the copy is removed. The copy goes to whoever owns the
deployment, with the line, and a start is tried on a duplicate of it alone. Point 5 of the page of a copy says "Lay it nowhere,
start it nowhere" of every copy taken under a running service, an only one too. By the ruling this paragraph is the exception.
The word bars no start: it ends with a line and a status, and a start reads neither.

The end is a refusal and no softer line. Both runbook pages read the good end as status 0 with one line that opens with
`check records=whole` and holds `serves=1`. A pass line with `traces_unheld` above 0 would meet that to the letter and lead on
to a start with the loss unread.

This change edits no runbook page. These lines of the two pages are a row for a later ticket of theirs:

- the new end, and point 5 of the page of a copy, which makes no exception for an only copy that ends at `class=trace`;
- the sentence that the word compares no payload of a record other than an event, on both;
- the sentence that a delivery of a project's path reads `absent`: the word ends there as `not judged: a stored project`;
- what the good end says: the list behind "the good end also says three things" in the page of a start, and "each stored
  event's payload, each stored cursor and each receipt of an operation confirmed to `private`" in the page of a copy. The good
  end also says that the file of the row's own compartment holds the hash of each stored operation's payload, in every state,
  and of each trace entry's stored bytes;
- "the three reads below were not made", on both. The word makes four.

## The cases

They stand in `crates/tod/tests/serve.rs`, in the module `across_the_stores_and_the_sink`, over the built binary. Each run of
the word compares every entry of the case's directory ahead of it and behind it, and under the tracer it leaves out the lengths
and the times of directories. `Root::passes` and `Root::lacks` hold the two counts against those that the adapters read on a
copy of the root.

| Case | What it holds |
|---|---|
| `an_operation_whose_payload_its_compartment_s_file_lacks_is_refused` | an earlier compartment's file beside a later record store, with the operation dispatched and confirmed; the payload in the log alone, which passes; that log cut short of the commit |
| `an_operation_is_read_in_each_state` | each of the five states alone, and five operations on one payload |
| `each_row_is_read_against_the_file_of_its_own_compartment` | an operation of another compartment whose bytes stand in the root's own file alone, with no file of its own and beside one that lacks them; a trace entry of each of the two compartments whose bytes stand in the other's file alone |
| `each_row_of_a_cancelled_task_is_read_in_its_own_compartment_and_counts` | an operation and a trace entry of a cancelled task, both of another compartment than the task's, on a hash that an event of the task's compartment names and that this compartment's file holds; an entry on the blob of no bytes; both counts from 1 and 1 to 2 and 2; the pass behind the last put |
| `a_commit_that_the_log_holds_in_part_brings_no_payload` | the commit of an operation's payload whole in the compartment's log, which passes; the log without that commit's last frame, where the page of the index that names the payload still stands, which is refused |
| `a_compartment_s_file_is_known_by_its_id_and_read_by_its_index` | a copy of one compartment's file under another's name, which is not judged; the index's page of an earlier moment under a later table, which is refused |
| `a_trace_entry_without_its_bytes_is_refused_and_a_fetchable_one_passes` | the service's own entries, of which one names stored bytes at the least; one and two entries on absent bytes; a fetchable one; both counts above 0 |
| `a_landed_end_keeps_its_line_beside_what_the_fourth_read_would_tell` | `payload`, `position`, `receipt`, `shared` and `not judged: a receipt`, each beside absent payloads, undecoded entries and a file of another layout; each of the three alone as the control; undecoded entries beside an absent payload and beside a file of another layout; that file beside an absent payload |
| `a_refusal_by_receipt_and_one_by_shared_each_name_the_task_that_they_count` | one id for each class; one task twice, where both counted operations are its own |
| `a_refusal_that_counts_three_operations_names_the_tasks_of_the_first_two` | two ids of three, for each class |
| `a_refusal_names_no_task_that_another_class_counts` | `lineless=1 shared=1` beside each of three classes: `receipt` names the task that it counts alone, and `position` and `payload` name none |
| `a_file_that_changes_during_a_read_is_told_ahead_of_what_the_read_found` | under the tracer: another directory laid at `blobs` while the word opens the compartment's file for the first read and for the fourth, once of another layout and once with no payload of the operation; the same directory from the start on, whose reason or class is told |
| `an_account_runs_on_no_root_that_the_fourth_read_refuses` | a record beside a refusal by `operation`, on a root that the account alone does not judge; no open of the spool beyond those of a run with no record |
| `an_account_runs_on_no_root_that_a_trace_entry_alone_refuses` | a record beside a refusal by `trace`, of one line that is done and with one that is absent; the same refusal on a root that the account alone does not judge |
| `a_record_on_a_root_that_holds_a_project_is_not_judged` | a project with no delivery; a line held under the project's source, one that is done and one of no delivery; no open of the spool beyond those of a run with no record; a refused record; the order beside the account's other reasons and beside a class; the triage pair with no project, which is judged |
| `a_record_beside_a_cursor_of_no_project_is_not_judged` | two cursors, one of a source that is no project's |
| `a_cursor_of_any_further_source_ends_a_record_behind_each_landed_class` | a cursor of the source `elsewhere`: its end ahead of the account's other reasons, and behind `payload`, `position`, `receipt` and `shared` |
| `a_root_that_holds_a_project_reads_as_any_whole_root_with_no_record` | the line of a whole root, with three cursors |

Two wrong builds are red by the case over the sources alone,
`the_word_keeps_the_order_of_its_steps_and_is_the_reader_s_one_caller_by_the_sources`: a torn root that goes on into the reads,
and a landed class told ahead of a changed file.

In `crates/tod/src/serve/across.rs`,
`an_unlisted_file_of_an_operation_s_compartment_ends_the_fourth_read_unopened` holds the list ahead of the read, an entry that
does not decode ahead of the list, a failed look at a compartment's name in the first read and in the fourth, and that a class
of the first read keeps the fourth from running. In `crates/tod/tests/serve_kill.rs`,
`the_word_check_passes_a_root_killed_at_a_claim_and_at_a_finished_pass` holds a killed root with frames in the logs of the
record store and of a compartment, and with a trace entry that names stored bytes. The harness of that file stores no
operation.

The landed rows that change: the line of a whole root in `a_whole_root_ends_at_status_0_with_the_engine_s_counts_and_moves_no_entry`
and in `Root::passes`; the ids behind `receipt` and `shared` in
`a_receipt_above_the_sink_s_whole_lines_or_on_two_operations_is_refused` and in
`receipts_are_numbers_a_part_line_alone_passes_and_the_first_class_is_named`; and the pinned step of
`the_word_keeps_the_order_of_its_steps_and_is_the_reader_s_one_caller_by_the_sources`. `Root::bare` puts the payload that the
made operations name.

## Limits

- The read tells a payload that is absent and no payload whose bytes differ. A hash that stands is no proof that a read
  answers its bytes.
- Bytes that a trace entry names as `Fetchable` are not read. Neither are the parts that a request's manifest lists beside its
  own blob, a note's `body`, a connection's `manifest` and `definition`, and a blob that the `evidence` of a claim or of a
  link names.
- Behind `tod cancel` of the operation's task the root stays refused. The operation stays stored as it was, and the word
  reads every state.
- A compartment that an event and another row both name is walked twice. The word holds one entry more for each distinct pair
  of a compartment and a hash of an operation or of a trace entry, and it decodes the body of every trace entry. Such an entry
  takes the bytes that entry 620 reckons for an event's, 56 to 112 in a large map, and stands from the walk to the fourth
  read. A model call stores several trace entries, so these can outnumber the events'. The entry of each receipt holds its
  operation's task too, and so does each operation that `receipt` or `shared` counts. Outside readings of the whole word, warm,
  at `f237283fb6a6` beside `85e779b3e27b`: 75 ms beside 53 on a root of 0.6 GB and 300 ms beside 245 on one of 114,104 rows,
  with 1.6 to 2.5 MB more of peak memory; on another host 0.49 s beside 0.34 s on 100,000 trace entries, with about 6 MiB more.
- No read of the word tells what the service says of an effect that is refused with `PayloadMissing`, a record store of an
  older life under positions of the spool that agree, or a sink of a later moment than the record store.
- A compartment's log can hold whole commits behind a frame that fails. The word reads a compartment through the log's valid
  frames, so it does not see those commits. With nothing lost ahead of that frame, and with each payload that a row names in
  what the word reads, the root passes. `tod status` and a start refuse it by
  `588-a-compartment-s-first-use-refuses-a-log-with-a-later-put-beh.md` where they open that compartment: the one of the root
  scope of `intake`, and the one of `triage` on a root that holds both sources. Entry 610 says the same of the record store's
  log. A lost write leaves the form in which a row names a payload of those commits. The word refuses that one too. No case
  lays either form for this word.
- The word calls whole the two roots of issue 598 that entry 620 names under its limits, which `tod status` and a start refuse.
  That is a row for a later ticket.
- A stored cursor beside `intake` and `triage` that is no project's reads as `a stored project` too. A start refuses such a
  root.
- A root whose spool holds a project's deliveries while its record store holds no project's cursor, as a copy of two moments
  can, holds no stored project. Its account passes over those rows of the spool, as before, so a line that names one of those
  deliveries reads `absent`.

## The sentences of landed entries that this change ends

Each stands whole in its own file, which keeps its bytes. What holds now stands behind it. *The new classes* are `operation`
and `trace`.

`610-the-word-check-judges-a-stopped-root-s-record-store-and-writ.md`:

- "No line holds a key or a path." A refusal by `receipt` or by `shared` holds the ids of at most two tasks, and a task's id
  is the key of its row.
- "A file that changed under the walk is told ahead of what the walk answered." It is, and it is told ahead of a reason of the
  four reads too.
- "For the word status 0 is an answer: the record store is whole." It also says that the four reads found none of the six
  classes.
- "A later ticket may add a member behind the last one." On a line with a record the two members stand ahead of entry 626's
  eleven.
- "Three cases change entries while the word stands at one of its calls, under a tracer (`stepped`)." Four do.

`620-the-word-check-reads-across-a-stopped-root-s-stores-and-its.md`:

- "`tod check <root>` now makes three reads behind its walk of the record store." It makes four.
- "It refuses a root where a stored event's payload is not held, a stored cursor stands apart from the spool's positions, or a
  receipt stands above the sink's whole lines or on two operations." It also refuses one where the payload of an operation or
  the stored bytes of a trace entry are not held.
- "Then the three reads run in the order payload, position, receipt, each to its end." The fourth read runs behind them, where
  they find no class.
- "Where one cannot judge, the word ends as not judged, ahead of any class." It does for the three reads, behind the second
  look: a file that changed is told first. A class of theirs is told ahead of a reason of the fourth read.
- "The second look at the files comes behind the last read." It comes behind the fourth read and the account, and ahead of
  what any of them tells.
- "`Stored::row` in `crates/tod/src/serve/across.rs` decodes the body of each event, source cursor and operation by
  `tod_core::records::decode` and keeps what the three reads compare." It decodes each trace entry too, and keeps what the
  four reads compare.
- "A body of those kinds that does not decode ends the word as not judged." For a trace entry it does so where the fourth
  read runs, behind the second look and each landed end of the walk and of the three reads, and ahead of the account.
- "Rows of other kinds are passed over." The kinds that `Stored::row` decodes are four, and it passes over the rest.
- "So ahead of the first read, behind the look at the spool and the sink, the word ends as `a file changed under the walk`
  where a main file that a read would open stands and the list lacks it." For the compartments of the fourth read the word
  looks behind the three reads, where they find no class.
- "The second look, the stamps of the record store's two open handles and the name `records` are compared behind the last of
  the three reads." They are compared behind the fourth.
- "A pass, on standard output at status 0, is the line of a whole root with eleven members behind its last:". Thirteen
  members stand behind it.
- "A refusal, on standard error at status 1, holds the eleven members with the counts as read and the first class of the table
  above whose count is above 0." That holds for the four landed classes, and `receipt` and `shared` name tasks behind the
  class. A refusal by one of the new classes holds thirteen members.
- "Not judged, on standard error at status 1, is `tod check: not judged: ` and the first of `a stored body`; `the spool or the sink`, or `a read failed: <kind>` where the look at the two fails; `a file changed under the walk` where a main file that a read would open stands and the list lacks it, or `a read failed: <kind>` where the look at such a name fails; `blobs: ` or `spool: ` with a reason of the reader or `page <n>`; `a receipt`; `sink: a read failed: <kind>`; and `a file changed under the walk` at the second look."
  The second look's end is told first. Behind `sink: ` stand the fourth read's four: `a stored body` for a trace entry,
  `a file changed under the walk` for a file that the list lacks, `a read failed: <kind>` where the look at such a name
  fails, and `blobs: ` with a reason.
- "No line holds a key, a hash, a path, a source's name or an engine's message." A refusal by `receipt` or by `shared` holds
  the ids of at most two tasks. The rest holds.
- "The word's function calls the three reads once, and nothing else calls them." It calls the four in that one call.
- "Each made root is copied, and the five members that a pass holds at 0 equal the counts that the case takes on the copy
  through the adapters." Seven members do.
- "The word's own lines for `the schema page`, `the log` and `page size <n>` of a compartment or the spool have no case, and
  neither has a file that changes while the word reads."
  `a_file_that_changes_during_a_read_is_told_ahead_of_what_the_read_found` changes a file while the word reads.
- "They tell no payload of a record other than an event." The fourth read tells the absent payload of an operation and of a
  trace entry. "A hash that stands is no proof that a read answers its bytes." stays.
- "The word holds in memory one entry for each distinct pair of a compartment and a payload hash of an event, one for each
  receipt and one for each cursor." It also holds one for each distinct pair of a compartment and a hash of an operation or of
  a trace entry.
- "The three reads lengthen the time that the word holds the lock." The fourth does so too.
- "For the three reads it opens the main file and the log of the spool and of each compartment that an event names once more,
  and the sink, in the same way." For the fourth it opens those of each compartment that an operation or a trace entry names.
- "It holds it for the three reads as well." It holds the lock for the fourth too.
- "It reads all of them again, behind the last of the three reads." It reads them behind the fourth read and the account.
- "The row of a whole root, "`check records=whole pages=<n> frames=<n> rows=<n> indexes=14`", has eleven members more, and a
  refusal by one of the three reads is a further end at status 1." The row has thirteen members more, and a refusal by the
  fourth read is a further end at status 1.
- "It refuses a root that lacks the file of an event's compartment, and does not judge one that lacks the spool or the sink
  alone." It also refuses one that lacks the file of an operation's or of a trace entry's compartment.
- "A main file that the list lacks is told ahead of the three reads too, and a change between the two looks is told behind
  their reasons." For the compartments of the fourth read that file is told behind the three. A change between the two looks
  is told ahead of every read's reason.
- "The word looks at the answer ahead of the second look to decide whether the three reads run, and a reason of theirs ends the
  word there." It keeps the reason and tells it behind the second look.
- "It holds for a compartment that no event names, and for an index file. For the spool of a root that serves and for each
  compartment that an event names, `read_cells` tells a page size that it does not take, a log that `walk` does not read and a
  failed read." It tells them for each compartment that an operation or a trace entry names too, where the fourth read runs.
- "It reads the trees `base` and `source` of the spool, and the table `meta` and the index of the hashes of each compartment
  that an event names." It reads those two of each compartment that an operation or a trace entry names too.
- "It also says that the three reads found none of the four classes." The four reads found none of the six classes.
- "And a root of one of the four classes." And of one of the new classes.
- "It walks the log of the spool, and of each compartment that an event names, twice as well." It walks the log of a
  compartment once more for the fourth read, so three times where an event names that compartment too.
- "It also guards what the three reads compare." And what the fourth reads.
- "Status 0 of `tod check` says that the hash of each stored event's payload stands in its compartment's file." It says so of
  each stored operation's payload and of each trace entry's stored bytes too.

"A later ticket may add a member behind `shared`, on both lines, and changes none that stands." stands, and this change uses
it.

`626-the-word-check-accounts-for-a-sender-s-record-of-its-deliver.md`:

- "With one value it runs and prints as before, to the byte." With one value the line of a whole root has the two members
  more, a refusal by `receipt` or by `shared` names tasks, and the fourth read brings ends of its own.
- "Behind the pass of `tod check <root>` each line takes one of nine classes, and status 0 says that every line is `done`." On
  a root that holds a project no line takes a class.
- "The word runs as entries 610 and 620 state it to the end of the second look, and each end of theirs that is no pass keeps
  its status and its line with nothing on standard output." It runs as this file states it. The refusals by `receipt` and by
  `shared` name tasks, and a file that changed is told ahead of a read's reason. Each other landed end keeps its status and
  its line.
- "No line holds an id, a hash, a feed or a path." With a record too, a refusal by `receipt` or by `shared` holds the ids of at
  most two tasks. No line holds a delivery's id.
- "A row of any source that the constructors take, a project's among them, passes." It passes on a root with no stored
  project. On a root with one the account reads no row of the spool.
- "Where the root serves and the three reads find no refusal, the account opens the spool's main file and its log beneath the
  lock's descriptor, as the second read does, ahead of the second look at the files." It does so where the four reads find
  none and the root holds no project.
- "Where every line is `done`, at status 0 on standard output, the line of a whole root with eleven members behind its last:".
  The line of a whole root ends with `operations_unheld=0 traces_unheld=0` ahead of these eleven.
- "Not judged, on standard error at status 1, is `tod check: not judged: ` and the first of:". `a stored project` stands ahead
  of the three.
- "The account reads no project's source. A delivery that was posted on a project's path reads `absent`, until a ticket behind
  this one and issue 606 brings the account by project." The bare path too is a project's own where a configured project has no
  path word. No such line reads `absent` on a root with a stored project from this change on: the word does not judge the
  record. The account by project, a later ticket, lifts this refusal.
- "Eleven members stand behind `shared` with a record, on the line of a whole root alone." The two members of this change stand
  behind `shared`, on the line of a whole root and on the fourth read's refusal, and the eleven follow them.
- "The refusal's line and each line of a call with one value gain none." The line of a whole root gains the two members with
  one value as well.
- "A later ticket may add a member behind `done`, on both lines of the account, and changes none that stands." The two members
  stand ahead of `ids`, on the line of a whole root and on the fourth read's refusal. No member that stands changes.
- "`Stored::row` passes them over." It reads trace entries, and passes over the other kinds.
- The row of `an_account_that_cannot_judge_ends_with_its_reason_and_no_line`: "each reason of the account beside a control, and
  the order of the three". `a_record_on_a_root_that_holds_a_project_is_not_judged` holds the fourth, ahead of the three.
- "The others have none still." A file that changes while the word reads has a case.
- "With a record the account's three reasons stand behind the last of them." Its four reasons do.

## What waits

- The account by project.
- A line that pairs a task's id with its scope or its project.
- The lines of the two runbook pages that "What the operator does at the new end" lists, and a play of the new end.
- A read of the bytes behind a hash that stands.
