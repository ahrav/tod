# A start refused by the word `rows`

## The state

A start of the service ended at status 1 with this line on standard error (`HostFns::read_pairs`,
`crates/tod/src/serve/host.rs`):

    tod serve: stores: <data>/records/store.db: the main file and its log are not of one life (rows); lay the whole directory of one copy

or `tod status <data>` ended at status 1 with the same line, in which `tod status: the stores did not open: ` stands in
the place of `tod serve: `. `<data>` is `<root>/var/tod/data`, and `<root>` is the directory that the unit starts the
service in. A start's line stands in the unit's journal at the level of an information line, so read the journal at
every level: `journalctl -u <unit>`.

With `cover`, `index` or `tail` in the brackets, take steps 1, 3, 6 and 7.

## Set the names

    data=$(realpath -e "<root>/var/tod/data") && at=$(date -u +%Y%m%dT%H%M%SZ) && test -d "$data/records" && echo "$data $at"

Good end: status 0 with one line, the path and the time. Write both down: every later command uses `$data` and `$at`, and
a new shell sets them to the same two values first. Any other end: the path is wrong; correct it and run the command
again.

## The lease

The service holds an exclusive advisory lock on the directory `<data>` itself while it runs, and a word of `tod` holds
it for its run (`stores::lock_within`, `crates/tod/src/stores.rs`). This lock is *the lease*. *Under the lease* is this
form:

    test -d "$data" && flock -n "$data" <command>

**Status 1 with no line** means that nothing was run, because another process holds the lease. Stop at that step and
find the holder: `fuser -v "$data"` names it, and `lslocks` read by the root's path answers nothing (measured). End the
holder, then run the step's command again. Where `fuser` names no process, check `$data`: `test -d` ends the same way at
a name that is no directory.

The test stands ahead of `flock` because status 0 proves the lease only where the path is the data directory itself. At
a name that does not exist, `flock` makes an empty file there, runs the command with no lease and ends at status 0, and
that file refuses a later start. At a file inside the data directory it ends at status 0 beside a live holder
(measured).

`tod status` and `tod replace-spool` take the lease themselves. Run them without `flock`.

## Steps

### 1. Stop the unit

    systemctl show -p ActiveState,SubState,MainPID <unit>
    systemctl stop <unit>
    systemctl show -p ActiveState,SubState,MainPID <unit>

Read the manager's state first: a unit with a restart policy can stand between two starts. Good end: the stop ends at
status 0 and the second reading holds `MainPID=0`. The restart policy starts nothing behind this stop (measured). Hold
off everything else that starts the unit until step 7, such as a timer or a deployment. Any other end: stop.

### 2. The one question

Was any file of `<data>/records` laid, copied or restored by hand since the service last ran?

- **No:** step 3, then steps 4, 5 and 7.
- **Yes,** a newer file or an older one: step 3, then steps 6 and 7.
- **Not sure:** the answer is yes.

This question is the only guard. After a laying by hand, the statement of step 4 can pass every check of step 5 and leave
a root of two lives that nothing tells (measured). A later life that only repeated old keys, or changed rows in place, is
told by nothing. The laid file is the one that looks most like the right one. Laying a whole copy loses the arrivals since
that copy: a loss that is known and bounded.

### 3. The copy aside

    test -d "$data" && flock -n "$data" cp -a --reflink=auto "$data" "$data-aside-$at"

- **Good end:** status 0. It shows that no service holds the root, and the copy is the one way back on both answers. Keep
  it until the service has started healthy (step 7) and you are sure of the root.
- **Status 1 with no line:** the lease is held ("The lease").
- **Any other end:** stop. A later try takes a new `at`, since `cp` copies into a directory that stands.

Run no `tod status` on this copy. At status 0 the word rewrites the copy's files, so the copy stays sound and is no longer
the bytes that were set aside; at status 1 it changes no byte (measured).

### 4. The statement

Only where the answer of step 2 is no.

    test -d "$data" && flock -n "$data" sqlite3 "$data/records/store.db" "PRAGMA wal_checkpoint(TRUNCATE);"

- **Good end:** status 0 with the line `0|0|0`.
- **Status 1 with no line:** the lease is held ("The lease").
- **Any other end:** a failed check: step 6. Do not run the statement a second time.

### 5. The checks

Take them in this order. A failed check sends you to step 6. At check 1, status 1 with no line is a held lease ("The
lease").

1. The integrity check:

       test -d "$data" && flock -n "$data" sqlite3 "$data/records/store.db" "PRAGMA integrity_check;"

   Good end: status 0 with the one line `ok`. This check counts above the rest: in measured runs it alone told a wrong act
   that `tod status` and a start read as sound. `PRAGMA quick_check;` does not stand in its place (measured). The check
   prints nothing until it ends, and it is slow on a root put back from a copy by reference (measured). Let it end. No
   time counts as hung.

2. The log is absent or holds 0 bytes:

       test ! -s "$data/records/store.db-wal"

   Good end: status 0.

3. The word, with no front named, so that it reads this root and asks no running service (`forward::held`,
   `crates/tod/src/forward.rs`):

       env -u TOD_FRONT_FOR tod status "$data"

   Good end: status 0. Its line `service status=unhealthy reason=stores ...` (`service`, `crates/tod/src/render.rs`) is the
   last word of the refused start and stands until the next start. Status 3 is a holder: stop, and find it as under "The
   lease". Its line is `tod status: another process holds the root, and no front is named for it`. Any other end is a
   failed check.

Behind three good ends: step 7.

### 6. The laying of one whole copy

This step loses the arrivals since the copy. It needs the deployment's own copy of the whole directory `<data>`, taken
while no process held the root. **With no such copy, stop:** the service stays stopped, and the copy aside holds the bytes
as they were refused.

    copy=$(realpath -e "<the directory of that copy>") && test -d "$copy/records" && echo "$copy"

Good end: status 0 with the path. Then run four acts in this order and read the status of each. **At the first status
that is not 0, stop, and leave the entry `restoring` where it stands.**

1. The mark: `mkdir "${data%/*}/restoring"`. While this entry stands, a start and `tod status` are refused at status 1
   (`setup::restoring`, `crates/tod/src/serve/setup.rs`; `leased`, `crates/tod/src/main.rs`), with these lines:

       tod serve: stores: <root>/var/tod/restoring: the mark of a root under restore
       tod status: the stores did not open

   A mark that stands already belongs to a laying that is under way or was stopped.
2. The move of the refused directory, under the lease:
   `test -d "$data" && flock -n "$data" mv "$data" "$data-moved-$at"`. Status 1 with no line: the lease is held; find the
   holder as under "The lease", with the mark standing, and run the move again.
3. The copy into its place: `test ! -e "$data" && cp -a --reflink=auto "$copy" "$data"`. It runs without `flock`, which
   would make a file at the absent name. Status 1 with no line: a data directory stands, so the move did not take place.
4. The mark away: `rmdir "${data%/*}/restoring"`. This is the last act of the laying. Where a restart policy still runs,
   the removal is itself the start (measured).

The mark keeps every start out of the laying. With no mark, a start told between the main files and the logs came up
healthy, answered posts with 202 and left a root that refuses its next start, with 11 of 16 answered keys missing
(measured). A healthy read inside a laying proves nothing.

The acts' own statuses and the mark tell two ends of a failed laying, and nothing later does (measured). A copy that
stopped ahead of the three logs leaves a root that reads sound, starts healthy and lacks the keys answered ahead of the
copy. A copy that landed inside the standing data directory leaves the service on the directory that was to be replaced.

Where a start came inside a laying all the same, stop the unit, set a new `at` and run the four acts again: the keys that
this start answered stand in the directory that the move then takes away, so keep that directory.

`<data>` stands on XFS: a start refuses a data directory on another file system (`on_xfs`,
`crates/tod/src/serve/setup.rs`).

### 7. The start

    systemctl start <unit>
    cat "${data%/*}/health.json"
    systemctl show -p MainPID <unit>

*Started healthy* means that `health.json`, beside `<data>`, holds `"status":"healthy"` and that its `pid` is the unit's
`MainPID`, or the child's process id where you started the service by hand. Read both: the file is one line with the
members `v`, `status`, `reason`, `at_ms`, `started_at_ms`, `pid`, `mode` and `region` (`HealthFile::line`,
`crates/tod/src/serve/health.rs`), and it holds the same bytes behind a clean stop as while the service ran (measured).

- **Another `pid` than a `MainPID` above 0:** the file is an earlier process's. Read both again.
- **`starting`:** the start is under way, and the word stands for the whole of a first open. Read both again.
- **`unhealthy`, or `MainPID=0`:** the start was refused. Read its line: `journalctl -u <unit>`. Behind step 5, a line
  that opens with `tod serve: stores:` or `tod serve: spool:` is a failed check: steps 1 and 6. Behind step 6, and at any
  other line, stop.

Remove what is left only once the service has started healthy: `rm -r "$data-moved-$at"`, and `rm -r "$data-aside-$at"`
when you are sure of the root.

## What was measured

Each row is an outside measurement of 24 or 25 December 2026 through the built binary of the default branch at
`7ca134c7b9d6`: one host, one file system (XFS), cuts that the measurement wrote into stopped roots, the host's `sqlite3`
3.40.0, `flock` of util-linux 2.37.4 and a record store of about 540 MB. No power cut was run. *With the word `serve`*
marks rows on that commit with ticket 223's open change laid.

**The lease (steps 3 to 6).**

- Beside a live service the copy under the lease ended at status 1 with nothing copied in 22 of 22 tries, and on a
  stopped root at status 0 in 10 of 10. The ends of `flock` at a name that does not stand and at a file inside the data
  directory, and the answers of `fuser -v` and `lslocks`, are measured as "The lease" states them.
- Of 30 copies taken with no lease beside a running service under a feed, one run a row, 25 held every key answered ahead
  of the copy, 3 were refused at their start by the line on the stored cursor, and 2 started healthy over events whose
  payloads are gone. This is why the copy aside is taken under the lease.
- With no lease beside a fed service, the statement alone left the record store's log under 1 MB. The integrity check
  held the log open and grew it: the first check, on files out of the cache, ran 214 s and the log reached 268 MB (record
  store 539.5 MB). No answered arrival was lost in either row.
- A check or a statement with no lease beside a live service holds the service's work for as long as it runs. In two rows
  the log stood at its bound of 256 MiB for 65 s and for 32 s, the service handled nothing meanwhile, and behind the
  reader's end every answered goal was handled, 12,000 of 12,000 and 24,000 of 24,000. The health file, standard error
  and the `status` of the health document (`GET /v1/health`; `HealthFile::document`, `crates/tod/src/serve/health.rs`) do
  not tell it. The document's `host_ms` against the clock does: in seven rows, with the word `serve` and without, the
  document stood up to 331 s old while it read `healthy`, and its `state` first read `stale` 85 to 390 s behind the start
  of the hold. Every post was answered 202 through a hold of 600 s and handled behind its end.

**The question (step 2).** Of 18 layings of a newer main file beside an older log, every check passed in 7 of the 7 where
the later life had not made the main file longer; in 3 of those 7 the later life only repeated old keys. Where it had made
the file longer, the engine told 11 of 11: the statement ended at status 11 in 9, and in 2 the statement passed, `tod
status` ended at status 0, a start served, and the integrity check alone told a broken index. That the file's length sorts
the two is a reading of these runs.

**The statement (step 4).** On told cuts the root lost no answered arrival, at 8 stops of 8.

**The checks (step 5).**

- Of twelve layings of a newer main file beside an older log, one passed the statement, the quick check, `tod status` and
  the start, and the integrity check alone told two of its indexes as broken.
- On a record store of about 540 MB that the host had read since its start, the integrity check took 1.65 to 1.71 s and
  the quick check 0.62 to 0.68 s. The first check on a root just put back from a copy by reference, whichever check it
  was, read the whole store from the device and took 66.3 to 67.5 s with no line meanwhile. Neither figure is a bound.
- Behind a stop, the first `tod status` at status 0 folds the three logs: the main files change, and the logs and index
  files of the record store and the blob store leave. A later one changes the spool's index file alone, and the first one
  behind the source's turn to stale writes the record store again. A root put back from a copy on which the word was run
  passed every check and served at 12 stops of 12. At status 1 the word changed no byte of the root or of a copy, at eight
  stops.

**The laying (steps 1, 6 and 7).**

- With the mark, a start and `tod status` refused at status 1 and changed no byte of the data directory; behind its
  removal the start read healthy and the copy aside kept its bytes.
- With the word `serve`, under the user's manager and with no mark: a unit with a restart interval of 1.9 s or more never
  reached the default start limit and was started 0.7 to 4.3 s into a laying, in 13 rows of 13, and with the limit turned
  off 0.3 s into it. A unit stopped by the manager's word stayed out, in 3 rows of 3. With the mark each restart stayed
  out, and the mark's removal was then the start, 0.7 to 1.4 s on, in 3 rows of 3.
- Two further rows of a unit left to its restart policy under the mark: at an interval of 5 s the removal was the start,
  4.1 s on, and at the manager's default interval the unit had failed at its start limit 1.4 s on and waited for a word.
- Five failed layings, one run each. A missing source, a main file cut short and empty spool files are refused by their
  lines. The other two are the ends that step 6 names; the root of the first lacked the ten keys answered ahead of the
  copy. The full volume was a stand-in that writes a set count of bytes.

**Not measured:** a pair made with the page count alone moved, which would show what sorts the statement's ends after a
laying by hand; a volume that is full in fact; a unit under the system's manager.
