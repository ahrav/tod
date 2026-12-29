# The cursor is judged against the spool's last position ahead of the spool's open
Area: Intake spool

A start, `tod status` and `tod replace-spool` judge the stored cursor of each source, `intake` and then `triage`, against
that source's last position in the spool before they open the spool. This check leaves `spool.db`, its log and its index
as it finds them, and a word that it refuses opens no spool. This entry adds one public function to the spool's adapter
and one step to `judge_with` of `crates/tod/src/serve/setup.rs`. It widens entries
`367-a-refused-start-and-a-loop-s-fault-print-one-line-that-names.md`
and `369-a-start-compares-the-stored-cursor-with-the-spool-whole-and.md`, and one limit of
`482-a-start-refuses-a-store-whose-main-file-and-log-are-not-of-o.md`, each sentence quoted under "The landed
sentences".

## The read of the last position

`IntakeSpool::last_as_found(dir, source)` answers the `last` of the source's row, and the spool's base for a source with
no row: the position that `IntakeSpool::last` of a later open reads.

- It reads through the connection that the open's own check makes (`quiescent`, the body of `check_quiescent`). Beside a
  log that holds bytes that connection is in the exclusive locking mode, so the engine keeps the log's index in memory. It
  is set to query alone and holds its close checkpoint. Beside an absent or empty log it opens `spool.db` as an immutable
  file, to read alone.
- It runs the landed checks of that connection (`sound`, `fits` and `check`) ahead of its one query. Its errors are the
  landed ones: `NoSpoolFile`, `ApplicationId`, `Layout`, `Schema` and `Failed` with its step. A failed query, or a stored
  position under 1, is `Failed` at "read the source's positions".
- It writes no byte of the three files and syncs nothing.
- It checks no mode bit of the spool's directory or of `spool.db`, and a parent that is absent is `Failed` at "resolve the
  spool path", where the open answers `NoSpoolFile`. `judge_with` refuses a wrong mode of either path ahead of the call,
  and another caller checks the modes itself.

**The caller's duty.** The caller holds the lease of the data directory that contains `dir`. `last_as_found` takes
neither the lock of the spool's directory nor that of `spool.lock`, so the lease alone keeps another process of the
service from opening the spool between this read and the caller's own open. The run's comment check refused each wording of
these two sentences in the function's rustdoc, so they stand here in its place, as the like sentences of entry 455 do.

## The order

`judge_with` runs the step behind the stores' open and the check of the blob root's handle, and ahead of the spool's open:

1. It reads the cursor of `intake` and its scope and takes steps 2 and 3 on them, and then does the same for `triage`. An
   error on a lookup refuses the word with the reason `stores`, the records directory and the error's text before the
   spool opens. Where a source's cursor or scope is absent, or the pair does not identify a well-formed root, that source
   passes here, and the registration check behind the opens answers.
2. It reads the last position by `last_as_found`. A failed read refuses the word with the reason `spool`, the spool's
   directory and the error's text, the form of a failed open of the spool.
3. Where the cursor stands past that position it refuses the word with the reason `spool`, the spool's directory and the
   landed line, `the stored cursor <n> stands past the last position <m>`, which names no source. The spool is not opened.

The forward step of this ticket found by reading that the check covered `intake` alone, and the step behind it built the
check of `triage`.

`judge_with` in `setup.rs` and `registered_in` in `wire.rs` use `check_cursor` for the comparison and refusal.
The check in `registered_in` stays behind the opens. A build without that check still refused such a cursor behind the opens
with the reason `spool`, by the read of the deliveries under it. Each road of a word that judges a root passes
`judge_with`: a start, and `tod status` and `tod replace-spool` on a stopped root. `tod pause`, `tod resume` and `tod
cancel` open no spool and end as landed.

## Why

The spool's open empties its log. The landed order opened the spool, and only then compared the cursor with its last
position. Where the volume lost the spool's last append and the record store kept its delivery, the word ended at status 1
with the cursor's line, and the log that could show what stood there held 0 bytes. An operator who then copied the root
copied less than the word had found.

The spool's own open is no place for the check: it knows no cursor. A look at the log ahead of the open that skips the
landed checks would judge a file that the open refuses.

**The deployed builds.** Every build deployed today empties the spool's log ahead of the cursor's line. So behind that line
of an earlier build a copy holds an empty log, and the copy of the data directory comes ahead of a word of any build. No
stored number is raised, since this step reads no stored form in another way.

## The limits

The counts are of roots that a service took ten deliveries into and that a kill ended. The first count is of the rig of
issue 588, outside the repository, and the second is of this build.

- **A word that is refused behind the spool's open for another reason has emptied the spool's log.** The refusal of a
  compartment's log
  (`588-a-compartment-s-first-use-refuses-a-log-with-a-later-put-beh.md`) is one: 4 of 4 on the rig and 4 of 4 on this
  build, each with a spool's log of 173,072 bytes ahead of the word and of 0 bytes behind it. That log was sound, and its
  frames stand in `spool.db`. The refusals of the registration, of the acknowledged position and of the sink are others,
  read and not run.
- **The cursor's line comes ahead of the log's own refusal.** Where the spool's log holds whole commits behind a frame that
  fails and the deliveries were taken in, the word gives the cursor's line, and nothing names the failing frame. The log
  keeps its bytes: 10 of 10 on the rig, and on this build 39 of 39 logs, each with a page byte changed in one of the frames
  up to the last append's last. A byte in the acknowledgement behind it opened, 3 of 3.
- **A holder of the spool's file.** Where another program holds `spool.db` open beside a log that holds bytes, the read
  answers at once with "read the application id, the layout number and the base failed with code 5". The spool's open would
  wait for that program up to five seconds and then refuse, with the same text or, beside a handle of this adapter, with
  "hold the live spool". A host that proves leases ends such a word earlier, with "no sole lease stood". Going on to the
  open at a busy read was weighed and set aside: a holder that leaves inside the wait would let the open empty the log
  ahead of the cursor's check.
- **A damaged row.** The read takes the row's `last` as it stands and runs no check of the row's range or of its
  deliveries. Where the row is damaged and the cursor stands past its `last`, the word gives the cursor's line in place of
  the damage's. A failed query and a `last` under 1 refuse the word ahead of the open. Every other damage answers behind
  the opens, as landed.
- **The index ahead of this step.** The step of issue 386 runs ahead of the stores' opens and can cut a store's index to
  three bytes where the cached pages and the volume differ (issue 564). This entry changes nothing there.
- **What it costs.** One more read of `spool.db` and of the log for each stored source, at each start and each `tod
  status` or `tod replace-spool` on a stopped root. One such read took 0.10 ms beside an empty log, 0.14 ms beside one of
  123,632 bytes and 0.72 ms beside one of 2,537,952, medians of 25 in a release build on one aarch64 host with the files
  cached. The reads of the record store by `read_root_of` stand beside it, up to two for each source, untimed. No bench of
  the workspace times a start.
- The spool's own walk (issue 587), its log kept behind every refusal and a repair are no part of this step.

## The landed sentences

Each sentence is quoted whole from its entry, with its line at commit `b33dc966758e`.

### Entry 367

- Line 56, the row of the spool's open: "| the spool's directory, its shared lock, the producer's handle, the spool's open |
  `spool: /r/var/tod/data/spool: <the error>` |". Now: so does a failed read of the last position ahead of that open.
- Line 58, the row of the spool's last position, keeps its two lines: "| the spool's last position | `spool:
  /r/var/tod/data/spool: <the error>`; `spool: /r/var/tod/data/spool: the stored cursor <n> stands past the last position
  <m>` |". Now: the second line also stands ahead of the spool's open.
- Lines 96 to 97: "With `spool`: the spool's open in the set-up, and the open and the shared lock of the spool's directory
  and the producer's handle." Now: the read of the last position too, ahead of them, since it opens `spool.db` and, where a
  log holds bytes, that log.
- Lines 140 to 141: "The clauses on a request's payload, a refused body, a header value, the listener's key and an engine's
  text stand: a store's fault prints the adapter's own step, class and code." Now: the line of a compartment's refusal
  prints the adapter's own fixed text and no step, class or code. It holds no path beside the root's and no engine's text.

### Entry 369

- Line 19: "The cursor stands at or under the source's last position, as before." Now: the set-up judges that first, ahead
  of the spool's open, by the position as found. The registration's check judges it again.
- Line 70: "The check writes nothing." It stands, and the step ahead of the open writes nothing either.

### Entry 482

- Lines 415 to 417: "A compartment's log keeps its bytes until a call names the compartment, and the spool's until the next
  start opens it, so each word on a stopped root can walk those logs again, and each start a compartment's, up to 256 MiB
  for each such compartment." Now: a compartment's log also keeps its bytes behind a call that refuses it, and the spool's
  behind each word that the cursor's check refuses, so the next word walks them again.

### The runbook

The page `docs/runbook/a-copy-of-the-data-directory.md` said that behind the cursor's line the spool's log was empty. That
now holds for an earlier build, and the page says so. The page `docs/runbook/a-start-refused-by-the-word-rows.md` gives
the line of a compartment's refusal, its fault line in a running service and the cursor's line one act, the copy aside and
the stop, under "Three lines end at the copy aside", and names the busy read of a holder. The page
`docs/runbook/the-replacement-word.md` gains a row for the busy read and one for the two refusals.
