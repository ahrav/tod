# The replacement word `tod replace-spool`

## The state

`tod status <data>` on a stopped root prints a line that opens with `spool source=intake` and holds `range=low` or
`range=ended` (`range`, `crates/tod/src/serve/status.rs`): the spool's positions run out, and at `ended` every post that is
stored under that source is refused (`EXHAUSTED`, `crates/tod-intake-spool/src/lib.rs`). Each source has a range of its
own. On a root that holds projects a line `spool source=<label> ... project=<name>` can read `range=low` or `range=ended`
while the line of `intake` reads `range=open`, and at `ended` every bundle on that project's path is refused.
So can the line `spool source=triage` of a configured root (since issue 729's change): at `ended` its bundles are refused.
`tod replace-spool <data>` puts a new spool in place. This file is for the word's ends at status 1 or 3, each with one line
`tod replace-spool: <text>` on standard error, and for a name `spool-next-<ms>` left under `<data>`. `<ms>` is the time of
a word in milliseconds.

**An empty 503 does not identify the cause.** `unappended` returns the same empty 503 for every append error
(`crates/tod/src/serve/endpoints/intake.rs`), including an exhausted range. A healthy service with a stale source and
`unread` above 0 has a backlog; those readings do not establish a size limit or a blocking reader. Use the stopped
root's `range` reading above to identify exhausted positions.

**From the build of decision file 788 on, no outside program reads the record store of a running root.** The service
holds `<data>/records/store.db` for itself, so the host's `sqlite3` beside it is answered `database is locked`, for a read
too, and no transaction outside the service holds the record log. Read a running root by `GET /v1/health` and
the operator's `status`, which answer in its place. The next paragraph is for a build ahead of it.

In the measured size-limit case, a known read transaction held the record log. What tells such a hold:
`<data>/records/store.db-wal` stands at 256 MiB (268,435,456 bytes, or a little above) from look to look, while `pending`
of the health document (`GET /v1/health`) stands still and its `host_ms` ages. The document's `sources` lists `intake`
alone, and on a configured service `triage` and `intake`. On a root that holds projects a last member, `projects`, holds
one entry for each, with its `pending`, `unread` and failed append. The operator's `status` holds these figures in two
lines, which the project's label joins: `pending` in the line that opens with `source=<label>` and names no project, and
`unread`, `range` and the failed append in the line `spool source=<label> ... project=<name>`. `range` stands in that
`spool` line alone, for `triage` in `spool source=triage`. If the same transaction is confirmed
in the reader's own session, or you can name the engine that holds the read in another way, end that engine's process by
*End* of `README.md`: its session neither finishes the transaction nor quits. That end gives
the log back (measured). Then check that posts resume and `unread` drains. A successful drain needs
no replacement. With root's rights `fuser -v <data>/records/store.db` names each process with the file open, including
the service, and not
the one that holds the read: where you cannot name that one, stop. Without independent confirmation, stop rather than end
a process or replace a spool on the strength of the 503 alone.

Read the document's age, by that `host_ms`, beside the log's size and not alone: the age grows during a provider call
with no fault too (15.2 s in one outside play at `ea7c52eec9b6`). Under a failed append a project's entry of `projects`
reads `unreadable` while its source line reads `state=quiet` with no event pending. Start the unit with every stored
project in `TOD_PROJECTS`. Where one is left out and holds an unread delivery, the word ends at the line of step 2 on
deliveries of a source that are not acknowledged. That line's act is to start the unit, and the start is then refused by
`TOD_PROJECTS`. With every stored project set the delivery is worked, and the word then passes (an outside play).

## Set the name

    data=$(realpath -e "<root>/var/tod/data") && test -d "$data/records" && echo "$data"

Good end: status 0 with the path. Any other end: the path is wrong; correct it and run the command again. `README.md`
says how to read `<root>` and `<data>`.

## 1. Stop every program that opens the spool

On a configured root that still serves read in the deployment's record first whether the deployment has a front.

- **It has one:** take "The front's names", "The pause" and "The sign" of point 2 of `a-deploy-of-a-new-build.md`, in this order,
  and write your pause's `paused_at_ms` down. A `range=` or an `append_failure_kind=` that brought you to this page is no bad
  end of the first of the three. Status 3 with `no front is named for it` does not say that the deployment has no front: correct the
  names by its entry there, and say the pause again.
- **The record says that it has none:** say no pause here. A stop inside a call can then charge the whole reservation, and the
  pause comes below the table of step 2.
- **The record does not say:** stop, and leave the unit as it runs.

At each stop of this page hand over that your pause stands. On a configured root write the `append_failure_kind` of `triage` in the
health document down now, since no service runs behind this step.
Stop the unit by step 1 of `a-start-refused-by-the-word-rows.md`, and then, by the read below and quitting none ahead of it, each other program that opens
`<data>/spool`. The service's lease (step 3 of that file) does not bind a program that opens the spool by its path: while
the word runs on a spool with range left, such a writer can be answered a position for a delivery that then stands unread
in the retired spool (measured). So keep each retired spool, `spool-retired-<ms>`, until a word or a rule of the binary
reads what it holds. Allow space for each retained spool at its actual size and for the new live spool. Replacement
renames the old spool without resizing it (`exchanged`, `crates/tod/src/serve/replace.rs`). The space measurement below
used a previously full spool; it does not give a fixed cost per replacement.

Run this read with root's rights, since without them it named no process beside a running service (measured), and status 1
is then no good end:

    fuser -v "$data" "${data:?}/spool" "$data/spool/spool.db" "$data/spool/spool.lock"

Good end: status 1, and no process is named (*the read of the holders*, `README.md`, which gives the two commands that
read the unit's main process without root's rights), or status 0 with the row of a mount point at `<data>` alone: the word moves names below it. Status 0
with a process and no mount point at `<data>/spool`: end it by *End* of `README.md`, and run the command again. At such a mount point, and at a line that a name does not
exist, stop.

Behind that good end, where `tod status` read `range=open` on each `spool` line, that of `intake`, that of `triage` on a configured
root and each project's, the word has not run in this recovery and no
name `spool-next-<ms>` stands, the root is outside this page: do not run the word, and start the unit by step 7 of
`a-start-refused-by-the-word-rows.md`, with its two reads (played with no configuration; the row "The pages played again" of
that file), and lift your own pause behind it, as below the table of step 2. The word is no guard here: it ends at its line on
the whole range only where no position of any source is spent (`judged`, `crates/tod/src/serve/replace.rs`). Where one is, it
retires the spool and lays a new one at status 0 (played on both kinds of root). At `range=low` or `range=ended` on one of these
lines go on with step 2. At `range=-` no range was read: stop. A configured root with no line `spool source=triage`, as by a build
ahead of issue 729's change, leaves that range unread, which is no ground for the word either. There, where
bundles under `triage` alone are answered 503 with no byte, stop, and hand that over with the `append_failure_kind` of `triage`
that you wrote down ahead of the stop. The word reads `triage` too, so on a drained root whoever owns the deployment can
rule it the cure.

## 2. The word

    tod replace-spool "$data"

The word takes the lease itself, so run it without `flock`. Good end: status 0 with one line on standard output that opens
with `spool source=intake` and holds `retired=spool-retired-<ms> found=<list>`. On a root that holds projects one further
line for each opens with `spool source=<label>` and ends with `project=<name>`. `found=` lists the names under `<data>`
that opened with `spool-` ahead of the word, and an empty list prints as `found=-`. Read each `spool-next-<ms>` in it by
step 3. Then start the unit by step 7 of `a-start-refused-by-the-word-rows.md`; at a refused start, stop. Where `found=`
held a `spool-next-<ms>`, return here after the health check. Where it held none, the procedure ends at the health check,
or behind it at the lift of your own pause (below the table), and nothing is left to remove. Spool replacement creates no
recovery copies and does not use the restore cleanup instructions.

At status 1 or 3, find the text here and do its act. The texts of `judged`, `replaced` and `exchanged`
(`crates/tod/src/serve/replace.rs`) end with ` found=<list>`. From ticket 623 on
(`docs/decisions/623-a-refused-start-or-word-keeps-each-store-s-main-file-and-log.md`), at status 1 by the line
`<n> deliveries of the spool are not acknowledged ...`, `deliveries of the spool's source <source> are not acknowledged ...`,
`the spool's whole range is left ...` or `an entry stands at spool-retired-<ms> ...` the word has changed no main file and
no log that holds bytes. An index can change. An earlier build has copied each log into its main file by then, and no
stored row is lost by that. This rests on the cases of `crates/tod/tests/start/refused_root.rs` and was not played on a
host.

| Status | Text behind `tod replace-spool: ` | Place | Act |
|---|---|---|---|
| 3 | `the root is not stopped: another process holds its lease` | `main`, `crates/tod/src/main.rs` | With root's rights `fuser -v "$data"` names the holder; without them read the unit's main process by the two commands of `README.md`. Where it is the unit's main process, take step 1 of this page again, its pause first. End any other one by *End* of `README.md`. Then run the word again. |
| 1 | `<n> deliveries of the spool are not acknowledged (acknowledged=<acked> last=<last>); start the service, stop it once it has taken the spool in and tod status reads unread=0, and say the word again` | `judged` | On a configured root take the pause below this table first. Start the unit and read it as started healthy (step 7 of `a-start-refused-by-the-word-rows.md`), stop it by step 1 of that file, and read `unread=0` in the line `spool source=intake` of `env -u TOD_FRONT_FOR tod status "$data"`, on a configured root in each `spool` line, since that start takes in every source. At another count, start it again. At 0, run the word again. |
| 1 | `deliveries of the spool's source <source> are not acknowledged (acknowledged=<acked> last=<last>); run the configured service to acknowledge the deliveries, stop it, and retry replace-spool`, where `<source>` is `triage`, or a project's label with ` project=<name>` behind `last=<last>` | `judged` | Take the pause below this table first. Note `acknowledged` for the source that the line names, and keep one note for each source that a word of this act names. Start the unit and read it as started healthy (step 7 of `a-start-refused-by-the-word-rows.md`), stop it by step 1 of that file, take step 1 again, and run the word again. The word's answer is the end: this act is done when the word no longer prints this text. At this text again with a higher `acknowledged` than that source's note, or with a source that has no note, write the figure down and take the act again. At the same `acknowledged` as that source's note, stop. `last` less `acknowledged` does not show progress, since posts and, under `triage`, job results raise `last` while the unit runs. For the same reason this text can come again behind each stop while senders post. Where you can, ask the senders to keep new posts for a later send ahead of the stop. Between two words the `unread` of a source stands on its line of `env -u TOD_FRONT_FOR tod status "$data"`, `spool source=triage` (since issue 729's change) or `spool source=<label> ... project=<name>`, and `unread=0` there does not prove the acknowledgement. The line of `intake` says nothing about this text. The text itself rests on the cases `the_spool_word_asks_its_drain_of_both_sources` (`crates/tod/tests/start/root.rs`) and `replace_spool_refused_by_an_unacknowledged_delivery_of_a_project_keeps_each_file` (`crates/tod/tests/start/refused_root.rs`). The act was played once, on a made root with no unit (the last row of this page). |
| 1 | `the spool's whole range is left (left=<n>); nothing is to replace` | `judged` | None: the spool is new. Read a name in `found=` by step 3, then start the unit. Do not run the word again. |
| 1 | `the stores did not open: spool: <data>/spool: hold the live spool failed with code 0` | `LIVE`, `crates/tod-intake-spool/src/lib.rs` | A program holds the spool's lock, and no name was made. End the program, which the command of step 1 names. Run the word again. At a start this line has a second cause, an absent `spool/spool.lock`: `a-start-refused-by-the-word-rows.md` gives it with its remedy under "The line of a refusal" of step 5. The replacement word was not run on such a root. |
| 1 | `the stores did not open: spool: <data>/spool: read the application id, the layout number and the base failed with code 5` | `CHECK`, `crates/tod-intake-spool/src/lib.rs` | A program holds `spool.db` open beside a spool's log that holds bytes, on a host that proves no lease. No name was made. End the program, and run the word again only behind the good end of step 1. This row rests on a case of the spool's adapter and was not played on a host. |
| 1 | a line that opens with `the stores did not open: ` and holds `whole commits stand in this compartment's log behind a frame that fails`, `whole commits stand in the spool's log behind a frame that fails`, `whole commits stand in the store's log behind a frame that fails` or `does not stand as it was written`, or that ends with `the stored cursor <n> stands past the last position <m>` | `LATER_COMMIT`, `crates/tod-blob-fs/src/write.rs`; `CommitsBehindFailingFrame`, `crates/tod-intake-spool/src/error.rs` and `crates/tod-store-sqlite/src/error.rs`; `NOT_AS_WRITTEN`, `crates/tod-blob-fs/src/write.rs`; `FirstBlockNotAsWritten`, `crates/tod-intake-spool/src/error.rs` and `crates/tod-store-sqlite/src/error.rs`; `first_steps`, `crates/tod/src/serve/setup.rs` | No name was made. Do not run the word again: take "Three lines end at the copy aside" of `a-start-refused-by-the-word-rows.md`, which ends there. This row rests on cases of `crates/tod/tests/serve.rs` and was not played on a host. At the texts on the spool's log and on the store's log no name `spool-next-<ms>` was made, since the word is refused ahead of the exchange; at this word the one on the spool's log stands in `a_spool_log_with_answered_appends_behind_a_failing_frame_keeps_each_file_of_the_root` (`crates/tod/tests/start/refused_root.rs`), and the one on the store's log is read in the code alone. |
| 1 | `the stores did not open: stores: <file>: no sole lease stood on <file> or its log`, with `spool: ` for `stores: ` where the file is the spool's | `stores::Error::Held`, `crates/tod/src/stores.rs` | The word takes this lease only where the file's log stands with bytes (`drop_logs`, `crates/tod/src/stores.rs`), and a program has that file or its log open. No name was made. With no log, or an empty one, a program that holds the main file open does not stop the word; beside no log it ran to status 0 (measured). From the build of decision file 788 on that holds for a program that has the file open and has read nothing by the engine: one that has read `records/store.db` by the engine stops the word behind 5 s, with a log or with none, at `set synchronous to FULL failed: busy error, code 5`, and `a-start-refused-by-the-word-rows.md` gives the act under that line. Read the holders with root's rights, with `<data>/spool/spool.db` as `<file>` where no line named one (typed so in a play with no root's rights): `fuser -v "<file>" "<file>-wal"`. Substitute the reported path in both places, keeping the quotes. End the holder by *End* of `README.md`. Then run the word again. |
| 1 | `the stores did not open: stores: <data>/records/store.db: the main file and its log are not of one life (rows); lay the whole directory of one copy`, or the same with another file or `cover` in its places, or with `(index): ` or `(tail): ` and the longer text of that word behind `are not of one life ` | `stores::Error::Told`, `crates/tod/src/stores.rs` | Take `a-start-refused-by-the-word-rows.md` to its end. Then begin here again at step 1. |
| 1 | `the stores did not open: stores: <data>: the record store's adapter refused the store: run the pending layout steps failed: other error, code 0` | `validate`, `crates/tod-store-sqlite/src/lib.rs` | An older binary left the store short of a layout step, which the word refuses and a start runs. No name was made. Start the unit once and read it as started healthy (step 7 of `a-start-refused-by-the-word-rows.md`), stop it by step 1 of that file, and run the word again. At the same line again, stop. This row rests on the landed case `a_word_over_a_store_one_layout_step_short_is_refused_and_a_start_runs_the_step` (`crates/tod/tests/serve.rs`) and was not played on a host. |
| 1 | `no exchange; the replacement stands unused at spool-next-<ms>: another open handle holds the spool` | `exchanged` | Take step 1 again, and keep every other program off the spool. Run the word again: its answer is the one that step 3 reads. |
| 1 | `the library made no replacement at spool-next-<ms>: begin the write failed with code 5` | `replaced`, `crates/tod/src/serve/replace.rs` | It made no name `spool-next-<ms>` and exchanged none: a read failed at the first judgment and passed at the second. Run the word again once. At the same line again, stop (the case `a_word_whose_first_judgment_refused_exchanges_no_spool_whose_log_stands` of `crates/tod/tests/start/refused_root.rs`; not played on a host). |

**The pause of a configured root.** A start takes the deliveries in and begins their sessions: with no pause one start began
five (an outside run). A stop inside a call can then charge a whole reservation. Two rows above start the unit over such deliveries:
`<n> deliveries of the spool are not acknowledged`, which is of `intake`, and `deliveries of the spool's source <source> are not
acknowledged`, of `triage` or a project. The word judges `intake` first, so a root with deliveries under both meets that row first.
Where no pause was said ahead of the stop of
step 1, say this once on the stopped root, ahead of the start of either row:

    env -u TOD_FRONT_FOR tod pause "${data:?}"

Good end: status 0 with `paused=yes`, and a `paused_at_ms` equal to the `at_ms` of the same line. Write it down: this pause is
yours. At any other answer go by "The pause" in point 2 of `a-deploy-of-a-new-build.md`, with `env -u TOD_FRONT_FOR` ahead of each
word. A pause of someone else is theirs to end. A paused service takes the deliveries in, acknowledges them and begins no session
(played). Behind the last healthy start of this page, that of step 1 and that of the whole range among them, lift your own
pause. Where the deployment's record gives a front with its three values say `tod resume "${data:?}"` beside the service, with the
names set as in step 1: status 3 with `no front is named for it` asks for them here too. Else, a silent record too, stop the unit by step 1 of
`a-start-refused-by-the-word-rows.md`, say the command above with `resume` for `pause`, and start the unit by step 7 there.
Good end: status 0 with `paused=no`. At any other end of the resume, stop.

Three rows end the program that a read names: those of `another process holds its lease`,
`hold the live spool failed with code 0` and `no sole lease stood`. A failed read is not evidence that a holder has ended.
Stop on a shell error, insufficient rights or an unexplained diagnostic. `README.md` gives the exception for a confirmed
absent log. Where the read completed with root's rights and names no process, run the word again once, and at the same
line again stop (not played).
These and the row of `the layout number and the base failed with code 5` end it by *End* of `README.md`.

At any other line that left a name `spool-next-<ms>`, take step 3 once. At a second such line, and at one that left no name,
stop, and read the line in `docs/decisions/491-tod-replace-spool-replaces-a-drained-spool-on-a-stopped-root.md`; in
`docs/decisions/605-a-project-is-a-scope-and-a-source-cursor-below-the-triage-ro.md` where it names `TOD_PROJECTS`, also
where it names `triage` beside it; in
`docs/decisions/550-a-service-configured-for-the-agent-holds-two-sources-and-ano.md` where it names `triage` alone; or in
`docs/decisions/606-one-intake-path-a-project-behind-the-gate-and-the-path-alone.md` where it names a project's label or
the stored projects.

## 3. A name `spool-next-<ms>`

The name is an unused replacement or the old spool, and the names of its files do not tell which (measured). The only
tell is the answer of one word that runs at once behind the word that left the name, or that was killed, and ahead of any
start. So where a word ended with this name left, or was killed, run the word again at once, and read
that one answer. Where the word that brought you here was already that second one, its answer is the one, and no
further word tells the name. A start between the two words tells nothing of it. Take the first row that fits:

| The answer | The name is | Act |
|---|---|---|
| any, where a start ran first or may have, or a further word ran between | not known | Keep it, as a retired spool is kept. |
| status 0, with the name in `found=` | an unused replacement | Behind the next start that reads healthy, remove it by the command below. |
| status 1, `the spool's whole range is left ...` | the old spool | Keep it, as a retired spool is kept. |
| any other | not known | Keep it, as a retired spool is kept. |

    ms="<the digits of the name>" && test -d "${data:?}/spool-next-${ms:?}" && rm -r -- "$data/spool-next-$ms"

The command builds the name itself, since the name cut short to `spool` is the live spool. Good end: status 0. At any
other end, keep the directory. The test and both ends of the command are measured, and its operand as worded is not.

An unused replacement that is kept costs its few small files. An old spool that is removed with a delivery unread costs
an answered arrival. Behind status 0, and behind the line on the whole range, start the unit as step 2 says; behind any
other answer, do the act that step 2 gives for it.

## What was measured

Each row but "Old work in the health document" is an outside measurement of 24 or 25 December 2026 on the default branch,
at `7ca134c7b9d6` where the row names
no other commit: one host, one file system (XFS), `flock` of util-linux 2.37.4. In a row with no overlay the service ran as
the measurement's own child process over that commit's code, and `tod status` and the replacement word ran by that
commit's built binary. At `7ca134c7b9d6` its sha256 opens `ef96edd4` in the rows whose outside records name that sum,
those of 24 December and of the night of 25 December. *The second build* is a further build of `7ca134c7b9d6` in a clone
of its own, whose sha256 opens `b5f71619`; a bullet names it where its rows ran by it.

- **The lines (step 2).** Five refusal lines were met once each: the held lease, the deliveries not acknowledged, the whole
  range left, the spool's held lock and the handle that stops the exchange. At the four that have an act, that act brought
  the word to status 0. At `7be82d48` the line on the sole lease was met in two rows, one run each, by the host's `sqlite3`
  3.40.0 holding the spool's main file open: no name changed, and the start behind it read healthy. In a later outside play, on a
  killed root of a configured service whose worker had tasks waiting: the act of the line on a source's deliveries that
  are not acknowledged. One start finished the tasks and came to rest. Behind its stop the word ended at status 0, and
  each of 36 confirmed operations stood as one line of the sink.
- **A writer with no lease (step 1).** At `8508533e` a writer that opened the spool behind the word's look and held its
  handle across the exchange was answered a position in 5 of 5 tries on a spool with range left, and each of the five
  deliveries stood unread in the retired spool. With the old spool at its range's end the same append was refused, 1 of 1.
  This is no rate: a tracer widened the time between the look and the exchange to about 300 ms, and with no tracer that
  time read 25 to 37 microseconds.
- **The left-over name (step 3).** Two answers held for a word run ahead of any start: status 0 with the name in `found=`,
  and status 1 with the line on the whole range. Behind a start that took arrivals, the word ended at status 0 and named
  either kind in `found=`. At `8508533e` a killed word left
  under `spool-next-<ms>`, by the place of the kill: the lock file alone, 1 run; the main file and the lock file of a
  replacement, 1 run, and 3 runs of a whole one killed ahead of the exchange; all four names of an unused replacement, 3
  runs; all four names of the old spool with a log of 0 bytes, 2 runs. Read later on a root with projects, twice on one
  host: step 3 held in each of 177 answers of 59 calls, and the measurement above came out the same at 45 places, 135 of
  135. Not read: a start that takes no arrival, an old spool with a delivery unread, a loss of power.
- **The measured size-limit case.** One row on `7ca134c7b9d6`, and one on that base with a patch from ticket 223. The
  patch is the production diff of that ticket's open pull request at its head `e10b81d8`, laid by `git apply`: 24,755
  bytes, sha256 opening `b8813c70`. The later head `b365e9ec` holds the same production lines. The row's binary is a
  release build in a clone and target directory of its own, with one constant of the diff, the client program's path, at
  a stand-in. Its sha256 opens `827085cb`. It is the second of the two forms in "What was measured" of
  `a-start-refused-by-the-word-rows.md`; this file has no row of the first. A row of this file that names no overlay
  and no other commit ran on `7ca134c7b9d6` itself.
  16,367 posts of 1 MiB filled the spool to its budget. Then every post of any size was answered 503 with no byte, 700 of
  700 small posts on the second form and 300 of 300 on `7ca134c7b9d6` itself, each inside 6 ms. One second behind the
  reader's end posts were answered 202 again, 600 of 600, and 29,167 of 29,167 keys were handled in each row. The spool's
  file kept its size behind the drain, about 17.18 GB with `unread` 0. The one look at the document between the last 503
  and the first 202 read `append_failure_kind` `unavailable` with an age of 502 ms behind 41 s of refusals, and 473 of 474
  looks read no failed append.
- **The end of a held read.** The reader was the host's own `sqlite3`. Ending it by TERM, and in a second row by KILL,
  gave the record store's log back inside the same second, and every answered key was handled, 12,000 of 12,000 in each
  row. Both rows ran on `7ca134c7b9d6` unchanged, with the service as the measurement's own child and the second build
  (`b5f71619`).
- **The lines played at the head.** The play at `1c90686e` of "What was measured" of
  `a-start-refused-by-the-word-rows.md`, on the host and by the build that its bullet names, one run a row. It reached all
  seven lines that the table of step 2 held then, and the row on the pending layout steps came later. Behind the act of
  each of the six that have one the word ended at status 0, and
  behind the word, as behind the line on the whole range, the start read healthy. The row of `are not of one life` had no
  longer text of `index` or `tail` then, so the play met neither.

  - The held lease: `fuser` without root's rights named no process, and the holder was the unit's main process, which
    `MainPID` and `lslocks -p` told.
  - The line on the sole lease: a shell of the host's `sqlite3` had left `store.db-wal` with 8,272 bytes and held both
    files open. With `store.db` held open by another program and no log beside it, the word ran to status 0 and replaced
    the spool. An empty log was not played.
  - The exchange that a handle stopped: the word run again named the left-over in `found=`. Behind a healthy start the
    command of step 3 ended at status 1 with no digits given and removed nothing, and with them it removed the left-over
    at status 0. The operand of `rm` was typed there as the recorded absolute path, so the operand as worded is not
    measured.

  No read of the holders ran with root's rights.
- **The cost in space (step 1).** One row on `7ca134c7b9d6` unchanged, with the service as the measurement's own child and
  the word by the second build (`b5f71619`), at rest behind a full drain: the word ended at status 0 inside 170 ms and left
  a new spool of 20,480 bytes. The old spool's file of 17.18 GB stood whole under the retired name, and the volume's used
  bytes fell by 43 MB. A start behind the word read healthy and took posts at once, and 29,267 of 29,267 answered keys
  were handled.
- **Old work in the health document.** Read later, at `c68eefe9b67e` on one host (aarch64, XFS), the service run by the
  measurement's scripts, four rows, one run a row, and no figure is a bound. `status` read `healthy` beside `old_work`
  `true` in 2,234 of 2,234 documents. 0 of 2,540 held an `old_work` other than `oldest_pending_age_ms` above
  `pending_after_ms`. Two of the four rows ran a build with a diff that touches no file under `crates/tod/src/serve`.
- **The word at `range=open`, and the pause (steps 1 and 2).** Played for this page on 30 December 2026 at `6841b20aeba6`, once each on
  made roots with no unit. On a fresh root the word ended at its line on the whole range. With one position spent, of `intake` or of
  `triage` alone, it replaced the spool. With a project's four unread deliveries the pause, a start that made no call, the stop and the word ended well.
  An outside operator played steps 1 and 2 at `32798ce13`, once, in units. On 31 December 2026 at `a1b2cbd183e5`, once each with no unit:
  with both lines at `range=open` and one position of `triage` spent the word replaced the spool. With two unread deliveries of `intake`
  and two of `triage` it named `intake`, and behind the pause, one start and one stop both lines read `unread=0` and the word ended well.
  A row of `triage` laid by hand read `range=low`, and `range=ended` at no position left. Not played: the branches of step 1, the lift.
