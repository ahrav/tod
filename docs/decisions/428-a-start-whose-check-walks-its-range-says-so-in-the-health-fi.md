# A start whose check walks its range says so in the health file
Area: Service

While the start's check walks a range that is not empty, the member `reason` of the health file's `starting`
line reads `spool-check-<n>-of-10`, where n is the count of whole tenths of the range that the check has read and
judged: `spool-check-0-of-10` ahead of the first read, `spool-check-10-of-10` behind the last. The file is written
for a tenth above the last one tried and at no other point of the check, so one check makes at most eleven
attempts, whatever its range and whatever fails. No clock bounds the writes. This entry holds the rule on the
reason until the specification's next amendment takes it, and it amends the landed entries at the places that
its last section lists.

## The check, its range and its two calls

The check is `wire::held`, which decision 369 adds: it reads the deliveries between the spool's acknowledged
position and the stored cursor and looks up one event for each. The range is the count of deliveries it must
read, the stored cursor less the acknowledged position, 0 where the cursor does not stand above it. A read is one
call of the spool's `read` for at most `COMMIT_BOUND` (30) deliveries. A whole tenth is `done * 10 / range` in
whole numbers, held to 10, where `done` is the count of deliveries read and judged.

`held` calls the progress write at two places and no other: once ahead of its first read, where the range is not
empty, with 0 read; and once behind each read whose deliveries all have their events, with the count of
deliveries read and judged so far. A read or a lookup that ends the check in a refusal is followed by no progress
write. The check's reads, their order, their counts, each lookup and each refusal's text stay as decision 369
gives them. Over an empty range `held` makes no call, and the start writes the file as before, byte for byte.

The start hands its health file down as a borrowed value: `wire::wire` gives the value that wrote `starting` to
`open`, which gives it to `registered_in` as `Some`, which gives it to `held`. `wire::registered`, which the
drills call, and `wire::judged`, the road of `tod status`, hand `None` to `registered_in`, and their checks write
nothing: a process that does not own the root never writes its health file.

## The values of `reason`

| `status` | `reason` |
|---|---|
| `starting` | null, or `spool-check-<n>-of-10` with n from 0 to 10 |
| `healthy` | null |
| `unhealthy` | one of the six words `stores`, `spool`, `sink`, `connections`, `listener`, `gate` |

A reader takes `status` first. The text holds lowercase letters, digits and hyphens alone, so the line that is
written by hand needs no escape and stays one JSON object of eight members, and a count of its members by its
colons reads 8. Under `v` 1 the service may add a value to `reason`
(`219-the-four-endpoints-what-each-answer-promises-and-the-sender.md`, lines 7 to 9), and this is such a value.
Two sentences of the specification gain the clause "or, under `starting`, `spool-check-<n>-of-10`": D14's
"`reason` is null or one word of `stores`, `spool`, `sink`, `connections`, `listener`, `gate`" and the catalog's
SV-25, "`reason` is null unless `status` is `unhealthy`". Their wording in the specification's issue and in the
property catalog waits for the specification's next amendment. D14's eight members and its rule that the file
changes with the state alone stand: a progress write is a change of the reason.

## The progress write

`HealthFile` gains the public method `walked(done, of)`, two counts of deliveries, and two fields: `tried`, the
tenth last tried, and `written`, the tenth last written.

- It acts only where the value's last status is `starting` and `of` is above 0. Ahead of the first write, behind
  `healthy` and behind `unhealthy` it does nothing and passes no stop point.
- It takes the whole tenth `done * 10 / of`, held to 10. Where that tenth is not above `tried`, it does nothing
  and passes no stop point; else it records the tenth in `tried`, ahead of the write. So the figure never falls,
  and one check makes at most eleven attempts.
- It writes the health file by the road of a write with nothing staged, which decision 410 names: `Layout::make`,
  the kept descriptor of `var/tod` taken where none is held, the stale temporary file removed, `Stop::Cleared`,
  the kept descriptor dropped, the temporary file made new at mode 0600 and written whole, the kept descriptor
  taken again, the rename. The line is that of `starting` with the reason of its tenth: `at_ms` is the host
  clock's reading at this write, and `started_at_ms`, `pid`, `mode` and `region` are those of the value. Behind
  the rename it records the tenth in `written`.
- It passes `Stop::Cleared`, where that road passes it, and no other stop point: neither `Stop::Written` nor
  `Stop::Starting`. The stop points keep their variants. It takes the road with nothing staged even where the
  value holds a staged file; in the service nothing is staged while the check walks, since the entry stages
  behind the wiring's return.
- It is best effort. An error at any act of the road is dropped: the method answers nothing, the file keeps its
  last line, `written` stays, and a temporary file that a failed write left is removed by the next write's third
  act, as before. A tenth whose write failed is not tried again; the next attempt is for a higher tenth.
- The value's last status stays `starting`. A second `write` of `starting` behind a progress write answers `Ok`
  with no act, and the settled write follows by the landed order of statuses.

The road's lines are one private function, `HealthFile::put`, that `write` and `walked` both call. Under its flag
of a progress write it leaves out the staged branch, `Stop::Written` and the acts behind the rename. `write` keeps
its acts, their order and its stop points as decision 410 leaves them, and the function that orders the statuses
keeps its bytes.

One function, `reason`, gives the reason from a status and a tenth: under `starting`, null for no tenth and else
the text of the tenth; under `healthy`, null; under `unhealthy`, the word. `walked` hands it the tenth it writes;
`write` and `HealthFile::document` hand it `written`. So the document's `reason` is that of the file's last
successful write at every post, behind a progress write that failed as well, and the document keeps its members
and every value but the `reason` under `starting`.

Decision 216's rule, that a write of the health file that fails ends the process with status 1, stays for a write
of a status. A failed progress write is dropped: the file's progress is a report on the check and no part of it,
and the settled write meets the same fault a moment later under its own landed rule. The tenth is recorded ahead
of the write, so a write that keeps failing costs at most eleven attempts; recorded behind a write that passed,
it would be tried at every read, 16,668 times for a range of 500,000, each with a remove and a create.

## When the range is not empty

The worker acknowledges behind each commit in the same call, so a restart of a stopped or killed service finds
the acknowledged position at the cursor, and the check reads nothing. The range holds deliveries where an
acknowledgement did not land, at most 30 for each such commit, or where a spool was put back from an earlier copy
under stores that kept their cursor: the long check, which the first deployment's runbook rules out and this entry
makes readable where it happens. An independent measurement of an earlier head, of a start behind a spool put
back, read 0.96 s to `healthy` at 100,000 deliveries of 160 bytes, 4.6 to 4.8 s at 500,000, and 4.1 s at 10,000
deliveries of 64 kB with the spool out of the cache; by count the check cost 9.1 to 9.2 microseconds a delivery.

## The limits

- Behind the check's last read the file and the document keep `spool-check-10-of-10` while the start reads its
  references and binds, until the settled write.
- A range of fewer than ten deliveries skips tenths: a range of 2 writes 0 and 10. A tenth whose write failed is
  skipped as well.
- No progress is written for any other step of a start: the set-up, the open of the stores, the reads of the
  references.
- The check's own time stands as decision 369 gives it. This entry adds no bound on that time, no change of the
  check's reads, no stop point, and no member of the file or of the document.
- No case observes a call behind `unhealthy`; a kill inside a progress write, which by the one road leaves what a
  kill inside the write of `starting` leaves; a range above 300; the line of `tod status` over a file with a
  progress reason; the document read through the listener over a root whose check walked; or a start through the
  wiring whose progress write fails.

## The cases

`sv_10_the_start_reads_the_registration_it_set_up::a_check_of_ten_reads_writes_each_tenth_once_and_settles_healthy`
of `crates/tod/tests/serve.rs` starts over a range of 300 deliveries, each with its event, and reads the health
file at each `Stop::Cleared`: the earlier start's `healthy`, then `starting` with a null reason, then `starting`
with each text from `spool-check-0-of-10` to `spool-check-10-of-10`, thirteen values; the start settles `healthy`
and the acknowledged position reaches the cursor. With that test file laid over its base, the list holds the first
two values alone. `sv_25_replaced_by_rename_on_a_change_alone::a_progress_line_is_written_for_a_higher_tenth_alone_and_only_under_starting`
of `crates/tod/tests/serve_parts.rs` calls `walked` over a health file by hand: ahead of the first write, over an
empty range, for the same, a higher and a lower tenth, at a write that fails at the temporary name, behind a
repeated `starting` and behind `healthy`, and reads the document's `status` and `reason` beside the file's.

## Sentences of earlier entries that this entry amends

Every landed entry keeps its bytes.

- `369-a-start-compares-the-stored-cursor-with-the-spool-whole-and.md`, line 70: "The check writes nothing."
  holds for the stores and the spool. It reads now: "The check writes nothing to the stores or the spool; it
  writes the health file's `starting` line with its progress, as decision 428 gives it."
- The same entry, lines 120 to 121, and `367-a-refused-start-and-a-loop-s-fault-print-one-line-that-names.md`,
  lines 83 to 86: "The health file keeps its eight members and its six reason words." holds with the six words
  read as those of `unhealthy`. It reads now: "The health file keeps its eight members and the six reason words of
  `unhealthy`; under `starting` its reason is null or the progress of decision 428."
- `368-the-host-s-clock-the-service-line-and-the-count-of-passes.md`, lines 6 to 7: "The health file keeps its
  eight members, its six reason words and its form: it changes with the state alone" reads now: "The health file
  keeps its eight members, the six reason words of `unhealthy` and its form: it changes with the state alone, and
  a progress write of decision 428 is a change of the reason under `starting`".
- `216-the-layout-under-var-tod-and-a-set-up-that-one-rename-comple.md`, lines 25 to 27: "a repeated status and
  reason writes nothing" stands to the letter: a progress write is a change of the reason under one status, and
  `walked` writes nothing for a tenth that is not above the last one tried.
- `219-the-health-document-is-built-by-the-loop-from-its-last-pass.md`, lines 17 to 19: "The document's `status`
  and `reason` are those of the file's last successful write at the post that built it" stands to the letter, by
  the one function `reason` and the field `written`.
- `216-the-limits-of-the-service-and-its-loop.md`, lines 33 to 34: "A write of the health file that fails ends the
  process with status 1 and leaves the last file" holds for a write of a status. It reads now: "A write of a
  status to the health file that fails ends the process with status 1 and leaves the last file; a progress write
  of decision 428 that fails is dropped and leaves the last file".
- `410-the-staged-health-file-and-a-write-that-needs-no-free-slot.md`, lines 125 to 126: "The writes ahead of the
  call go by the road with nothing staged: `starting` and the `unhealthy` of a refusal inside the wiring." reads
  now: "The writes ahead of the call go by the road with nothing staged: `starting`, each progress write of
  decision 428, and the `unhealthy` of a refusal inside the wiring."
