# A start refused by the word `rows`

## The state

A start of the service ended at status 1 with this line on standard error (`HostFns::read_pairs`,
`crates/tod/src/serve/host.rs`):

    tod serve: stores: <data>/records/store.db: the main file and its log are not of one life (rows); lay the whole directory of one copy

or `tod status <data>` ended at status 1 with the same line, in which `tod status: the stores did not open: ` stands in
the place of `tod serve: `. `<data>` is `<root>/var/tod/data`, and `<root>` is the directory that the unit starts the
service in: `systemctl show -p WorkingDirectory <unit>` prints it behind `WorkingDirectory=`.

A start's line stands in the unit's journal at the level of an information line, so read the journal at every level:
`journalctl -r -o cat -u <unit>` prints the newest line first. With `-o cat` a start's line opens with `tod serve: `,
while each line of the plain form opens with the date, the host and the program's name (measured).

With `cover`, `index` or `tail` in the brackets, take steps 1, 3, 6 and 7. Such a line can also name a file of the blob
store, or of the spool with `spool: ` for `stores: `.

## Set the names

    data=$(realpath -e "<root>/var/tod/data") && at=$(date -u +%Y%m%dT%H%M%SZ) && test -d "$data/records" && echo "$data $at"

Good end: status 0 with one line, the path and the time. Any other end: the path is wrong; correct it and run the command
again. Write both values down as printed. A new shell sets the same two first, `data="<the path>" at="<the time>"`, and
`copy` by its own command of step 6.

## 1. Stop the unit

    systemctl show -p ActiveState,SubState,MainPID <unit>
    systemctl stop <unit>
    systemctl show -p ActiveState,SubState,MainPID <unit>

Read the manager's state first: a unit with a restart policy can stand between two starts. Good end: the stop ends at
status 0 and the second reading holds `MainPID=0`. The restart policy starts nothing behind this stop (measured). Hold
off everything else that starts the unit until step 7, such as a timer or a deployment. Any other end: stop.

## 2. The one question

Was any file of `<data>/records` laid, copied or restored by hand since the service last ran?

Count from the last start that read healthy: a refused start is no run. A restore by a tool counts as by hand.

Behind a refused start no read of the health file gives that last healthy one, since each start writes the file anew
(measured). The journal gives it. A start that comes up writes the line `tod serve: started on <address>` to standard
output, behind its `healthy` in the health file (`STARTED` and `entry`, `crates/tod/src/serve.rs`). The line says that
this start opened its listener. It does not say that the start went on to serve: a start on a record store with two zeroed
pages wrote it and, 0.4 ms later, the refusal below, and the health file then read `unhealthy` with the reason `stores`
(measured):

    tod serve: stores: <data>/records: read failed: corrupt error, code 11

So a start counts as the last one that came up where its start line is followed by no refusal line of the same process.
This command prints each start line with its time, the newest first (measured, on systemd 252):

    journalctl -r -o short-iso -g 'tod serve: started on ' -u <unit>

Read each start line, from the newest on, beside the line that the same process wrote next in the unit's journal, and
take the first one that no refusal follows. A start with no trust anchor writes the same start line and reads `unhealthy`
with the reason `gate`.

Where a record of your own holds the last healthy start, count from that record. Otherwise the answer is "not sure" where
the command prints no line, where a refusal line of the same process follows the newest start line and no earlier start
line can be read as sound, or where you cannot say that the start had its trust anchor.

- **No:** step 3, then steps 4, 5 and 7.
- **Yes,** a newer file or an older one: step 3, then steps 6 and 7.
- **Not sure:** the answer is yes.

This question is the only guard. After a laying by hand, the statement of step 4 can pass every check of step 5 and leave
a root of two lives that nothing tells (measured). In the measured runs nothing told a later life that had not made the
main file longer, as one does that only repeats old keys or changes rows in place. The laid file is the one that looks
most like the right one. Laying a whole copy loses the arrivals since that copy: a loss that is known and bounded.

## 3. The copy aside

    test ! -e "$data-aside-${at:?}" && test -d "$data" && flock -n "$data" cp -a --reflink=auto "$data" "$data-aside-$at" && echo "$data-aside-$at"

The service holds an exclusive advisory lock on the directory `<data>` itself while it runs, and a word of `tod` takes it
for its run (`stores::lock_within`, `crates/tod/src/stores.rs`). This lock is *the lease*, and a command behind
`test -d "$data" && flock -n "$data"` runs *under the lease*.

- **Good end:** status 0 with one line, the absolute path of the copy just made. Record it. The copy is the way back on
  both answers. Keep it until the service has started healthy (step 7) and you are sure of the root.
- **Status 1 with no line,** here and at each later command under the lease: nothing was run, because another process
  holds the lease. Go no further until the holder has ended: `fuser -v "$data"` names it, and `lslocks` read by the root's
  path answers nothing (measured). Then run the command again. Where `fuser` names no process, a `test` ended the
  command: `<data>` is no directory, so set both names to the values that you wrote down; or the copy's name stands
  already, so set a new `at` and write it down.
- **Any other end,** or an end that you did not read: stop. The name can hold a part of a copy. A later try sets a new
  `at`.

The test stands ahead of `flock` because status 0 proves the lease only where the path is the data directory itself. At
an absent name in a directory that stands, `flock` makes an empty file, runs the command with no lease and ends at status
0, and that file refuses a later start while `<data>` is absent. At a file inside the data directory it ends at status 0
beside a live holder (measured).

Run no `tod status` on this copy. Even on a sound copy the word can rewrite files. Status 1 does not prove that the bytes
are unchanged: `status` can commit an alert before its output fails (`crates/tod/src/operator.rs`).

## 4. The statement

Only where the answer of step 2 is no. Run `sqlite3 --version` first: it has to read 3.37.0 or later, since the store's
tables are `STRICT` (`crates/tod-store-sqlite/src/layout.rs`; https://www.sqlite.org/stricttables.html). At an older one
or none, stop.

    test -d "$data" && flock -n "$data" sqlite3 -init /dev/null -noheader -list -separator '|' "$data/records/store.db" "PRAGMA wal_checkpoint(TRUNCATE);" < /dev/null

The input is `/dev/null` because at a terminal, without it, the host's `sqlite3` prints a first line
`-- Loading resources from /dev/null` ahead of its answer (measured), and that line is no part of the answer.

- **Good end:** status 0 with the line `0|0|0` (https://www.sqlite.org/c3ref/wal_checkpoint_v2.html).
- **Status 1 with no line:** as at step 3.
- **Status 11:** a failed check: step 6. Do not run the statement again: that does not help (measured).
- **A line that opens with `1|` (https://www.sqlite.org/pragma.html#pragma_wal_checkpoint) or holds `database is locked`,**
  the engine's text for a busy file: another program has the store open and blocked the statement.
  `fuser -v "$data/records/store.db"` names it. End it and run the statement again.
- **Any other end,** such as a full disk, or an end that you did not read: stop.

## 5. The checks

Take them in this order. Three good ends lead to step 7, and a failed check leads to step 6.

1. The integrity check:

       test -d "$data" && flock -n "$data" sqlite3 -init /dev/null -noheader -list -separator '|' "$data/records/store.db" "PRAGMA integrity_check;" < /dev/null

   Good end: status 0 with the one line `ok`. Any other answer at status 0, and status 11, is a failed check. Status 1 with
   no line: as at step 3. `database is locked`: end the program as at step 4, and run this check again. Any other end:
   stop.

   This check counts above the rest: in measured runs it alone told a wrong act that `tod status` and a start read as
   sound. `PRAGMA quick_check;` does not stand in its place (measured). On a sound store the check prints nothing until it
   ends, and it is slow on a root put back from a copy by reference (measured). Let it end. No time counts as hung.

2. The log is absent or holds 0 bytes:

       test -f "${data:?}/records/store.db" && test ! -s "$data/records/store.db-wal"

   Good end: status 0. Status 1 with no line is a failed check. At a line on `data`, set both names to the values that you
   wrote down, and run the check again.

3. The word, with no front named, so that it reads this root and asks no running service (`forward::held`,
   `crates/tod/src/forward.rs`). It takes the lease itself, so run it without `flock`:

       env -u TOD_FRONT_FOR tod status "$data"

   Good end: status 0. Where a start was refused, the line `service status=unhealthy reason=stores ...` (`service`,
   `crates/tod/src/render.rs`) is the last word of that start and stands until the next one.

**The line of a refusal,** at this word and at the start of step 7, is read so:

- It holds `are not of one life`: a failed check.
- Status 3, or a line that ends with one of these: a program holds the root or one of its files.
  `another process holds the lease` (`set_up_named`, `crates/tod/src/serve/setup.rs`),
  `no sole lease stood on <file> or its log` (`stores::Error::Held`, `crates/tod/src/stores.rs`),
  `hold the live spool failed with code 0` (`LIVE`, `crates/tod-intake-spool/src/lib.rs`).
  `fuser -v "$data" "$data/spool" "$data/spool/spool.lock" <file> <file>-wal` names it. End it, and run the word or the
  start again.
- Any other line: stop.

**Where steps 4 and 5 say stop,** the root stays stopped, with the copy aside. Where the end names a thing of the host, such
as an absent or older `sqlite3`, a full disk, a file that does not open, or the process's mask or file size limit, cure it
and run the same command again. Any other end goes to whoever owns the deployment, with the command's whole output.

## 6. The laying of one whole copy

This step loses the arrivals since the copy. It needs the deployment's own copy: a whole copy of `<data>` that the
deployment took at an earlier time, while no process held the root and the root read sound. These lines take no such copy
and name no place for one. A copy taken then by the command of step 3, under the lease, is one form of it. The copy aside
of this recovery is no such copy, since it holds the bytes as they were refused. **With no such copy, stop:** the service
stays stopped.

    copy=$(realpath -e "<the directory of that copy>") && test -d "$copy/records" && echo "$copy"

Good end: status 0 with the path. Any other end: correct the path and run the command again.

Then run four acts in this order and read the status of each. **At the first status that is not 0, or that you did not
read, stop, and leave the mark standing.** Status 1 with no line at act 2 is the one exception.

1. The mark: `mkdir "${data%/*}/restoring"`. While this entry stands, a start and `tod status` are refused at status 1
   (`setup::restoring`, `crates/tod/src/serve/setup.rs`; `leased`, `crates/tod/src/main.rs`), with these lines:

       tod serve: stores: <root>/var/tod/restoring: the mark of a root under restore
       tod status: the stores did not open

   While `<data>` is absent after the move, `tod status` can instead print the line below. `<count>` is eight or more
   entries counted beside `<data>` (`Layout::beside`, `crates/tod/src/serve/layout.rs`). The mark stays in place.

       tod status: the stores did not open: <root>/var/tod: <count> entries beside data, at the bound of 8

   A mark that stands already belongs to a laying that is under way or was stopped.
2. The move, under the lease:
   `test -d "$data" && flock -n "$data" mv -T "$data" "$data-moved-${at:?}" && echo "$data-moved-$at"`. Status 1 with no
   line: where `$data-moved-$at` stands and the move is recorded for this recovery, go on with act 3; if its origin
   is uncertain, stop. Otherwise find the lease holder as at step 3 and retry after it ends, with the mark standing.
   Good end: status 0 with one line, the absolute path that the directory was moved to. Record it, and whether another
   start could have answered on that root.
3. The copy into its place, which has to be on XFS, since a start refuses another file system (`on_xfs`,
   `crates/tod/src/serve/setup.rs`): `test ! -e "$data" && cp -a --reflink=auto "$copy" "$data"`. It runs without `flock`,
   which would make a file at the absent name. Status 1 with no line: a data directory stands.
4. The mark away: `rmdir "${data%/*}/restoring"`. This is the last act of the laying. Where a restart policy still runs,
   the removal is itself the start (measured). Then take step 7.

The mark is there because, with none, a start told between the main files and the logs came up healthy, answered posts with
202 and left a root that refuses its next start, with 11 of 16 answered keys missing (measured). So a healthy read inside a
laying proves nothing.

The acts' own statuses and the mark tell two ends of a failed laying, and nothing later does (measured). A copy that
stopped ahead of the three logs leaves a root that reads sound, starts healthy and lacks the keys answered ahead of the
copy. A copy that landed inside the standing data directory leaves the service on the directory that was to be replaced.

Where a start came inside a laying all the same, stop the unit, set a new `at`, and run the four acts again with
`$data-answered-$at` in both places of `$data-moved-$at`, so that act 2 prints that path to record: the keys that this
start answered stand in that directory, so keep it.

## 7. The start

    systemctl start <unit>
    cat "${data%/*}/health.json"
    systemctl show -p MainPID <unit>

*Started healthy* means that `health.json`, beside `<data>`, holds `"status":"healthy"` and that its `pid` is the unit's
`MainPID`, or the child's process id where you started the service by hand. The file is one line with the members `v`,
`status`, `reason`, `at_ms`, `started_at_ms`, `pid`, `mode` and `region` (`HealthFile::line`,
`crates/tod/src/serve/health.rs`), and it holds the same bytes behind a clean stop as while the service ran (measured), so
read it and the process id together, in this order:

- **`MainPID=0`,** or the child that you started by hand has ended: the start was refused.
- **Another `pid` than `MainPID`, or `starting`:** the start is under way. `starting` stands for the whole of a first
  open. Read both again.

  Behind a copy of 2.1 GB that `cp` had laid inside a quarter of a second, the unit's own next start read `starting` 1.5 s
  on, with the listener not yet answering. A stop word said in that state took 14.3 to 14.9 s and ended the process by
  TERM, and the next start read healthy 26 ms on, with 2,010 of 2,010 keys handled (measured). So the first start behind
  a laid copy can stand in `starting` far longer than a start on a root at rest: read both again, and say no stop word for
  that reason alone. The time to healthy of such a start when it is left alone is not measured.
- **`healthy`:** the service has started healthy.
- **`unhealthy`:** the start was refused, or, with the reason `gate`, the service runs with no trust anchor
  (`serve::entry`, `crates/tod/src/serve.rs`): stop at `gate`.

A refused start's line is the newest one of `journalctl -r -o cat -u <unit>` that opens with `tod serve: ` and is not
older than this start; `-o short-iso` in the place of `-o cat` prints the time of each line. Behind step 5, read it as
step 5 says; a failed check then takes steps 1 and 6. With no such line, and everywhere else, stop.

## Cleanup after recovery

Only clean up paths you recorded as created by this recovery, after step 7 reads healthy. If step 6 moved the root,
keep that directory if a start ran or may have run between the copy aside and the move. Keep every answered directory
from a start during a laying. Otherwise the moved directory from step 6 can be removed. Once sure of the recovered
root, remove the copy aside from step 3. For each removal use `rm -r -- "<recorded absolute path>"`. If you cannot
identify the path from this recovery's record, keep it.

## What was measured

Each row is an outside measurement of 24 or 25 December 2026 on the default branch, at `7ca134c7b9d6` where the row names
no other commit: one host, one file system (XFS), cuts that the measurement wrote into stopped roots, the host's
`sqlite3` 3.40.0, `flock` of util-linux 2.37.4 and, outside the plays and the rows on a root of 2.1 GB, a record store of
about 540 MB. No power cut was run. In a row with no overlay the service ran as the measurement's own child process over
that commit's code, or in the plays as the unit's program that "The lines played" names. `tod status` and the replacement
word ran by that commit's built binary. At `7ca134c7b9d6` its sha256 opens `ef96edd4` in the rows whose receipts name that
sum, those of 24 December and of the night of 25 December. *The second build* is a further build of `7ca134c7b9d6` in a
clone of its own, whose sha256 opens `b5f71619`; a bullet names it where its rows ran by it.

*With the word `serve`* marks a row with an overlay: it ran on that base with the production diff of ticket 223's open
pull request laid by `git apply`. That diff holds the changes of the crates' `src` directories and `Cargo.toml` files at
the head `e10b81d8`: 24,755 bytes as `git diff -U2 --abbrev=9` prints them, sha256 opening `b8813c70`. The later head
`b365e9ec` holds the same production lines. Three built forms stand behind these rows, each a release build in a clone
and target directory of its own:

1. The diff with one constant changed, the client program's path. The binary's sha256 opens `0acdc368`. Its rows: the
   unit's streams and stops, the mark under a unit, and repeats of the put-back's rows and of two failed layings.
2. The diff with the same constant at a stand-in. The binary's sha256 opens `827085cb`. Its rows: a laying under a
   restart loop, with and without the mark, a unit stopped by the manager's word, and five of the seven rows of a hold,
   the fill to the spool's budget behind a held record log among them.
3. The first form with four scratch lines by which the in-memory runner refuses each submit while a named file stands.
   The binary's sha256 opens `b7781284`. Its rows: those of a refused submit alone.

Every row that neither these lists nor its own bullet puts on a built form, and that names no other commit, ran on
`7ca134c7b9d6` itself.

- **The lease (steps 3 to 6).** Beside a live service the copy under the lease ended at status 1 with nothing copied in 22
  of 22 tries, and on a stopped root at status 0 in 10 of 10. The ends of `flock` at an absent name and at a file inside
  the data directory, and the answers of `fuser -v` and `lslocks`, are measured as step 3 states them.
- **A copy with no lease.** Of 30 copies taken beside a running service under a feed, one run a row, 25 held every key
  answered ahead of the copy, 3 were refused at their start by the line on the stored cursor, and 2 started healthy over
  events whose payloads are gone. This is why the copy aside is taken under the lease.
- **A statement and a check with no lease.** Beside a fed service the statement alone left the record store's log under
  1 MB. The integrity check held the log open and grew it: the first check, on files out of the cache, ran 214 s and the
  log reached 268 MB (record store 539.5 MB). No answered arrival was lost in either row. Such a command holds the
  service's work for as long as it runs. In two rows the log stood at its bound of 256 MiB for 65 s and for 32 s, the
  service handled nothing meanwhile, and behind the reader's end every answered goal was handled, 12,000 of 12,000 and
  24,000 of 24,000.
- **The tell of such a hold.** The health file, standard error and the `status` of the health document (`GET /v1/health`;
  `HealthFile::document`, `crates/tod/src/serve/health.rs`) do not tell it. The document's `host_ms` against the clock
  does. In seven rows, five on the second built form and two on `7ca134c7b9d6` itself, the document stood up to 331 s old
  while it read `healthy`, and its `state` first read `stale` 85 to 390 s behind the start of the hold. Every post was
  answered 202 through a hold of 600 s and handled behind its end.
- **The question (step 2).** Of 18 layings of a newer main file beside an older log, every check passed in 7 of the 7 where
  the later life had not made the main file longer; in 3 of those 7 the later life only repeated old keys. Where it had
  made the file longer, the engine told 11 of 11: the statement ended at status 11 in 9, and in 2 the statement passed,
  `tod status` ended at status 0, a start served, and the integrity check alone told a broken index. That the file's length
  sorts the two is a reading of these runs.
- **The statement (step 4).** On cut pages with no file laid by hand the root lost no answered arrival, at 8 stops of 8. At
  `7be82d48`, on three layings of a newer main file beside an older log, the statement ended at status 11, and again at
  status 11 when it was run again, 3 of 3; no start came up, and the copy put back stood byte for byte.
- **The checks (step 5).** Of twelve layings of a newer main file beside an older log, one passed the statement, the quick
  check, `tod status` and the start, and the integrity check alone told two of its indexes as broken.
- **The time of a check.** On a record store of about 540 MB that the host had read since its start, the integrity check
  took 1.65 to 1.71 s and the quick check 0.62 to 0.68 s. The first check on a root just put back from a copy by reference,
  whichever check it was, read the whole store from the device and took 66.3 to 67.5 s with no line meanwhile. Neither
  figure is a bound.
- **`tod status` on a stopped root.** The first word at status 0 folds the three logs: the main files change, and the logs
  and index files of the record store and the blob store leave. A later one changes the spool's index file alone, and the
  first one behind the source's turn to stale writes the record store again. A root read so starts and serves. A root put
  back from a copy on which the word was run passed every check and served at 12 stops of 12. In eight measured refusals
  at status 1, the bytes compared before and after the word were unchanged.
- **The laying (steps 6 and 7).** With the mark, a start and `tod status` refused at status 1 and changed no byte of the
  data directory; behind its removal the start read healthy and the copy aside kept its bytes. These rows, and the start
  between the main files and the logs that step 6 names, ran on `7ca134c7b9d6` itself. The first built form repeated the
  put-back under the mark and the start between the main files and the logs, one row each, and read the same. The stated
  rows laid the mark as an empty file. One row more made it by `mkdir`, as step 6 words it: a start and `tod status` were
  refused with the same two lines, no byte of the data directory changed, and behind `rmdir` the start read healthy. That
  row ran on `7ca134c7b9d6` unchanged with the second build (`b5f71619`). `mkdir` refuses a mark that stands (measured).
  The look at the name judges no kind (`stores::stands`, `crates/tod/src/stores.rs`). In five rows a root of 2.1 GB laid
  by `cp` in its own order landed inside 227 to 241 ms, and no start of a restarting unit fell inside a laying: that is no
  proof that none can, and the mark and the stop word stay the guard. These five rows ran on `7ca134c7b9d6` itself with
  the second build (`b5f71619`), the service as the measurement's own child under a unit of the user's manager: four at a
  restart interval of 2 s, and one at 100 ms with the start limit off. The first start behind a laid copy, which step 7
  states, was read in the same five rows, on that tree and by that build.
- **A unit's restarts (steps 1 and 6).** With the word `serve`, under the user's manager and with no mark, a unit with a
  restart interval of 1.9 s or more never reached the default start limit and was started 0.7 to 4.3 s into a laying, in 13
  rows of 13, and with the limit turned off 0.3 s into it. A unit stopped by the manager's word stayed out, in 3 rows of 3.
  With the mark each restart stayed out, and the mark's removal was then the start, 0.7 to 1.4 s on, in 3 rows of 3. The
  last two sets of three rows ran on the second built form. In two further rows under the mark, on the first built form,
  at an interval of 5 s the removal was the start, 4.1 s on, and at the manager's default interval the unit had failed at
  its start limit 1.4 s on and waited for a word.
- **Five failed layings (step 6),** one run each, on `7ca134c7b9d6` itself. A missing source, a main file cut short and
  empty spool files are refused by their lines. The other two are the ends that step 6 names; the root of the first lacked
  the ten keys answered ahead of the copy. The row of a full volume is a stand-in that writes a set count of bytes. The
  first built form repeated two of the five, the volume's and the spool's, and read the same.
- **A damaged record store (steps 4 to 6).** On a record store with two zeroed pages the statement of step 4 passed with
  `0|0|0`, the integrity check of step 5 told the damage at status 11, and the laying of step 6 brought a healthy start
  with 25 of 25 keys handled. This is one row, on `7ca134c7b9d6` unchanged with the second build (`b5f71619`). A start on
  that store wrote its start line and then its refusal, as step 2 says. Two refusal lines that step 5 does not list were
  read in that row, `tod status: the status read failed` and the line of step 2 that ends with `corrupt error, code 11`;
  both fall under "Any other line: stop".
- **What the reads print (the state, steps 2 and 4).** The opening of a line under `journalctl -o cat` and in the plain
  form, the health file written anew by each start, and the first line of `sqlite3` at a terminal are measured as those
  places state them, in the plays' rows on `7ca134c7b9d6` unchanged, with the host's `sqlite3` 3.40.0.
- **The lines played.** Twice a script that says each act by its wording in this file and in `the-replacement-word.md`
  played both procedures under a unit of the user's manager, each time at a head of these files. At `c8583683` it played 43
  acts on a sound stopped root, each good end as the lines state it, both procedures to a healthy start, and all 25
  answered keys were handled. At `a5a55558` it played 54 acts: the same on a sound root, then on a record store with two
  zeroed pages, then through step 6, step 7 and the second procedure. Each act that `a5a55558` had changed was played, and
  all 25 answered keys were handled.

  In every play the unit started the measurement's own test program, which runs the serve entry of the package's library
  on the tree of `7ca134c7b9d6` unchanged, since the binary of that tree holds no word `serve`. `tod status` and
  `tod replace-spool` ran from that tree's built binary, the second build (`b5f71619`). The receipt names the head of the
  lines and that build.

  Not played: a root refused by the word `rows` in fact, a start with no trust anchor, the bad ends of steps 4 and 5 but
  for those of the damaged record store above, the other rows of the word's table, and a left-over `spool-next-<ms>`.

**Not measured:** a pair made with the page count alone moved, which would show what sorts the statement's ends after a
laying by hand; a volume that is full in fact; a start refused by the word `rows` in fact, with the order of its lines;
the command of step 2 on a unit whose service writes the start line itself; a start with no trust anchor; the time to
healthy of the first start behind a laid copy when it is left alone, and whether a sync behind the copy shortens it; a
copy laid from another volume; the end of step 4 at another program's open of the store, which is read in SQLite's
documents; the ends at which steps 4 and 5 stop, which are read from what each command needs.
