# A start refused by the word `rows`

## The state

A start of the service ended at status 1 with this line on standard error (`stores::Error::Told`,
`crates/tod/src/stores.rs`):

    tod serve: stores: <data>/records/store.db: the main file and its log are not of one life (rows); lay the whole directory of one copy

or `tod status <data>` ended at status 1 with the same line, in which `tod status: the stores did not open: ` stands in
the place of `tod serve: `. `README.md` says how to read `<root>` and `<data>`, and a start's line names `<data>` by its
absolute path (`resolve`, `crates/tod/src/stores.rs`).

A start's line stands in the unit's journal at the level of an information line, so read the journal at every level:
`journalctl -r -o cat -u <unit>` prints the newest line first. With `-o cat` a start's line opens with `tod serve: `,
while each line of the plain form opens with the date, the host and the program's name (measured).

With `cover`, `index` or `tail` in the brackets, or where the line names any file but `<data>/records/store.db`, take
steps 1, 3, 6 and 7. Such a line can name a file of the blob store, or of the spool with `spool: ` for `stores: `.
The line with `(tail)`, which holds `the volume lost writes`, was also read behind one changed byte of the record store's
main file, which the measurement laid, with no fault of a volume. `cover` prints the line above with its own word. The
texts behind `(index)` and `(tail)` are longer (`act`, `crates/tod/src/stores.rs`), here for a start on the record store:

    tod serve: stores: <data>/records/store.db: the main file and its log are not of one life (index): a page that the index counts as copied does not stand in the main file as its frame in the log holds it; the volume lost writes, or the files were put back from copies of two ages; lay the whole directory of one copy
    tod serve: stores: <data>/records/store.db: the main file and its log are not of one life (tail): the main file does not hold the pages that the last whole pass of this log wrote, and events handled ahead of that pass may be absent from this volume; the volume lost writes, or the files were put back from copies of two ages; lay the whole directory of one copy

Behind a refusal by `index` or `tail`, or one that says that a store's log does not stand on the volume, run no word and
no start of a build older than the one that refused on that root until a whole copy is laid
(`docs/decisions/564-a-start-keeps-a-whole-store-and-tells-a-lost-pass.md`, "An earlier build"). One start prints the
line on the log, and a later start can print `index` in its place. `tod version` can print the same line for two builds.
Where you cannot say which build refused, or which build a command runs, run no `tod` and start no service on that root
until the copy is laid.

**One line by `index` takes no whole copy.** This entry holds only where the line names a file of the blob store,
`<data>/blobs/<compartment>.db`, and the start or the word ahead of it ended with
`stores: <data>/blobs: the blob of no bytes does not read back: unavailable: the compartment's file: set the synchronous level failed: other error, code 1`.
Such a root is no root for the whole copy of step 6: its log holds every frame, and the copy would throw away what the
root holds. A process held the engine's shared lock on that compartment's index, `<data>/blobs/<compartment>.db-shm`, which
had lost its end at a loss of power
(`docs/decisions/677-a-long-pass-of-a-compartment-s-log-is-synced-in-slices-behin.md`, "The limits"). Run no word and no
start on this root until that index file is taken away with no process on it. The way out, read on files laid by hand and
not played on a host: take steps 1 and 3, and keep the copy aside. With root's rights `fuser -v "<the path of that index>"`
names each process that has the index open, the one with the lock among them. End each by "A holder of a compartment's file" of
step 5. Then say the same read of that index again. Behind its status 1 with no line take that one index file away,
and no other file, and run check 3 of step 5. At its good end go on to step 7. At any other end, stop.

**Warning:** where no such line stood ahead of the line by `index`, leave the index file where it is. There a removed index
hides a pass that the volume lost, and the root needs the whole copy.

**Three lines end at the copy aside.** Each names a log that the refusal kept:

- A start, `tod status`, `tod replace-spool` or `tod pause` ends with a line that holds
  `whole commits stand in this compartment's log behind a frame that fails` (`LATER_COMMIT`,
  `crates/tod-blob-fs/src/write.rs`). Behind two power cuts inside two puts over a long log of a compartment (4,096 frames or
  more that its index does not count as copied, about 2 MB), this line can stand on a root that lost no answered put (laid from
  files, not played;
  `docs/decisions/682-a-stop-and-a-first-use-leave-a-compartment-s-long-log-in-pla.md`, "The limits"). The copy aside
  keeps the root whole. Lay no older copy over it on this line alone.
- A service that came up ends with
  `tod serve: stores: <data>/blobs: find no whole commit behind a frame that fails failed: other error, code 0`
  (`BEHIND`, the same file; `Faults::named`, `crates/tod/src/serve/run.rs`): it met such a log in a compartment other
  than that of the intake's root scope.
- A start, `tod status` or `tod replace-spool` ends with
  `spool: <data>/spool: the stored cursor <n> stands past the last position <m>`. The line names no source: it can stand
  for the cursor of `intake`, for that of `triage` or for that of a stored project. The act is the same for each, the copy
  aside and then the stop.

**Two more lines end there, read in the code and not played.** Each names a log that the refusal kept:

- A start, `tod status` or `tod replace-spool` ends with
  `spool: <data>/spool: whole commits stand in the spool's log behind a frame that fails; copy the data directory aside with the service stopped and run no word on this root`
  (`CommitsBehindFailingFrame`, `crates/tod-intake-spool/src/error.rs`;
  `docs/decisions/587-the-spool-s-open-refuses-a-log-with-an-answered-append-behin.md`). The log is `spool/spool.db-wal`.
- A start, `tod status` or `tod replace-spool` ends with
  `stores: <data>: the record store's adapter refused the store: whole commits stand in the store's log behind a frame that fails; copy the data directory aside with the service stopped and run no word on this root`
  (`CommitsBehindFailingFrame`, `crates/tod-store-sqlite/src/error.rs`;
  `docs/decisions/577-an-open-of-the-record-store-refuses-a-log-with-later-commits.md`). `tod pause`, `tod resume` and
  `tod cancel` end with the same line without `stores: <data>: `. The log is `records/store.db-wal`.

**Four more lines end there.** The forms of the record store and of a compartment were each played once on a copy, by an
operator session that built none of these lines, and the form of the spool was read in the code alone. The last entry
says what was read of it. Each names a log that the refusal kept
(`docs/decisions/598-an-open-refuses-a-log-whose-first-block-does-not-stand-as-it.md`):

- A start, `tod status` or `tod replace-spool` ends with
  `stores: <data>: the record store's adapter refused the store: the first block of the store's log does not stand as it was written; copy the data directory aside with the service stopped and run no word on this root`
  (`FirstBlockNotAsWritten`, `crates/tod-store-sqlite/src/error.rs`). `tod pause`, `tod resume` and `tod cancel` end with
  the same line without `stores: <data>: `. The log is `records/store.db-wal`.
- A start, `tod status` or `tod replace-spool` ends with
  `spool: <data>/spool: the first block of the spool's log does not stand as it was written; copy the data directory aside with the service stopped and run no word on this root`
  (`FirstBlockNotAsWritten`, `crates/tod-intake-spool/src/error.rs`). The log is `spool/spool.db-wal`.
- A start, `tod status` or `tod replace-spool` ends with
  `stores: <data>/blobs: the blob of no bytes does not read back: unavailable: the first block of this compartment's log does not stand as it was written; copy the data directory aside with the service stopped and run no word on this root`
  (`NOT_AS_WRITTEN`, `crates/tod-blob-fs/src/write.rs`). The log is that of a registered source's compartment,
  `blobs/<compartment>.db-wal`, and the line does not name the compartment.
- A service that came up ends with
  `tod serve: stores: <data>/blobs: find the log's first block as it was written failed: other error, code 0`
  (`FIRST_BLOCK`, the same file; `Faults::named`, `crates/tod/src/serve/run.rs`): it met such a log in a compartment,
  which the line does not name. Over such a log of the store's own compartment, a `tod pause` of a store that is not
  paused ends with
  `tod pause: a store is unavailable: unavailable: the first block of this compartment's log does not stand as it was written; copy the data directory aside with the service stopped and run no word on this root`
  (`NOT_AS_WRITTEN`, the same file; `unavailable`, `crates/tod/src/operator.rs`). Until then such a root starts healthy, and
  `tod status` passes it with no alert. On a stopped root the pause ended so and changed no file, read once on a made root.
  Said through a running service it ends the service `unhealthy` with the reason `stores`, with every answered delivery in
  place (not played through a front, nor with a block that a device lost).

At each of the nine set the names, take step 1, and take the copy aside by step 3 where no copy of this recovery stands.
Then stop, and hand over the path of the copy with the line. Take no step 6 and no step 7. That copy holds the bytes as
they were refused, so it is not the deployment's own copy that step 6 asks for. Say no closing `tod status`, and run no
word and no start of any build on this root, with the copy taken too:

- A build older than the refusal undoes what it kept. Where it reaches the first use of that compartment, it comes up
  healthy without the blobs behind the frame and empties the compartment's log. Behind the line on the cursor it is
  refused by the same line, and it has emptied the spool's log by then. Behind the line on the spool's log and behind the
  one on the record store's log it empties that log at its first word that opens that store, so the copy of the data
  directory comes ahead of a word of any build. `tod version` can print the same line for two builds.
- A `tod status` at status 0 and a start that reads healthy clear neither of the first two lines: both read the empty blob
  in the compartment of each registered source alone, so a first-use fault can stand in another compartment. Keep the
  copy and stop.

What the copy holds: behind the first line the compartment's log and file keep their bytes. From ticket 623 on, a start,
`tod status` and `tod replace-spool` keep the spool's log at that line too, and an index can change
(`docs/decisions/623-a-refused-start-or-word-keeps-each-store-s-main-file-and-log.md`). That rests on cases of
`crates/tod/tests/service/refused_root.rs` and was not played on a host. An earlier build opens the spool ahead of that
line, so by then the spool's log is empty. The frames of a sound log stand in `spool.db`, and the copy holds the spool as
that word left it. `tod pause` opens no spool. Behind the line on the spool's log that log and `spool.db` keep their
bytes, and behind the line on the record store's log that log and `store.db` keep theirs.

## Set the names

    data=$(realpath -e "<root>/var/tod/data") && at=$(date -u +%Y%m%dT%H%M%SZ) && test -d "$data/records" && echo "$data $at"

Good end: status 0 with one line, the path and the time. Any other end: the path is wrong; correct it and run the command
again. Write both values down as printed. A new shell sets the same two first, `data="<the path>" at="<the time>"`, and
`copy` by its own command of step 6. Where the shell answers a command with a line on `data`, `at` or `from`, the command
did not run: set that name to the value that you wrote down, and run the command again.

**Where the host restarted** ahead of the copy of step 3, begin again at step 1. Behind that copy and ahead of step 7, no
status that you read before the restart counts: a copy can be short, the mark of step 6 can be gone, and the boot can
have started the unit. Take step 1 again, then stop, and keep every copy and every moved directory. Behind act 5 of step 6
this stop takes "The hand-over of a stop" of that step too. A `sync` said behind the restart shows nothing of such a copy.

## 1. Stop the unit

    systemctl show -p ActiveState,SubState,MainPID <unit>
    systemctl stop <unit>
    systemctl show -p ActiveState,SubState,MainPID <unit>

Read the manager's state first: a unit with a restart policy can stand between two starts. Good end: the stop ends at
status 0, and the second reading holds `MainPID=0` with `ActiveState=inactive` or `ActiveState=failed`. The restart policy
starts nothing behind this stop (measured). Hold off everything else that starts the unit until step 7, such as a timer,
a deployment or, where the unit is enabled, a boot of the host: at `ActiveState=activating` one of these started it, so
hold that off, and take this step again. Any other end: stop.

## 2. The one question

Was any file of `<data>/records` laid, copied or restored by hand since the service last ran?

Count from the last start that read healthy: a refused start is no run. A restore by a tool counts as by hand.

Behind a refused start no read of the health file gives that last healthy one, since each start writes the file anew
(measured). The journal gives it. A start that comes up writes the line `tod serve: started on <address>` to standard
output, behind its `healthy` in the health file (`STARTED` and `entry`, `crates/tod/src/serve.rs`). The line says that
this start opened its listener. It does not say that the start went on to serve: a start on a record store with two zeroed
pages wrote it and then the refusal below (measured), and at such a fault the health file reads `unhealthy` with the
reason `stores` (`ended`, `crates/tod/src/serve/run.rs`):

    tod serve: stores: <data>/records: read failed: corrupt error, code 11

So a start counts as the last one that came up where its process wrote the start line and no refusal line, neither ahead
of the start line nor behind it. A line that step 7 names as one of a running service is no refusal line. A thread of its
own writes the start line, so the code sets no order between the two (`announce`, `crates/tod/src/serve.rs`). This
command prints each start line with its time, the newest first (measured, on systemd 252):

    journalctl -r -o short-iso -g 'tod serve: started on ' -u <unit>

Go through the start lines from the newest on. For each, print the lines of its process, the oldest first, with the process
id that the start line's own entry prints in brackets behind the program's name (measured):

    journalctl -o short-iso -u <unit> _PID=<pid>

A process of another boot can have had the same id. Its lines stand apart behind a line `-- Boot <id> --`: read those of
the start line's own boot alone. A second process with that id inside one boot can only add a refusal. That sends you to
an earlier start line, which only widens the question.

Take the first start line whose process wrote no refusal line. On a record store with two zeroed pages the start line
stood ahead of the refusal, in three rows of three. A start refused by the word `rows` wrote no start line, in two rows
of two, so in the unit's journal its refusal stands behind the manager's start line alone (measured). A start with no
trust anchor writes the same start line and reads `unhealthy` with the reason `gate`.

Where a record of your own holds the last healthy start, count from that record. Otherwise the answer is "not sure" where
the command prints no line, where the process of each start line wrote a refusal line too, or where you cannot say that
the start had its trust anchor.

- **No:** step 3, then steps 4, 5 and 7.
- **Yes,** a newer file or an older one: step 3, then steps 6 and 7.
- **Not sure:** the answer is yes.

This question is the only guard. After a laying by hand, the statement of step 4 can pass every check of step 5 and leave
a root of two lives that nothing tells (measured). In the measured runs nothing told a later life that had not made the
main file longer, as one does that only repeats old keys or changes rows in place. The checks tell one in two cases
alone (both played on roots laid by hand). The later life changed a page inside the older length that the kept log does not
name. Or it took a delivery: `tod status`, read in this page's order, then refuses by the line on the acknowledged position
(step 5). Else the start works a task that the later life had cancelled. The laid file is the one that looks
most like the right one. Laying a whole copy loses the arrivals since that copy, and takes back each `tod pause`,
`tod resume`, `tod cancel` and `tod spend` said since: a loss that the age of the copy bounds. On a configured root an unfinished
task can run another session and incur another charge after a resume. The spend record and the reports fall back to the copy's:
step 6 says where both stand.

## 3. The copy aside

Behind step 1 hold off each launcher of an independent writer or reader, and start none of them again until step 7. Quit no
such program ahead of this read, since its own quit can lose what the kill of *End* keeps (`README.md`).
Read the holders with root's rights, since without them status 1 with no line is no proof here (`README.md`):
`fuser -v "${data%/*}" "${data:?}" "$data"/* "$data"/*/*`. Take its rows by act 1 of step 6: a mount point first, then *End*, up to its good end. An
empty reading only describes that instant. If you cannot keep other programs
off the root throughout recovery, stop before copying: a standalone spool writer does not take the directory lease.

For each copy, **open the flush session** before starting `cp`. In a second terminal set `data` to the recorded absolute
path and run `: "${data:?}" && xfs_io -r "${data%/*}"`. This opens the destination's parent on its XFS volume. At the
`xfs_io>` prompt type `help syncfs` and verify that the command exists. Leave the session open. Use Linux 5.8 or later,
as `uname -r` prints it, where `syncfs(2)` reports filesystem writeback errors since the last call on that descriptor.
Stop if unavailable.

To **finish the flush**, after `cp` succeeds type `syncfs` at that same prompt. Good end: the prompt returns without a
diagnostic. Then type `quit`. On any error, interruption or lost session, stop; do not open a new session to certify an
earlier copy. A plain `sync` does not report writeback errors. Neither a successful flush nor `cp` verifies backup contents.

On an XFS volume that shares blocks the copy can share its blocks with `<data>`. `xfs_info <mount point>` prints
`reflink=1` for such a volume, and `df -h "$data"` prints the mount point in its last column. On `<data>` itself, where it
is no mount point, `xfs_info` ends at status 1 with `Is a directory` (measured). On any other volume `--reflink=auto`
writes every byte, with no line that says so. There see first that `df -h "$data"` shows more
room than `du -sh "$data"` takes (not measured), and stop where it does not.

    test ! -e "$data-aside-${at:?}" && test -d "$data" && flock -n "$data" cp -a --reflink=auto "$data" "$data-aside-$at" && echo "$data-aside-$at"

The service holds an exclusive advisory lock on the directory `<data>` itself while it runs, and a word of `tod` takes it
for its run (`stores::lock_within`, `crates/tod/src/stores.rs`). This lock is *the lease*, and a command behind
`test -d "$data" && flock -n "$data"` runs *under the lease*.

- **Good end:** status 0 with one line, the absolute path of the copy just made. Record it. The copy is the way back on
  both answers: keep it until "Cleanup after recovery" lets you remove it.
  Then finish the flush before step 4 or step 6. Do not change the root unless the flush succeeded.
- **Status 1 with no line,** here and at each later command under the lease: nothing was run, because another process
  holds the lease. Go no further until the holder has ended, of itself or by *End*: with root's rights `fuser -v "${data:?}"` names it (*the
  read of the holders*, `README.md`), and `lslocks` read by the root's path answers nothing (measured). Without root's
  rights `fuser` names no service here, so read the unit's main process by the two commands that `README.md` gives. Then
  run the command again. Behind a copy that ended so, type `quit` in the flush session, and open a new one ahead of the
  next copy. Where `fuser` with root's rights names no process, a `test` ended the command, or the holder has ended since.
  Where `<data>` is no directory, set both names to the values that you wrote down. Where the copy's name stands already,
  set a new `at` by the command of "Set the names", which sets both names, and write both down. Then, and where neither is
  so, run the command again once. At the same end again, stop.
- **Any other end,** or an end that you did not read: stop. The name can hold a part of a copy. A later try sets a new
  `at` by the command of "Set the names".

The test stands ahead of `flock` because status 0 proves the lease only where the path is the data directory itself. At
an absent name in a directory that stands, `flock` makes an empty file, runs the command with no lease and ends at status
0, and that file refuses a later start while `<data>` is absent. At a file inside the data directory it ends at status 0
beside a live holder (measured).

Run no `tod status` on this copy. Even on a sound copy the word can rewrite files. Status 1 does not prove that the bytes
are unchanged: `status` can commit an alert before its output fails (`crates/tod/src/operator.rs`).
Read the files of a compartment on a copy made for that read alone, since the engine's own program changes them at its
close: it copies the log into the main file and removes the log and the index.

## 4. The statement

Only where the answer of step 2 is no. See first that the host's `sqlite3` reads the store's tables, which are `STRICT`
(`crates/tod-store-sqlite/src/layout.rs`):

    env sqlite3 -init /dev/null :memory: "CREATE TABLE probe (a INTEGER) STRICT;" < /dev/null

Good end: status 0 with no line, which 3.37.0 and later give (https://www.sqlite.org/stricttables.html). It opens no file
of the root, and `env` finds the program on the path as `flock` does, past an alias of your shell. At any other end, stop:
an older `sqlite3` ends at an error on such a table (the same page), and its status then says nothing of the store's
bytes. Run this command again in each new shell, ahead of the check of step 5 too. Its good end is measured, and an older
`sqlite3` is not. Then the statement:

    test -d "$data" && flock -n "$data" sqlite3 -init /dev/null -noheader -list -separator '|' "$data/records/store.db" "PRAGMA wal_checkpoint(TRUNCATE);" < /dev/null

The input is `/dev/null` because at a terminal, without it, the host's `sqlite3` prints a first line
`-- Loading resources from /dev/null` ahead of its answer (measured), and that line is no part of the answer.

- **Good end:** status 0 with the line `0|0|0` (https://www.sqlite.org/c3ref/wal_checkpoint_v2.html).
- **Status 1 with no line:** as at step 3.
- **Status 11,** behind the good end of the first command: a failed check: step 6. Do not run the statement again: that
  does not help (measured).
- **A line that opens with `1|` (https://www.sqlite.org/pragma.html#pragma_wal_checkpoint) or holds `database is locked`,**
  the engine's text for a busy file: another program has the store open and blocked the statement.
  With root's rights `fuser -v "$data/records/store.db"` names it. End it by *End*, and run the statement again, which then gave
  `0|0|0` (measured). Where that read names no process, the program can have ended: run the statement again once, and at
  the same answer again stop (not played).
- **Any other end,** such as a full disk, or an end that you did not read: stop. "Where steps 4 and 5 say stop", at the end
  of step 5, names the cures.

## 5. The checks

Take them in this order. Three good ends lead to step 7, and a failed check leads to step 6.

1. The integrity check:

       test -d "$data" && flock -n "$data" sqlite3 -init /dev/null -noheader -list -separator '|' "$data/records/store.db" "PRAGMA integrity_check;" < /dev/null

   Good end: status 0 with the one line `ok`. Any other answer at status 0, and status 11 behind the good end of the first
   command of step 4, is a failed check. Status 1 with no line: as at step 3. `database is locked`: the act of step 4 for a
   busy file, its one retry among them, with this check in the place of the statement. Beside a program that held the store
   exclusively the check ended at status 5 with `Error: in prepare, database is locked (5)`. Behind the read of the holders
   and the end of that program, which the operator had started, it printed `ok` (played). Any other end: stop.

   This check counts above the rest: in measured runs it alone told a wrong act that `tod status` and a start read as
   sound. `PRAGMA quick_check;` does not stand in its place (measured). On a sound store the check prints nothing until it
   ends, and it is slow on a root put back from a copy by reference (measured). Let it end. No time counts as hung.

2. The log is absent or holds 0 bytes:

       (
           test -n "${data:-}" && test -f "$data/records/store.db" && test -r "$data/records/store.db" || exit 2
           wal=$(find "$data/records" -maxdepth 1 -name store.db-wal -printf '%y:%s') || exit 2
           case "$wal" in ''|f:0) exit 0;; f:[1-9]*) exit 1;; *) exit 2;; esac
       )

   Status 0: the directory was listed and the WAL was absent or an empty regular file. Status 1: a regular WAL still
   held bytes; take step 6. At any other end, stop and verify the recorded path, the main file and directory access.

3. The word, with no front named, so that it reads this root and asks no running service (`forward::held`,
   `crates/tod/src/forward.rs`). It takes the lease itself, so run it without `flock`:

       env -u TOD_FRONT_FOR tod status "${data:?}"

   Good end: status 0. Where a start was refused, the line `service status=unhealthy reason=stores ...` (`service`,
   `crates/tod/src/render.rs`) is the last word of that start and stands until the next one. `process=gone` on that line
   says that the process that wrote the health file has ended, and `at_age_ms` is the age of its last write. By the code
   (`beside`, `crates/tod/src/serve/health.rs`) a health file that stands and does not read prints
   `service status=- reason=- pid=- process=- at_age_ms=-`, and an absent one prints no `service` line. The good end stays
   status 0 at both. The next start that successfully writes `starting` replaces or creates the file. A refusal at the
   root lock returns before that write and leaves the file as it was (`wire`, `crates/tod/src/serve/wire.rs`). The word
   writes on a stopped root too: point 3 of the copy page (`a-copy-of-the-data-directory.md`) says what.

**The line of a refusal,** at this word and at the start of step 7, is read so:

- It holds `are not of one life`: a failed check.
- Status 3, or a line that ends with one of these: a program holds the root or one of its files, but for the second and
  the third cause below.
  `another process holds the root` (`wire`, `crates/tod/src/serve/wire.rs`), whose lock stands on `<root>/var/tod`, the
  first path of each command below,
  `another process holds the lease` (`set_up_held`, `crates/tod/src/serve/setup.rs`),
  `no sole lease stood on <file> or its log` (`stores::Error::Held`, `crates/tod/src/stores.rs`),
  `hold the live spool failed with code 0` (`LIVE`, `crates/tod-intake-spool/src/lib.rs`),
  `read the application id, the layout number and the base failed with code 5` (`CHECK`, the same file). The last text
  needs a spool's log that holds bytes, on a host that proves no lease.

  Behind a refused start stop the unit first, by step 1: under a restart policy the read can name the unit's own next
  start. Then read the holders with root's rights (*the read of the holders*, `README.md`). At a line that names no file
  (played without the path of `spool.db` and with no root's rights):

      fuser -v "${data%/*}" "${data:?}" "$data/spool" "$data/spool/spool.lock" "$data/spool/spool.db"

  At the line that names one, with that file's path in both places (not played). Where no line named one,
  `<data>/records/store.db` stands there, as the play at `92a9c3140e05` typed it:

      fuser -v "${data%/*}" "${data:?}" "$data/spool" "$data/spool/spool.lock" "$data/spool/spool.db" "<file>" "<file>-wal"

  - **A row names a process:** it is the holder, but for the two rows that `README.md` sets apart. End it by *End* there. Then run the word
    or the start again.
  - **No row names one, a start ended with `hold the live spool failed with code 0`, and the name `spool/spool.lock` is
    absent:** that is the second cause of that line. No line of these pages and no code gives a command for that read alone:
    look for `spool.lock` in a listing of `<data>/spool`. The listing alone decides: the name is absent where the listing
    ended at status 0 and shows no entry of that name, a link among them. A line of `fuser` that the name does
    not exist does not decide it, since `fuser` follows a link and prints that line for a link with no target too (PSmisc
    23.4, on a path outside a root). No read of the holders ran on such a root. At this row the status of `systemctl start`
    tells nothing, and the health file and the unit's lines do: with the file absent it ended at status 0 under a unit with
    `Restart=on-failure`, and the program ended at status 1 about 5 s later with this line (played).

    The remedy is a new empty file of that name, a regular file of mode 0600 with no second hard link
    (`docs/decisions/161-an-opener-holds-spool-lock-for-the-length-of-open.md`), which
    belongs to the user that the service runs as. Make it as that user, with the unit stopped (played once):

        : "${data:?}" && ( umask 077 && set -o noclobber && : > "$data/spool/spool.lock" )

    Good end: status 0 with no line. The play read the file back as a regular empty file of mode 600 with one link, the
    service's user as its owner. At any other end, stop. Then run the start again. Good end: the start enters, and the
    health file reads `healthy` twice by step 7 (played). At the same line again, stop. The remedy was decided on one root
    (`docs/decisions/629-a-cancel-with-no-task-on-a-laid-root-is-read-by-its-arrival.md`), and the root of the play at
    `92a9c3140e05` is a second.
  - **No row names one, a start ended with that line, `spool.lock` stands, and the root took no delivery:** run the start
    again once, since the holder can have ended. At the same line again the third cause of the line can stand: a spool's
    file that a hand put into the journal mode `delete`. `tod replace-spool` answers there that nothing is to replace. Take a
    fresh root, since a copy of this one holds the same file (not played).
  - **No row names one, in every other case,** a `spool.lock` that stands among them, as a file or as a link: the holder can
    have ended. Run the word or the start again once. At the same line again, stop. Leave a `spool.lock` that
    stands as it is: the name does not show that a program still holds the file or that a start can use it, and the remedy
    was read with the name absent alone.
- It ends with `empty the compartment's log failed: busy error, code 5` (`EMPTY`, `crates/tod-blob-fs/src/write.rs`). A lock or a
  read of another process on that compartment gives it. So does the word of an unsynced copy that stands set in the index, or an
  index that does not read behind the second write (`unmarked` and `first_use`, the same file): the line proves no other process.
  Where file leases work, a process with the main file or the log open beside a log that holds bytes is told first, by
  `no sole lease stood`. The refusal loses no answered delivery. Behind a refused start take step 1. Then run with root's rights:

      fuser -v "${data:?}"/blobs/*

  End each process that it names, by the paragraph below. Behind status 1 with no row run the word or the start again. At the same
  line with no row there, stop (played once at each of the two lines, on a half-made copy laid by hand).

  **A holder of a compartment's file,** `<data>/blobs/<id>.db` with its `-wal` and `-shm`, on a stopped root. A program that you
  started ends by `kill -KILL <pid>` alone, with the id that the read printed. At a program of another, stop, and hand over that
  its owner ends it by KILL alone. A clean last close, as at its own quit or a handled TERM, can take the log away with no sync of
  the main file. A later loss of power, or a write of that file that had failed ahead of it, can then lose answered payloads
  (decision file 677, "The limits"). KILL leaves the log. Good end: the same read names no process. Go back to the step that sent you.
- It ends with `spool: <data>/spool: the stored cursor <n> stands past the last position <m>` (`first_steps`,
  `crates/tod/src/serve/setup.rs`, and `registered_in`, `crates/tod/src/serve/wire.rs`), or it holds
  `whole commits stand in this compartment's log behind a frame that fails` (`LATER_COMMIT`,
  `crates/tod-blob-fs/src/write.rs`), `whole commits stand in the spool's log behind a frame that fails` (`compare`,
  `crates/tod-intake-spool/src/lib.rs`), `whole commits stand in the store's log behind a frame that fails` (`inspect`,
  `crates/tod-store-sqlite/src/lib.rs`), `does not stand as it was written` (`inspect`,
  `crates/tod-store-sqlite/src/lib.rs`; `compare`, `crates/tod-intake-spool/src/lib.rs`; `NOT_AS_WRITTEN`,
  `crates/tod-blob-fs/src/write.rs`) or `find the log's first block as it was written` (`FIRST_BLOCK`,
  `crates/tod-blob-fs/src/write.rs`; `Faults::named`, `crates/tod/src/serve/run.rs`): take "Three lines end at the copy
  aside" of "The state". Behind a start so refused the health file reads `unhealthy`, with the reason `spool` for the
  first and the third line and `stores` for the second and the fourth. For the lines on a log's first block the reason is
  `spool` where the log is the spool's, and `stores` where it is the record store's or a compartment's
  (`docs/decisions/598-an-open-refuses-a-log-whose-first-block-does-not-stand-as-it.md`, "The refusals"; and
  `unhealthy`, `crates/tod/src/serve/run.rs`, behind a service that came up).
- It ends with one of these eight lines, each read at a refused start behind a fault that the measurement laid (measured
  at `c3beb43abe59`): stop, and name first the files that stand behind it here.
  - `spool: <data>/spool: the acknowledged position <n> stands above the stored cursor <m>` (`spooled`,
    `crates/tod/src/serve/wire.rs`): the health file's reason is `spool`, and the fault can stand in the record store's
    log, `records/store.db-wal`, which was gone, empty or cut to 20 bytes in three rows. Or the root holds two lives
    (step 2).
  - `the record store's adapter refused the store: compare the log with the engine's index failed: other error, code 0`
    (`COMPARE`, `crates/tod-store-sqlite/src/lib.rs`): the header of `records/store.db-wal`.
  - `compare the log with the engine's index failed: other error, code 0` on a blob compartment, with no
    `the record store's adapter` ahead of it (`COMPARE`, `crates/tod-blob-fs/src/write.rs`): the header of that
    compartment's log. The measurement did not record how this line opens.
  - `spool: <data>/spool: compare the log with the engine's index failed with code 0` (`COMPARE`,
    `crates/tod-intake-spool/src/lib.rs`): the spool's log, `spool/spool.db-wal`. The measurement names the store and not
    the fault.
  - `spool: <data>/spool: read the application id, the layout number and the base failed with code 26`, and the same with
    `code 11` (`CHECK`, the same file): the spool's main file, `spool/spool.db`.
  - `the blob store's adapter refused the store: NoMarker`, and the same with `Marker` (`enter`,
    `crates/tod-blob-fs/src/root.rs`): `blobs/LAYOUT`, gone or changed.
- It is the line below, at this word: an older binary left the store short of a layout step, which the word refuses and a
  start runs (`validate`, `crates/tod-store-sqlite/src/lib.rs`).

      tod status: the stores did not open: stores: <data>: the record store's adapter refused the store: run the pending layout steps failed: other error, code 0

  Start the service once and read it as started healthy (step 7), stop it by step 1, then run check 3 again and go on from
  its result. At the same line again, stop. The store loses nothing at this refusal. This row rests on the landed case
  `a_word_over_a_store_one_layout_step_short_is_refused_and_a_start_runs_the_step` (`crates/tod/tests/serve.rs`) and was
  not played on a host.
- Any other line: where the stores refuse a start while this word ends at status 0, run `tod check "${data:?}"` first. It
  tells a zeroed page of the index of a compartment's hashes, which the status word passes, by a line such as
  `tod check: not judged: blobs: page <n>`, and no zeroed page of the payloads (not played). Then stop.

**Where steps 4 and 5 say stop,** the root stays stopped, with the copy aside. Where the end names a thing of the host, such
as an absent or older `sqlite3`, a full disk, a file that does not open, or the process's mask or file size limit, cure it
and run the same command again. Any other end goes to whoever owns the deployment, with the command's whole output.

Under a stand-in that refuses writes and is no full volume (measured at `c3beb43abe59`), a start and a word ended with a
line that holds `I/O error, code 4874` or `I/O error, code 4618`, which do not say that a volume is full, and a start and
a running service ended with one that holds `full error, code 13` (`failed`, `crates/tod-blob-fs/src/error.rs` and
`crates/tod-store-sqlite/src/error.rs`). A volume that is full in fact was not read. At any of the three, read the room of
the volume first, by `df -h "${data:?}"` (this read and its two ends were not played). Where it shows no room, that is a
full disk: cure it as above, and remove no
copy and no moved directory of this recovery for it. Where it shows room, stop. More lines take the same read and its two
ends (read in the code). `I/O error, code 1546` is a failed `ftruncate`, which prints so on a full volume too. Code 1034 is a
failed sync by the engine, behind `empty the compartment's log failed: ` at a first use, `copy the compartment's log failed: ` or
`commit the payload failed: `. A sync of the store's own prints the system's number, such as `I/O error, code 5` (no `busy`) or
`full error, code 28`, behind `copy the compartment's log failed: ` or `sync the compartment's log failed: `.

## 6. The laying of one whole copy

This step loses the arrivals since the copy, and takes back each `tod pause`, `tod resume`, `tod cancel` and `tod spend`
said since.
It needs the deployment's own copy: a whole copy of `<data>` that the deployment took at an earlier time, while no process
held the root and the root read sound, by a command that ended at status 0. A record of the deployment has to say so,
since no read of a copy is sure to tell one that stopped ahead of its logs. Take the copy by
`a-copy-of-the-data-directory.md` and
stop here unless its record shows that nothing in it was added, changed or removed since the successful read back at point 3.
A copy taken then by the command of step 3, under the lease, is one form of it. The copy aside of this recovery is
no such copy, since it holds the bytes as they were refused. **With no such copy, or no such record, stop:** the service
stays stopped.

On a configured root (`a-first-configured-start-on-a-fresh-root.md`) this step loses more. If the restored task runs
another session after a resume, its calls can incur a second charge. The root's spend record falls back to the copy's, and the reports since the copy
are absent. The directory that act 2 moved aside holds that spend and those reports. A receipt is `line-<n>`, the number
of a report's line in `sink.jsonl`. That of a report written since the copy names nothing on the laid root, until a later
report there takes that number: from then on it names that other report, and the moved directory holds the one that it was
given for. That of a report whose whole line the copy holds still names it, whenever the receipt was given.

No file of a store is moved or removed by hand (`a-copy-of-the-data-directory.md`, point 6). No file of a copy is laid
into a data directory that stands (`a-copy-of-the-data-directory.md`, point 6). Status 0 of `tod status` behind a put-back
says nothing of the blob store where single files were laid (`a-copy-of-the-data-directory.md`, point 6).

    copy=$(realpath -e "<the directory of that copy>") && test "$copy" != "${data:?}" && test -f "$copy/records/store.db" && test -d "$copy/blobs" && test -f "$copy/spool/spool.db" && test -f "$copy/sink.jsonl" && echo "$copy"

Good end: status 0 with the path. The files and directories are those that a start asks for (`first_steps`,
`crates/tod/src/serve/setup.rs`). Write down when the copy was taken: the arrivals since then are the loss. At any other
end the path is wrong or the copy lacks a part: correct the path and run the command again, or stop.

Where that copy holds no `spool/spool.lock`, as a listing of its `spool` shows, keep the copy as it was read. The new empty
file is made on the root that is to start, ahead of that start: behind act 3, by the command of step 5, so that the flush
of act 4 covers it (not played).

Where `xfs_info` on the mount point of `<data>` prints no `reflink=1` (step 3), or `df "${data:?}" "$copy"` prints two
filesystems in its first column, act 3 writes every byte. There see first that `df -h "${data:?}"` shows more room than
`du -sh "$copy"` takes, and stop where it does not, with nothing changed (not measured). The room can still run out, so
read the status of act 3.
On a configured root act 2 of the carry takes one more whole copy, of the laid root. Where the volume of `<data>` prints no
`reflink=1`, ask here for twice that room, and stop in the same way. The laid root can grow, so that act reads the room again.

Run the first command of step 4 too, to its good end, since the laid root is read by the same `sqlite3`. At any other end,
stop, with nothing changed.

Then run five acts in this order and read the status of each. **At the first status that is not 0, or that you did not
read, stop, and leave the mark standing.** There are two exceptions: the read of the holders between acts 1 and 2, whose
good end is status 1, and status 1 with no line at act 2.

1. The mark: `: "${data:?}" && mkdir "${data%/*}/restoring"`. While this entry stands, a start and each of `tod status`,
   `tod pause`, `tod resume` and `tod cancel` are refused at status 1 (`setup::restoring`,
   `crates/tod/src/serve/setup.rs`; `leased`, `crates/tod/src/main.rs`), with
   these lines, the second with the word that you typed in the place of `status`:

       tod serve: stores: <root>/var/tod/restoring: the mark of a root under restore
       tod status: the stores did not open

   While `<data>` is absent after the move, `tod status` can instead print the line below. `<count>` is eight or more
   entries counted beside `<data>` (`Layout::beside`, `crates/tod/src/serve/layout.rs`). The mark stays in place.

       tod status: the stores did not open: <root>/var/tod: <count> entries beside data, at the bound of 8

   A mark that stands already belongs to a laying that is under way or was stopped: stop, and leave it.

   With the mark standing, and ahead of act 2, read with root's rights which processes hold the root or a file of it:

       fuser -v "${data%/*}" "${data:?}" "$data"/* "$data"/*/*

   Go on only at its good end: status 1 with no line, or status 0 with the row of a mount point at `<root>/var/tod`
   alone. Look for a mount point first. At one at `<data>` or below it stop, and end no process, since act 2 moves a directory and
   no mount. Else, at status 0 with a process, end it by *End* of `README.md`, and run the command again. A row with `c` alone
   holds no file: leave that directory. At any other end, stop. Without root's rights status 1 with no line is no proof
   here (`README.md`); the read so ran in one play, and with root's rights it is not measured. The lease proves that no
   service holds the root, and a program without the lease, such as an engine shell left from step 4, would go on writing
   into the moved directory.
2. The move, under the lease:
   `test -d "$data" && flock -n "$data" mv -T "$data" "$data-moved-${at:?}" && echo "$data-moved-$at"`. Status 1 with no
   line: where `$data-moved-$at` stands and the move is recorded for this recovery, go on with act 3; if its origin
   is uncertain, stop. Otherwise find the lease holder as at step 3 and retry after it ends, with the mark standing.
   Good end: status 0 with one line, the absolute path that the directory was moved to. Record it, and whether another
   start could have answered on that root.
3. After the move, open the flush session as in step 3. The copy into its place has to be on XFS, since a start refuses
   another file system (`on_xfs`,
   `crates/tod/src/serve/setup.rs`): `test ! -e "${data:?}" && cp -a --reflink=auto "$copy" "$data"`. It runs without
   `flock`, which would make a file at the absent name. Status 1 with no line: a data directory stands.
4. After the copy succeeds, finish the flush as in step 3. On any error leave the mark standing. The call flushes the
   destination filesystem, so the size of this copy does not bound the wait (https://man7.org/linux/man-pages/man2/sync.2.html).
   The copied files have to be durable ahead of the mark's removal. A
   start behind that removal syncs the directory that holds the mark and `<data>` (`open`,
   `crates/tod/src/serve/setup.rs`), and so can make the removal durable while copied bytes still stand in memory alone. No
   crash was measured. In the measurements, which used plain `sync`, the flush on a root of 2.1 GB took 9 to 23 ms
   where the copy shared its blocks with its source, as
   act 3 can where the copy and `<data>` stand on one XFS volume that shares blocks, and 15.5 to 15.7 s where the laying
   wrote the bytes (measured).
5. The mark away: `: "${data:?}" && rmdir "${data%/*}/restoring"`. This is the last act of the laying. The stop of step 1
   keeps a restart policy out of it; where one still runs, the removal is itself the start (measured).

The mark is there because, with none, a start told between the main files and the logs came up healthy, answered posts with
202 and left a root that refuses its next start, with 11 of 16 answered keys missing (measured). So a healthy read inside a
laying proves nothing.

The acts' own statuses and the mark tell two ends of a failed laying, and nothing later does (measured). A copy that
stopped ahead of the three logs leaves a root that reads sound, starts healthy and lacks the keys answered ahead of the
copy. A copy that landed inside the standing data directory leaves the service on the directory that was to be replaced.

Where a start came inside a laying all the same, the mark was absent. Stop the unit, set a new `at` by the command of "Set
the names", and run the five acts again, the read of the holders among them, with `$data-answered-$at` in both places of
`$data-moved-$at`, so that act 2 prints that path to record: the keys that this start answered stand in that directory, so
keep it. Where the mark stands, it refused the start and no such start came: go on by the statuses of the acts.

**Behind act 5, and ahead of step 7, read the laid root,** by three reads in this order: `tod check`, `tod status` and
check 1 of step 5. A run of `tod status` at status 0 uses the logs, and a compartment's log of 4,096 frames or more that is not
yet in its main file stays beside it. So the `-wal` files of the directory `blobs` travel with their main files, and none of
them is removed by hand. The root is no longer as laid from that run on, so `tod check` comes first (its good end and its
status 3 are played, on a root that no copy was laid on):

    tod check "${data:?}"

It takes the lease, compares each main file with its log as a start does, walks the table and the 14 indexes of the record
store, and changes no file (`check`, `crates/tod/src/main.rs`). It prints nothing until it ends, and it keeps the root's lock
for its whole time. Let it end: no time counts as hung. Read at `7b9af6d35b9f` on a warm cache, the word took 4.2 ms over
3,007 rows, 10.8 ms over 10,007, 29 ms over 30,007 and 5.9 s over 2,620,515 (1.0 GB), and 11.5 s on a copy written with
direct output. Its memory grows with the rows of the record store: the peak was 3.9 MB at 10,007 rows, 5.9 MB at 30,007 and
263 MB at 2,620,515, about 100 bytes for each row more. Each figure is a reading of one host and no bound, by a `tod` that
held no read across the stores and the sink.

An end by a signal, whatever the shell prints for it, is no verdict on the root: take it as any other end below. Where the
shell answers with a line on `data`, no word ran: set the name again by "Set the names", and run the command again. At every
end write the status and the whole line into the deployment's record.

Wherever an end below, of this word or of a later one of this step, has you lay the mark again, the unit is stopped first.
Then run the command of act 1. At its status 0, or where it answers `File exists`, make the entry durable (not played):

    : "${data:?}" && xfs_io -r -c fsync "${data%/*}"

Good end: status 0 with no line. Behind it the mark outlasts a restart of the host. At any other end of either command keep
the unit stopped, and record that the mark is not shown to last. The mark bars no start that was under way ahead of it, so
whatever starts the unit stays held off beside it. This is for a mark that you lay again: act 1 itself stops where a mark
stands already.

- **Good end:** status 0 with one line that opens with `check records=whole` and holds `serves=1`. Go on with
  the senders' records below, and then with `tod status`.
- **Status 0 with `check records=whole pages=<n> frames=<n> rows=<n> indexes=14` and nothing behind it** (not played): this
  `tod` walked the record store whole and holds no read across the stores and the sink. Record the line, and that the
  reads below were not made. Go on with `tod status`.
- **Status 3:** another process held the lease, so a start may have come first, and the root may no longer be as laid. End
  that start and lay the copy again: act as the paragraph above says for a start that came inside a laying, which keeps the
  directory with the keys that the start answered.
- **`tod check: not judged: layout <n>`,** or a `tod` that holds no such word, which answers at status 2 with a line that
  opens with `usage: tod status`: this read is no gate for the root. Record that the word did not judge the record store. Go
  on with `tod status`.
- **Any other end:** stop the unit by step 1, since a start that waited for the lease can have come up behind the word, and
  write down the first reading of that step (not played behind this word). It shows the unit at one instant, and does not
  show that no start ran. Then lay the mark again, and stop, with every directory kept. The mark was away, so record this
  directory as one that a start may have run on, with that reading and the time of this end: arrivals that such a start
  answered stand in this directory alone.

  Point 4 of `a-copy-of-the-data-directory.md` says what a line with `class=operation` or `class=trace` means. On a laid
  root this stop stands at it: "`<root>` serves on" there is of a root that stands beside `<new>`. A line with
  `class=receipt` or `class=shared` names at most two tasks, which can be of two projects. No word pairs a task with a
  project (not played).

The good end says that the record store's rows and indexes agree. The word walks the record store alone. Behind the walk it
compares the stores and the sink of this root with each other (`read`, `crates/tod/src/serve/across.rs`). With
`serves=1` on its line, the good end also says four things:

- The blob store holds the hash of each stored event's payload, in the file of the event's own compartment.
- Each stored cursor stands against the spool's positions as a start takes it. The word does not read the deliveries between
  the acknowledged position and the cursor, and `tod status` does.
- No receipt of an operation confirmed to `private` stands above the whole lines of the sink or on two operations.
- The file of its own compartment holds the hash of each stored operation's payload and of each trace entry's stored bytes.

With `serves=0` the root holds neither a spool nor a sink. Take that as any other end. `pending_unheld` on the line counts
the pending events whose payload is not held, so it is 0 at every good end.

With `serves=1` too the good end leaves two things open (not played). A sink of a later moment than the record store passes:
`lines` above `receipt` on the line is a sign of it, and so is `part` above 0, where the sink ends inside a further line. An
operation that was sent and not yet confirmed shows either as well, so neither is a stop. A `part` above 0 at the good end is
no line: the next start removes those bytes and publishes the operation whose line they began, where its row stands
`Dispatched`, and until then `tod status` leaves them in place. Point 4 of `a-copy-of-the-data-directory.md` says when that
publish follows. And the word tells a payload that is absent and none whose bytes differ: a hash that stands is no proof
that a read answers its bytes.

**The senders' records** (played once for the classes `done`, `unbound`, `absent` and `other` and for status 2, on a root
with no project). With no record of a sender the word passes a root that lacks a whole acknowledged
delivery in every store alike, and so does a whole copy of an earlier moment. Behind the good end above, and ahead of
`tod status` and of every start on this root but the one start of the pending layout steps below, hand the word the record of
each sender, one record a run.

On a root that holds projects each line of the record states `project`, and the word looks the delivery up by it.
A configured start of this page's revision can store projects and takes deliveries on their paths. The deployment's record
of the configuration says whether a project was named. Read that record whichever build served the root or the copy. Where
it does not say, take the root as one that holds projects. A run of this revision's `tod` on a record with no `project`
tells it too: it ends by the first of the two ends below on such a root, and gives classes on any other. An older `tod` can
give classes on a root with projects. So first hand the `tod` of the comparison a file outside the data directory and the copy
that holds the one line `{"id":"x","project":"tod"}`:

    tod check "${data:?}" "<probe>"; echo "$?"

**Good end:** `tod check: the record: line 1: project` and status 2. The word refuses that file ahead of the root, so this
says nothing of a delivery. At any other end, `form` and a usage line among them, the `tod` is an older one, and its classes
do not show that the root holds no project.

What `project` holds (this part was played once on made roots, with the word alone, and without the sending, a split record,
the correction of a name and the addition of a line):

- **The project's name,** `<owner>/<name>`, for each delivery that a start took on a path while that path named the project.
  Read the name in the deployment's record of each start's `TOD_PROJECTS`. The landed path `/v1/intake` is a project's path
  too, where that start named a project with no path word.
- **`null`,** for each delivery that was posted while its path was no project's, as each one from ahead of the first start
  that named a project.
- **One line for each place where it can stand, one with `null` among them,** for a delivery that the sender cannot place:
  one with no answer read across such a start, or one behind a path word that moved. Each line past its first adds one to the
  count of lines below. Write down which lines are of one delivery, since the record does not say it.

**The rule of several lines.** A delivery with several lines is sent only where each of them reads `absent`, and then one
time. Its mark of 202 is a stop in that case alone: at `done`, `absent` and `absent` it is none, and nothing is sent. Take its
lines from every part of a split record. A line of a `<lacking>` below counts as `absent` behind the proof there, and a run
that ends as not judged gives no class. A line that reads `other` is not `absent`, and it does not show that the root holds the
delivery: settle that delivery by the identity check below. Two deliveries that share an id on two paths are no such delivery.
Judge each by its own line, where `absent` with a 202 is the stop whatever the other line reads.

Make the record file as below, from "Start a fresh record in a private directory" on. Run these two in the place of the
two extractions there, with the name in both. For `null` write `--argjson project null` in the place of
`--arg project "<owner>/<name>"`:

    jq -cse --arg project "<owner>/<name>" 'if length == 1 then .[0] | {id,feed,project:$project,status:202} else error("expected one posted body") end' "<posted body>" >> "$record"
    jq -cse --arg project "<owner>/<name>" 'if length == 1 then .[0] | {id,feed,project:$project} else error("expected one posted body") end' "<posted body>" >> "$record"

A line with the wrong project's name, or with `null` in the place of a name, reads `absent` although the root holds the
delivery, or takes the class of another delivery of that id. So the name comes from the deployment's record and never from
memory. An `absent` delivery is sent on the path that names its project now, and one whose line holds `null` or that has
several lines on the path that its sender posts on now.

Ahead of any split, count the lines of the whole record by what `project` holds, and print each id with more than one line.
`<projects>` and `<ids>` are new files beside `<record>`:

    jq -r 'if has("project") then .project // "null" else "no member" end' "<record>" > "<projects>"; echo "$?"
    sort "<projects>" | uniq -c
    jq -c .id "<record>" > "<ids>"; echo "$?"
    sort "<ids>" | uniq -d

**Good end:** each `jq` prints 0, no line has `no member`, and the sender can account for each line with `null`: a delivery from
ahead of the first start that named a project, or one line of a delivery with several. A program that writes `null` where it
knows no name passes the word, and the root's deliveries then read `absent`. The count does not show that a line is right. Read
all lines of an id that the last command prints ahead of any sending, since `<absent>` below holds one of them also where the
root holds the delivery by another.

Two ends at status 1 ask for another record. They are not the "Any other end" of the list below:

- **`tod check: not judged: a stored project`:** the root holds a project, and a line has no `project`. Write the member on
  each line, and run the word again.
- **`tod check: not judged: a project of the record`:** the root lacks a project that a line names. Print the names of the
  record, and set them beside those of the deployment's record:

      jq -r '.project // empty' "<record>" > "<names>"; echo "$?"
      sort -u "<names>"

  At any status but 0 the list is not whole. Correct a name that differs, in the case of a letter too, and run the word again.
  Where they agree, the root shows no cursor of one of these projects at least. The word does not say which, and each try is a
  run. At status 0 `env -u TOD_FRONT_FOR tod status "${data:?}"` prints each stored project behind `project=` in one read, and
  the root is then no longer as laid. Take one name at a time, first one that this read lacks. The proof stays the word on
  `<lacking>` alone, with the deployment's record. `<lacking>` and `<rest>` take new names at each:

      name="<owner>/<name>"
      jq -c --arg project "$name" 'select(.project == $project)' "<record>" > "<lacking>"; echo "$?"
      jq -c --arg project "$name" 'select(.project != $project)' "<record>" > "<rest>"; echo "$?"
      for file in "<record>" "<lacking>" "<rest>"; do awk 'END { print NR }' "$file"; done

  **Good end:** both `jq` print 0, `<lacking>` holds a line at least, and the last two counts add up to the first. At any other
  end use neither file: correct the cause, and run all of it again. The counts do not show that the root lacks this name. Run
  the word on `<lacking>` alone, with a `<told>` of its own:

      tod check "${data:?}" "<lacking>" > "<told>" 2>&1; echo "$?"

  - **`tod check: not judged: a project of the record` at status 1:** each line of `<lacking>` counts as `absent` where the
    deployment's record shows that this copy was taken ahead of the start that first named the project. Else stop, and hand the
    root to whoever owns the deployment: a project's cursor under another valid kind gives the same line. The file stands beside
    `<absent>`: take the second look below for it, read the sender's marks in its own `<send>`, where a 202 is the same stop, and
    send its deliveries as those of `<absent>`, both under the rule of several lines. `<rest>` is the `<record>` of the next
    run, with a `<told>` of its own. Where `<rest>` is empty there is no further run.
  - **Counts, at status 0 or 1:** the root holds this project. Use neither file, and take another name of the record.
  - **Any other end** says nothing of the name: go by the list below.

A `tod` from ahead of this page's revision refuses each such line with the reason `form`. Leave the member on the lines, and
pass this comparison over as the end of this part says. So do where the names of the root's projects cannot be found.

The record is a file that the sender writes. It holds one line for each delivery that the sender sent ahead of the copy,
those whose answer it never read among them. Start a fresh record in a private directory outside the data directory and the
copy. Keep the path that this prints as `<record>`:

    record=$(mktemp "<private directory>/sender.XXXXXXXX") && printf '%s\n' "$record"

For each posted body, in send order, run exactly one extraction. Where the sender read the answer 202 ahead of the copy:

    jq -cse 'if length == 1 then .[0] | {id,feed,status:202} else error("expected one posted body") end' "<posted body>" >> "$record"

Every other delivery takes the plain line, whether its answer was another one, came later or was never read:

    jq -cse 'if length == 1 then .[0] | {id,feed} else error("expected one posted body") end' "<posted body>" >> "$record"

Good end of each of the three: status 0. At any other end the line prints its fault: leave the partial record unused,
correct the cause, and start with a fresh record from the first delivery.

The word passes over `status`, which is the sender's own mark for `absent` below: the JSON number 202, and no text.
Where a sender marked none, write into the deployment's record that its answers were not compared. Behind the last line
count them with `wc -l < "<record>"`, and go on only where the count is that of the deliveries that the sender sent.

The word's memory grows with the record's lines too. Three readings each on one host, by the build that this line came with on
a root with no event, gave a peak of 361 MB at 1,048,576 lines with ids of 14 bytes, 394 MB where each line holds a short
`feed` too, and 885 MB with ids of 256. That is no bound: the stored events that the lines name add to it, beside the rows and
the tasks of the store ("Limits" of `docs/decisions/626-the-word-check-accounts-for-a-sender-s-record-of-its-deliver.md`).
Where the host lacks that room, split the record at its line ends ahead of the run, and take each part as a record of its own,
with its lines counted from 1. A part lowers the share of the lines and of their events. Each part still walks the whole store
and holds its tasks. A line with a project's name and an id of 14 bytes holds keys of 42 and 99 bytes, where a plain line
holds 22 and 22: about 115 MB more at 1,048,576 lines, by two readings and no bound
(`docs/decisions/707-the-word-check-accounts-for-a-sender-s-record-by-project.md`).

Run the word once for each record, with both of its streams in a file that you keep:

    tod check "${data:?}" "<record>" > "<told>" 2>&1; echo "$?"

`<record>` and `<told>` are absolute paths outside `<data>` and the copy, and `<told>` is a new name at each run. The number
that this prints is the word's status, and `tail -n 1 "<told>"` prints its last line. Write both into the deployment's record,
beside the two paths. Keep the two files with it and change neither, since the rows hold no more than the numbers of the
record's lines. The word reads the record ahead of the root, takes the lease as above and changes no file.

- **Status 0,** with one line that opens with `check records=whole` and ends with `other=0 done=<n>`: each line matched a
  done task. Apply the identity check below before withholding any delivery. Then go on with the next record and `tod status`.
  `hashed=<n>` on that line counts the lines that hold a `hash`, which the word compares with the event's own: no line above
  writes one.
- **Status 1 with a last line that opens with `tod check: ids=`:** ahead of it stands one line `line=<n> class=<class>` for
  each line of the record that is not `done`. Go by the classes below, and then on as at status 0.
- **Status 2 with `tod check: the record: `:** the word read no file of the root. Correct the record, and run the command
  again. `line <n>: ` names the first line at fault. `long` is a line past 4,096 bytes, and `many` a record past 1,048,576
  lines, which the sender splits. `form` is a line that is no JSON object, has no `id`, holds `id`, `feed`, `hash` or
  `project` twice, or holds one of them as no text, where `project` can also be null. `id` is an id of no byte or of more
  than 256. `project` is a name that is not `<owner>/<name>`, each part 1 to 100 ASCII letters, digits, `-`, `_` and `.`.
  `hash` is one of other than 64 lowercase hexadecimal digits. With no line named, `no line` is an empty file, and
  `a read failed: <kind>` one that does not open or read.
- **Status 2 with a line that opens with `usage: `:** no word ran on the root. Where the line ends with `[<record>]`, the
  shell handed over other than two values: put both in quotes, and run the command again. Any other usage line is that of a
  `tod` that takes no record.
- **Any other end** but the two of `not judged` above, an end by a signal among them: as at the run with no record. What
  `<told>` holds then says no class.

`<n>` is the number of the line in the record. Behind status 1 with the line of the counts, this writes the record's lines of
one class, here `absent`, into a new file and counts them. It reads the kept files, so it serves behind the start of step 7
too, where the word is not run again:

    sed -n 's/^line=\([0-9]*\) class=absent$/\1/p' "<told>" | awk 'NR==FNR {n[$1]; next} FNR in n' - "<record>" > "<absent>"
    wc -l < "<absent>"; tail -n 1 "<told>"

`<absent>` stands beside `<told>`, under a new name at each run. **Good end:** the count is the `absent=<n>` of the last line.
At any other count one of the files did not open or is of another run: correct the paths, and run both lines again. An equal
count does not show that the two files are of one run, so go by the two paths that the deployment's record holds for it.

**A second look at each `absent` line, on a root that holds projects** (played as above). A line with the name of another
project that the root holds reads `absent` too, and no class tells it. So take this look behind the runs of all records, ahead
of any sending and ahead of the stop that a mark of 202 names. A run of `tod status` at status 0 uses the logs, so the root is then no longer as
laid, and a compartment's log of 4,096 frames or more stays beside its main file. At a refusal ahead of the stores' writes each
main file and each log that holds bytes stands as laid, and an index can change.
Take it for `<absent>` and for each `<lacking>`. Where `<absent>` holds no line there is none for it, since the word refuses a
record of no line:

    env -u TOD_FRONT_FOR tod status "${data:?}" > "<status>"; echo "$?"
    sed -n 's/^spend .* project=//p' "<status>" > "<held>"
    jq -c --rawfile held "<held>" '. as $line | ($held / "\n" - [""] + [null])[] | select(. != $line.project) | $line + {project: .}' "<absent>" > "<elsewhere>"; echo "$?"
    wc -l "<absent>" "<held>" "<elsewhere>"

**Good end:** both statuses are 0, and the count of `<elsewhere>` is that of `<absent>` times that of `<held>`, or for a
`<lacking>` times one more. Where `<elsewhere>` would pass 1,048,576 lines, split `<absent>` at its line ends ahead of the
look, and take each part by itself, with an `<elsewhere>`, a `<told>` and a `<send>` of its own. At another status of
`tod status` go by its step below. `<elsewhere>` holds each line once for each other place where the root can hold it. Run the
word on it as on a record, with a `<told>` of its own:

- **A line reads any other class:** the name in the first record was wrong. Correct it from the deployment's record by the two
  lines below, send nothing for it, take its 202 for no stop, and run the word on the corrected record. In two cases the first
  line stands. Where the other place is another line of a delivery with several, their rule holds. Where the sender's
  records show a post of that id on both paths, the hit is the other delivery's. One wrong name prints the same lines, and the
  count of posts alone tells the two apart: but for a delivery with several, the record holds one line for each post, and its
  count was held against the sender's own ahead of the first run. The command for `<send>` leaves such a line out, and the one
  behind it adds the line, ahead of the marks. Where it cannot be shown which delivery the hit is, send nothing for either, and
  write the id of each with its project into the operator's record. With this look left out and a wrong name sent, the root
  takes a second delivery: with equal bytes its destination gets one line more at no charge, and with other bytes the wrong
  project pays a session and the destination gets a second finding under that key (each played once).

  The first line writes the corrected record, and the second counts the lines changed. `<id>` is the text behind `"id":` with
  its quotes, each `'` in it typed `'\''`. For null write `--argjson from null` or `--argjson to null`:

      jq -c --argjson id '<id>' --arg from "<former name>" --arg to "<owner>/<name>" 'if .id == $id and .project == $from then .project = $to else . end' "<record>" > "<corrected>"; echo "$?"
      jq -c . "<record>" | diff - "<corrected>" | grep -c '^>'

  **Good end:** 0, then 1. `<corrected>` is the `<record>` of the next run, and the old one stays. At any other end do not use
  it. Above 1 more lines hold both: add `and .feed == "<feed>"` behind `$from`.
- **Each line of a delivery reads `absent`:** the root holds it nowhere, which no single line shows. With the `<told>` of this
  run, this writes the lines of `<absent>` to send, by the marks below and the rule of several lines, into a new file, `<send>`:

      sed -n 's/^line=\([0-9]*\) class=absent$/\1/p' "<told>" | jq -nc --slurpfile first "<absent>" --slurpfile second "<elsewhere>" 'def key: del(.project) | tojson; (reduce inputs as $n ([]; .[$n - 1] = true)) as $read | (reduce range($second | length) as $at ({}; .[$second[$at] | key] |= (. != false and $read[$at]))) as $send | $first[] | select($send[key])' > "<send>"; echo "$?"

  This adds the lines of the two posts above, once, by their numbers in `<absent>` (`cat -n`), and counts `<send>`:

      added=$(printf '%s\n' '<n>' '<n>' | awk 'NR == FNR { n[$1]; next } FNR in n { print; delete n[FNR] } END { for (left in n) exit 1 }' - "<absent>") && printf '%s\n' "$added" | tee -a "<send>"; echo "$?"; wc -l < "<send>"

  **Good end:** those lines, 0, and a count that is higher by as many. A number that names no line ends it at 1, and nothing is
  added.

Then read the sender's marks in `<send>`, or in `<absent>` where no second look was taken, ahead of any sending and of any start
but the one start of the pending layout steps below. `<absent>` and `<lacking>` stay as they are, as evidence:

    jq -c 'select(.status == 202)' "<send>"; echo "$?"
    jq -c 'select(has("status") and .status != 202)' "<send>"; echo "$?"

**Good end:** each prints 0 as its last line. At any other status its output says nothing: correct it, and run it again. A
line that the first prints is the stop at `absent` below, and for a delivery with several lines by their rule above alone. A
line that the second prints holds a mark of another form: settle with the sender what it read ahead of the copy, and act on
that. Neither shows a delivery with no mark or with one of another name.

**Identity check, at status 0 and at status 1 with counts.** Compare the original posted bodies across senders and records,
including split parts, before using a class to send or withhold a delivery. One `dst` bundle and a `dst` envelope with `body:1`
can share an id but route to `triage` and `intake` respectively. If only the bundle is present and done, both lines of `id` and
`feed` read `done`. For such a collision, use independent delivery evidence that identifies the source and body. If it does
not settle each delivery, stop before sending or withholding either one and record the unresolved ids for the operator.

A line of `id` and `feed` does not tell two bodies of one feed apart. Of the bodies that a sender posted under one id and that
go to one source, a root takes in the one that its service stored first, whatever their feeds, and drops the others. A later
body of another feed reads `other`. A later one of the same feed reads the class of the first, `spooled` and `done` among
them, behind a start too. Where its bytes are not those of the first, it takes an id of its own, as at `other`. Where they
are, it is a repeat and is not sent beside the first. Where the sender does not know which one the service stored first, hand
them to whoever owns the deployment ahead of any sending. On a root that is configured for the agent, a bundle and an empty
delivery of the feed `dst` go to one source and every other body to the other, and a start takes in the first of each. On a
root that holds projects judge the bodies of each path apart: one id on two paths is two deliveries, and the root keeps both.

What each class says of sending the delivery again:

- `done` and `published` are not sent: the root ended the work, or published for it.
- `absent` is sent, behind the good end of step 7: no store of this root holds the id, by the line's `project`
  where it states one. There is one exception, and it is a stop. Where the first command on the marks prints a line, the
  sender read the answer 202 ahead of the copy, and this copy lacks what its root had answered: take that as "Any other
  end" of the run with no record. A delivery with several lines is sent, and is that stop, by the rule of several lines alone.
- `other` is sent, behind the good end of step 7: the root holds the id with another feed, or with another body where the line
  holds `hash`. A root that holds an id under the same source drops a repeat of it, whatever its bytes, so such a body takes
  an id of its own there. A delivery with several lines goes by their rule.
- `spooled`, `open` and `unbound` wait: the start of step 7 takes them up. They are sent only where this root starts no more,
  and the write of an `open` one can stand at its destination already. There are three exceptions, the first of them the
  bundle and the envelope of one id that point 4 of `a-copy-of-the-data-directory.md` gives:
  - While the store is paused, an `unbound` event waits for the pause to lift.
  - On a root that is configured for the agent, a `spooled` or an `unbound` body that is neither a bundle nor an empty
    delivery of the feed `dst` is never handled: the start takes a `spooled` one in as an `unbound` event and binds no task to
    it. So it is sent to a root that handles it. The word prints no source, so judge by the body that was posted. The line of
    the run with no record tells which root this is, where builds of this page's revision alone served it and the root of the
    copy: read `cursors=` by the same exception in point 4 of `a-copy-of-the-data-directory.md`, with its stop at a lower count. At a higher one, or where
    another build served either, go by the deployment's record of the configuration. Where that does not say, hand each such
    body to whoever owns the deployment ahead of any sending.
- `halted` and `cancelled` are settled first by whoever operates the deployment: a pause of the store, a task at the restart
  bound, or a cancel.

Where no sender has a record, where the `tod` takes none or refuses the member `project`, where the names of the root's
projects cannot be found, or where the run with no record
ended at a line of an older `tod` above, write into the deployment's record that this comparison was not made, apart from
the reads that the word did not make, and go on. So do at `not judged: layout <n>`, but where the pending layout steps below
bring the comparison behind their start.

The arrivals since the copy are the loss that this step states.

Then run `tod status`:

    env -u TOD_FRONT_FOR tod status "${data:?}"

Good end: status 0. This word compares each main file with its log too (`first_steps`,
`crates/tod/src/serve/setup.rs`), and a close
by the host's `sqlite3` can write the log into the main file ahead of that look (https://www.sqlite.org/wal.html). Then
run check 1 of step 5, to its good end.

**A configured root is paused ahead of step 7.** Where `tod status` prints a line that opens with `source=triage`
(`fleet`, `crates/tod/src/render.rs`; no landed case asserts it on a service's root), run the `tod pause` below behind
check 1, whatever the store was at the refusal, leave the `tod resume` below out, and go on with the cancels only behind
its good end. At any other end of that pause, or one that you did not read, stop the unit by step 1, lay the mark again by
the command of act 1, and stop, with every directory kept and no step 7. The cap is the deployment's bound on money and is
meant to hold across a restore, while the laid root's record lacks what was spent since the copy. `tod status` prints the
spend of the laid root on its `spend` lines, and that of the root moved aside only where that root opens. `tod resume` lifts
the pause: undone sessions can then run again, so it waits for the carry below.
Point 10 of `a-first-configured-start-on-a-fresh-root.md` says how to protect retained copies and moved-aside
data beside `<data>` before the resume. Say so to whoever owns the
deployment.

Where `tod status` ends at the line that names the pending layout steps, a configured root goes no further: that line
counts as any other end. `tod status` prints no source there, so the deployment's record alone tells such a root.
`tod pause` is refused by the same line (`a_word_over_a_store_one_layout_step_short_is_refused_and_a_start_runs_the_step`,
`crates/tod/tests/serve.rs`), and the one start below would stand ahead of any pause (not played).

Where `tod status` ends at the line of step 5 that names the pending layout steps, run check 1 of step 5 to its good end
ahead of any start. `tod status` has compared the files with their logs ahead of that line (`first_steps`), and a start writes
the pending steps into the store (`migrate`, `crates/tod-store-sqlite/src/lib.rs`). `tod check` judges no store of that
layout ahead of that start, so the comparison with the senders above comes behind it (not played). Then take the act of that
row: start the service once and read it as started healthy (step 7), and stop it by step 1. Record this directory as one that
a start ran on. Say `tod check` on it again and, at its good end, make the comparison with the senders above. It tells what
this root holds behind that start and not what the copy held: a delivery that was sent again meanwhile reads as held. Where
the word still ends at `not judged: layout <n>`, record that the comparison was not made, and go on. Then run `tod status`
again and go on from its result.
Where the same line prints again, stop: that is any other end. The store loses nothing at this refusal. The act rests on
the case that the row of step 5 names, and neither it nor this order was played on a host. Take that act only where the
deployment's record shows that the root is not configured, the store was not paused at the refusal and no `tod cancel` was
said since the copy, since the start can claim a task ahead of the pause and the cancels below (`step`,
`crates/tod/src/serve/run.rs`). Where the root is configured, the store was paused, a cancel was said, or you cannot tell,
that line counts as any other end.

At any other end of `tod status` or of check 1, stop the unit by step 1, write down the first reading of that step, lay the
mark again by the command of act 1, and stop, with every directory kept and with "The hand-over of a stop" below. That
reading shows one instant and is no proof that no start ran, so record this directory as one that a start may have run on,
as at any other end of `tod check` above. A copy that lacks keys can pass `tod check`, `tod status` and check 1.

The line of `tod status` that opens with `status at_ms=` holds `paused=yes` or `paused=no` (`header`,
`crates/tod/src/render.rs`), as the copy held it. Where `tod status` printed a line that opens with `source=triage`, the
store was paused at the refusal, or you cannot tell, run `env -u TOD_FRONT_FOR tod pause "${data:?}"`. Good end: status 0
with `paused=yes`.

The list of the cancels since the copy is complete only where the deployment's record says that it holds each of them, one
that the running service took too, or that none was said (`a-copy-of-the-data-directory.md`, point 3). Where the record
does not say so, the list is incomplete. With an incomplete list run no `tod resume`. Where it is complete, the line reads
`paused=yes`, the store was not paused at the refusal and `tod status` printed no line that opens with `source=triage`, run
`env -u TOD_FRONT_FOR tod resume "${data:?}"`. Good end: status 0 with `paused=no`. At any other end of either command, or
one that you did not read, stop the unit by step 1, lay the mark again by the command of act 1, and stop, with every
directory kept, no cancel and no step 7, and with "The hand-over of a stop" below (not played).

Then replay each recorded cancel since the copy, those of an incomplete list too:
`env -u TOD_FRONT_FOR tod cancel "${data:?}" <task id>`. Read its end (`cancel`, `crates/tod/src/operator.rs`):

- **Status 0 with `task id=<id> state=cancelled`:** a good end.
- **Status 1 with `tod cancel: <id>: the task is done`:** a good end.
- **Status 1 with `tod cancel: <id>: no task stands at the id`:** read from the deployment's record on which side of the
  copy the arrival stands whose task the cancel names. The arrival's time is when this root, or a root that its data was
  copied from, first took the delivery in. A later sending of the same delivery is folded into that arrival (`take_chunk`,
  `crates/tod-kernel/src/intake/mod.rs`), and a time read too late lets the cancelled work run. Read the start of the
  first sending that could have reached the service. A recorded time of the arrival
  does not show the side by itself, since it can be that of a later sending. The time in a copy's name does not either: it
  is set ahead of the stop. No line of these pages and no code gives a command that names the delivery of a task.
  - **The arrival is behind the copy:** the laid root holds neither the arrival nor its task. Check the five facts below,
    then check redelivery before counting this cancel as a good end:
    1. The delivery's key, which is the `id` of the posted body, with the source that took it in, beside the task id.
    2. The start of the earliest attempt that could have reached this root or any root that its data was copied from,
       directly or through other copies (`a-copy-of-the-data-directory.md`, point 4). Account for all earlier attempts.
       Exclude one only if the record proves its request never reached the service, such as a connection refused before
       any request was sent. Count an unanswered request, a timeout or a lost response wherever receipt is uncertain.
    3. That start behind the end of the copy's read back (the same page, point 3), by more than the rounding of the two times
       and the error that each clock had when it wrote its time. Each time is in UTC or holds its offset. A comparison of the
       clocks at this recovery does not show that error.
    4. That start not behind the time at which the cancel was first said by more than the same margin: the task stood by
       then. The cancel's time shows nothing else.
    5. No sending of that delivery as answered while the unit stood stopped for the copy, from that stop to the first start
       behind it, as far as the record gives that start: no service answered then. A first sending with no answer in that
       time does not break this.

    Give the deployment operator the task id, delivery key and source before the next cancel (not played). The restored
    root would accept the same delivery as new and could run it under a new task id. Count this as a good end only when
    the deployment confirms that redelivery of this key is blocked at every sender or at intake, including queued and
    in-flight retries, and will stay blocked until reconciliation. Notification alone does not block a retry. If the
    deployment cannot confirm that protection, keep the unit stopped and take "The stop of a cancel".
  - **The arrival is ahead of the copy, or the record lacks one of the five:** "The stop of a cancel", whatever the others
    show (`docs/decisions/629-a-cancel-with-no-task-on-a-laid-root-is-read-by-its-arrival.md`).
- **Any other end:** lay the mark again and stop, with "The hand-over of a stop" below. This cancel is still to be said: it
  can have failed or stand in part.

**Behind the last cancel,** with each at a good end, or with none recorded: where the list is complete, go on to step 7,
on a configured root behind the carry below.
Where it is incomplete, take "The stop of a cancel". A paused service reads healthy
and claims no task until `tod resume` (`claim`, `crates/tod-kernel/src/leases/mod.rs`): where you paused it because you
could not tell, say so to whoever owns the deployment. Behind a laying, the good ends of `tod status` and of check 1, the
pause, `tod resume`, the cancel that finds no task and the one that finds its task are measured; `tod check` is not; for a
configured root see also "What was measured" of `a-first-configured-start-on-a-fresh-root.md`. The read of the arrival's
time was not played.

**The carry of the spend,** on a configured root behind the last cancel, only where the list of the cancels is complete, and
with the store paused throughout, from the laying on. Where the root was laid with no pause, say it on the stopped root ahead
of its first start: `env -u TOD_FRONT_FOR tod pause "${data:?}"`. (Outside plays, once each and each at its good end: pause,
start, stop, carry and resume in this order in units, on a root laid by hand and without the copy of act 2; and that copy
apart, on a paused root.)

1. Where the record holds a `tod spend ... cap` said since the copy, say the last one again for each scope that a `spend`
   line of this root names, by step 2 of `a-scope-at-its-cap.md`, which gives their order. Start nothing ahead of it: the
   start of act 2 is refused under a root's cap that this root does not store, and it reads the shares against that cap. A
   project that this root lacks takes no word here: the word would end with `the root holds no project of that name`. The start
   of act 2 gains it, with the share of its entry in `TOD_PROJECTS`. A project that `TOD_PROJECTS` no longer names takes none.
2. Compare the names on the `spend` lines of this root with those of the root moved aside, or of the record, and with the
   unit's `TOD_PROJECTS`. A project that `TOD_PROJECTS` no longer names, as behind a gain that is laid back, takes no carry
   by its name. Count its spend into the root's figure, by act 3 of "The copy laid back" of
   `a-configured-root-gains-projects.md`, and write its line for act 4, with the word that the root's figure holds it. Where
   another one is absent here, take step 7 and then step 1: that start gains
   each project of `TOD_PROJECTS` that the copy lacks, and makes no call. Then set a new `at`, and take a copy of the stopped
   root by points 1 to 3 of `a-copy-of-the-data-directory.md` to status 0 of its closing word, with `paused=yes`. The start
   named there is act 4 here: the unit stays stopped until then. Take this copy where none is absent too, since the one that
   was laid lacks the pause and the caps of act 1. On the `spend` lines of that closing word hold each `cap_billionths=`
   against the last cap of the record: at another one say that cap as in act 1, and take the copy anew, behind its room check.
3. Ahead of the first carry read the figure of each scope once, and write it down: `settled_billionths` with
   `reserved_billionths` of its `spend` line on the root that the laying moved aside, or of the last such line in the record.
   For the root add that of each project that act 2 counts into it, once: the sum is the root's figure at each place below.
   Then run this once with no name, for the root, and once for each other project of `TOD_PROJECTS`:

       tod spend "${data:?}" carry <billionths> [<owner>/<name>]

   `<billionths>` is the figure as written down. A line of the record is as old as its read, and what was charged since is
   missing: write the time of the read beside the carry, and take no line that is no newer than the laid copy. Good end:
   status 0 with the scope's line, `settled_billionths` at the figure and `written=yes`, or `written=no` where it stood
   there. A `reserved_billionths` on that line counts on top. Do not take it off the figure: that sum can be released at
   nothing, and the line can then end above what was spent, by the printed sum at most.
   On a root that holds projects no later run of the root's own scope releases it once the last task under `triage` has ended: its
   room stays gone for each later gain until a raised cap of the root gives it back, by `a-scope-at-its-cap.md` (an outside play).
4. Start the unit by step 7, still paused. Hand over each carry with its figure and the time of its line, and the line of
   each project of act 2 that took none. The resume waits for what whoever owns the deployment rules on the spend that no
   carry holds.

- **`the root holds no project of that name`:** nothing was written. Where a `spend` line of this root names the project, type
  the name as that line has it. Else this root lacks it: go on at act 2, whose start gains it where `TOD_PROJECTS` names it.
- **`the store refused the commit, and nothing was written`,** where the line `store` of `tod status` reads `form_level=2`: a start
  of this build raises the store for good (`a-first-start-that-raises-the-record-store.md`). Start the unit by step 7, still paused,
  stop it by step 1, and say the same carry again: it is then written (played on a store laid at level 2). At another level, stop.
- **No line gives a figure for a scope:** that is no spend of 0. Leave the root paused, and ask whoever owns the deployment.
- **A figure was typed too high:** no word lowers a spend. The sign is a `settled_billionths` above the figure that act 3 wrote
  down. The word ends at status 0 all the same. Above its `cap_billionths` it has each later call of that scope denied, and no
  alert stands until the first of them. So hold each printed line against act 3 ahead of act 4. The way back is the copy of
  act 2, laid whole by this step with a new `at`. Behind it each carry is owed again, by the figures that act 3 wrote down. The
  directory that this laying moves aside gives none: it holds the mistyped one. It and the copy of act 2 stay beside `<data>`,
  with a further copy where act 2 is taken again: read their room first, and record each for "Cleanup after recovery".
- **The word printed no line:** it may have written all the same. `tod status` says which. On a root that a kill had left, a
  word that was killed had written with no line in 22 of 25 tries on one host.
- **`the carry <figure> is below the stored spend <spend>; a carry only raises`:** that scope needs no carry, but only where
  no word of this step wrote for it. Else the figure was typed too high, and `was_billionths` of the word that wrote tells it.
- **Any other end:** stop, with the store paused, and hand over the carries as act 4 has it.

**The stop of a cancel,** only where a line above names it. Keep the unit stopped:
the copy can hold the original arrival without its task. On restart `bind_event` can give it a new task ID
(`crates/tod-kernel/src/router/mod.rs`). Run
`env -u TOD_FRONT_FOR tod pause "${data:?}"`, read its status, lay the mark again and stop even if the pause failed, with
the hand-over below.

**The hand-over of a stop,** at each stop of this step behind act 5 and, behind a laying, at each stop of step 7 (not
played). Hand over:

- The copies and the cancellation records. Keep them for reconciliation against the original arrivals before any start or
  resume.
- Each recorded cancel with its end on the laid root, or that it was not said there. At a stop ahead of the first cancel
  none was said. One that was not said, or that ended at "Any other end", is still to be said there ahead of any start or
  resume. One that led to "The stop of a cancel" stays with the reconciliation: to say it again does not cover its arrival.
- Whether the list of the cancels is complete, whether the store was paused at the refusal, each as known or as one that
  you cannot tell, and the end of each `tod pause` and `tod resume` said on the laid root. A pause that failed is still to
  be said too.
- Each missing task id with the key and source you handed over, and whether redelivery is blocked. Keep any such block
  in place until reconciliation.
- Each carry of the spend with its figure and the time of the line that gave it, and each scope that has none.
- At the line of the pending layout steps: that its one start is barred while a cancel is unsaid, the store was paused at
  the refusal or you cannot tell. This build refuses each word on that store until a start runs the steps, and no line
  gives another way to say the cancels there.

The mark refuses `tod cancel` and `tod pause` too: the line is `tod cancel: the stores did not open`. So the words that are
still to be said wait for three acts, but at the line of the pending layout steps, where no word is taken. First the unit is
stopped by step 1, with everything else that starts it held off. Then the mark that this recovery laid again behind act 5,
and no other, goes by the command of act 5. Behind the words that mark is laid again by the command of act 1. This is no way
on to step 7: a start or a resume waits for the reconciliation.

## 7. The start

    from=$(date -u '+%F %T UTC') && echo "$from" && systemctl start <unit>
    : "${data:?}" && cat "${data%/*}/health.json"
    systemctl show -p MainPID <unit>

The first command prints the time of the start: write it down. Its status is that of `systemctl start`, and status 0 is
no good end by itself: a start that was refused beside a holder ended at status 0 too, on a unit with
`Restart=on-failure` (played). *Started healthy* means that `health.json`, beside
`<data>`, holds `"status":"healthy"`, that its `pid` is the unit's `MainPID`, or the child's process id where you started
the service by hand, that both read the same a minute later, and that the lines of this start hold no refusal. The file
is one line with the members `v`, `status`, `reason`, `at_ms`, `started_at_ms`, `pid`, `mode` and `region`
(`HealthFile::line`, `crates/tod/src/serve/health.rs`). A clean stop writes nothing to it (`run`,
`crates/tod/src/serve/run.rs`), and the last write of a service that ended by itself can be refused (measured), so the
`healthy` of an ended process stays. In both cases `process=gone`, with `at_age_ms`, on the `service` line of the word
(check 3 of step 5) says that the process has ended. Read the file and the process
id together, in this order:

- **`MainPID=0`,** or the child that you started by hand has ended: no process of this start runs. Read the lines of this
  start, as below.
- **Another `pid` than `MainPID`, or `starting`:** the start is under way. `starting` stands for the whole of a first
  open. Read both again. Where `MainPID` or the file's `pid` is another at each read, the manager starts the unit again and
  again: read the lines of this start, as below (not played).

  How long the first start behind a laying stood in `starting`, on a root of 2.1 GB with 2,010 keys (measured):

  - Behind a laying by `cp -a --reflink=auto` on one XFS volume that shares blocks, the
    start read healthy inside 0.4 s behind the start word, in four rows, three of them with plain `sync`.
  - Behind a laying that wrote the bytes, by `cp -a --reflink=never`, and said no sync, the start read healthy 15.6 to
    16.3 s on, in three rows. It stood in `starting` until then: the listener refused each connection, while the manager
    read `active (running)` from 0.9 s on. With `sync` said behind such a copy the wait stood in the sync, 15.5 to 15.7 s,
    and the start read healthy 0.2 s behind its word, in three rows.
  - A stop word said in `starting` took 14.3 to 14.9 s and ended the process by TERM. The next start read healthy 26 ms
    on, with 2,010 of 2,010 keys handled. These roots were laid with `--reflink=never`, in two of the five rows with
    `--sparse=always` beside it, and with no sync.

  So where `starting` stands long behind a laying, read both again, and say no stop word for that reason alone.

  A start right behind a stop or a kill can stand in `starting` where the service was still writing a copied log into a
  compartment's main file. The kernel then writes that copy's pages first. The wait was about 20 s behind an end by TERM, with
  1.2 to 1.3 GB of such pages on a main file of 1.33 GB (outside readings), 25.9 s behind a stop (one preview), and 17 to 28 s
  behind a kill (outside readings to 17.4 s, one preview of 28.1 s). Ahead of a planned stop, a `sync -f` on the directory of
  the blob files, `<data>/blobs`, said again until it returns at once, brings the next start to about 2 s (outside readings of
  an earlier build of issue 682, on one host). None of it was played. The wait grows with those pages and with a slower volume.
  No line and no word of the service shows that a copy was under way. The wait is no fault, so say no stop word
  for it: read both again, as above (`docs/decisions/682-a-stop-and-a-first-use-leave-a-compartment-s-long-log-in-pla.md`,
  "The limits").
- **`healthy`:** read both again a minute later. `healthy` with the same `pid`, and no refusal in the lines of this start:
  the service has started healthy. One reading is too few, since a start writes `healthy` ahead of its first step over the
  stores (`entry`, `crates/tod/src/serve.rs`). The minute is a choice of these lines and no measured bound, and a second
  `healthy` shows no sound store: `tod check`, on a root as laid (step 6), and check 1 of step 5 alone look for a damaged
  page. Behind a kill or a stop that left a log at 448 MiB ("A held log" below) the service first copies that log whole. The
  health document, the answer of `GET /v1/health` and not `health.json`, reads `"passes":0` until the copy ends (72 s in one
  outside run, no bound), and each post is answered 202 and waits in the spool. Read it by what the deployment's record names,
  and wait for a `passes` above 0. Where nothing reads it, no line tells that end: report it as unread. End the process neither
  by TERM, which waits for that copy too, nor by a kill, behind which the next start begins it anew.
- **`unhealthy`:** the start was refused, or, with the reason `gate` while the process of its `pid` runs, the service runs
  with no trust anchor (`serve::entry`, `crates/tod/src/serve.rs`): stop at `gate`, with the unit left as it runs.

**The lines of this start,** or, where you started the service by hand, the lines that the child printed:

    journalctl -r -o cat --since "${from:?}" -u <unit>

`from` includes the whole second. An earlier invocation can have printed a refusal in the same second, even with no clock
change. Identify the invocation before acting on a line: read the manager's start boundary and the emitting process's pid
with `-o short-iso` in place of `-o cat`, as in step 2. Count only lines attributable to the requested start or a retry
that its restart policy launched. If you cannot attribute a line that would change the decision, stop. Among those lines
the refusal is the newest that opens with `tod serve: ` and is neither a start line, `tod serve: started on <address>`,
nor a line of a running service. Such a line opens with `tod serve: blobs: compartment ` (`turned`,
`crates/tod/src/serve/run.rs`), or opens with `tod serve: task ` and holds `: no session is launched: ` (`wire`,
`crates/tod/src/serve/wire.rs`), or is that of a sweep that failed, `tod serve: stores: <data>/sandbox: <error>`: behind
it, read the next older one. The last form can end the process too: it is the refusal where the manager says of that
process `code=exited, status=1` and no later line of it stands (read in the code). Behind step 5, read the refusal as
step 5 says; a failed check then takes steps 1 and 6.

`from` names UTC, so it reads the same on a host in another zone (`systemd-analyze timestamp`, `systemd` 252; not played at
a start), and on a host whose zone is UTC the play at `92a9c3140e05` read the same three lines of one start by it and by
`date '+%F %T'`, the form that was played through. Where you cannot tell which lines are those of this start, stop: such
lines are no ground for step 6 and none for `systemctl reset-failed`.

Where the lines of this start hold no refusal and a line of the manager ends with
`Start request repeated too quickly.`, look in the same lines for one that holds `process exited` or
`Scheduled restart job`, the manager's texts for a process of the unit that ended with a failure and for a start by the
restart policy (`systemd` 252).

- **One stands:** a process of the unit ended, or the manager set a restart. Read there what ended the last one: a signal 9
  reads `process exited, code=killed, status=9/KILL`, and a kill for memory `Failed with result 'oom-kill'.` (not played).
  At either, something outside the program ended it. Name that first. The kernel's lines, where your user may read them,
  name the control group whose ceiling was met, or the host's memory, which no ceiling of the unit cures:

      journalctl -k --since "<an earlier time>" -g 'oom-kill:|Killed process'

  Where you cannot name the cause, where it is a process of someone else, or where the kills began with a new build, stop,
  and hand these lines over. Else end the cause, run `systemctl reset-failed <unit>`, and take this step again once
  (played for 9). At the same end again stop. No reset is needed once the limit's interval has passed. On `systemd` 252 a
  `systemctl daemon-reload` cleared the count too, and a stop of the failed unit did not (played).

  At every other reading, such as a signal 6 or 11 of the program's own, the two texts do not show that the program ran.
  It can have run and ended with no refusal of its own, or the manager can have failed to run it,
  which a line that holds `Failed at step` says. Or the line is of a loop that ended in the second that `from` names. Stop,
  run no `systemctl reset-failed`, and hand these lines over.
- **None stands:** the unit was at its start limit, and none of these lines tells of a process that failed. The starts that
  used the limit up stand ahead of `from`: the command above prints them with `-o short-iso` and an earlier time as `from`.
  Where one of them is neither one of the refused starts that began this recovery nor a start of these steps, something that
  step 1 holds off started the unit: hold it off first, and where you cannot find it, stop (not played). Then run
  `systemctl reset-failed <unit>`, which sets the manager's count of its starts to zero (`systemctl(1)`), and take this
  step again once. The command ended at status 0, and the start behind it read healthy (played). Where the lines of that
  second start too hold no refusal and hold the same line of the manager, stop (not played).

With neither a refusal nor that line of the manager, and everywhere else, stop. Behind a laying each stop of this step takes
"The hand-over of a stop" of step 6 too.

At the limit `systemctl start` ended at status 1 with two lines of its own, which these lines do not quote (played). The
health file can keep `healthy` with the pid of a stopped process while the unit has failed.

**A held log,** on a service that runs. Its lines hold `refused the pass at its log's cut length` behind
`tod serve: blobs: compartment <id>: `, or the health document, the answer of `GET /v1/health` and not `health.json`, reads `degraded`
with the reason `log_pass_held`. A connection of the engine outside the service, such as `sqlite3` inside a read transaction, holds a
read or a lock on that compartment, and its log stands at its cut, the length at which the service empties it: 256 MiB, or 448 MiB
behind a first use that left a long log. Each post is answered 202 and waits in the spool. Leave the service as it runs, and with root's rights run:

    fuser -v "${data:?}"/blobs/*.db*

It names the service, which is the unit's `MainPID`, at the files that it has opened. An outside process at `<id>.db-shm` has
the engine open there and can hold the pass. Ahead of ending it read `MainPID` once more, by the first command of step 1. At the
same id end the outside one by *End* of `README.md`, so with a plain `kill <pid>` where you started it. At another one the service
is gone: take step 1, end the outside one by *End* as on a stopped root, and take this step again. One at `<id>.db` alone, such as `cp` or `rsync`,
reads bytes and holds none. Good end: the read names no outside one at `<id>.db-shm`, and the next line of that compartment
holds `the service no longer reports a held pass`, which comes with its next commit. Where it names none there from the start,
look for that line a minute on, and stop where it is absent. Read no store's file of a running root yourself.
The document shows `log_pass_held` about 5 s behind the cut with one fed source, and up to 5 s later for each further one: on a
root with many projects read its `host_ms` against the clock first (`README.md`). From about a minute into the hold `tod status`
through the front can end with no answer or `an alert's record failed`, while `tod pause`, `tod resume` and `tod cancel` answer within
3 s (outside runs on one host, on a root of eight). Go by the unit's lines, and by the document, which keeps `log_pass_held`.

## Cleanup after recovery

Only clean up paths you recorded as created by this recovery, once the service has started healthy (step 7). Keep every
answered directory from a start during a laying. Keep the moved directory of step 6 where a start ran or may have run
between the copy aside and the move. Otherwise it can be removed while the copy aside stands.

The copy aside is then the last whole set of the bytes that were refused, and behind a laying the arrivals since the laid
copy stand there alone. No read of these lines shows that the recovered root lacks nothing. So hand its path, and behind a
laying the time of the laid copy and, once more, each cancel that step 6 handed over with the key of its delivery, to
whoever owns the deployment, and remove it on that owner's recorded word alone.

Remove one directory at a time, with the time in its name and its whole path as you recorded them:

    old="${data:?}-aside-<the time in its name>" && test "$old" = "<recorded absolute path>" && test -d "$old" && flock -n "$old" rm -r -- "$old"

For the moved directory, `-moved-` stands in the place of `-aside-`. The command builds the name itself, so a path cut
short to `<data>` ends at the test and removes nothing. Good end: status 0. At any other end, and where this recovery's
record does not name the path, keep the directory. The tests and both ends of the command are measured, and its operand
as worded is not.

## What was measured

Each row ahead of "The later rows" is an outside measurement of 24 or 25 December 2026 on the default branch, at
`7ca134c7b9d6` where the row names
no other commit: one host, one file system (XFS), cuts that the measurement wrote into stopped roots, the host's
`sqlite3` 3.40.0, `flock` of util-linux 2.37.4 and, outside the plays and the rows on a root of 2.1 GB, a record store of
about 540 MB. No power cut was run. In a row with no overlay the service ran as the measurement's own child process over
that commit's code, or in the plays as the unit's program that "The lines played" names. `tod status` and the replacement
word ran by that commit's built binary. At `7ca134c7b9d6` its sha256 opens `ef96edd4` in the rows whose outside records
name that sum, those of 24 December and of the night of 25 December. *The second build* is a further build of
`7ca134c7b9d6` in a clone of its own, whose sha256 opens `b5f71619`; a bullet names it where its rows ran by it.

*With the word `serve`* marks a row with an overlay: it ran on that base with the production diff of ticket 223's open
pull request laid by `git apply`. That diff holds the changes of the crates' `src` directories and `Cargo.toml` files at
the head `e10b81d8`: 24,755 bytes as `git diff -U2 --abbrev=9` prints them, sha256 opening `b8813c70`. The later head
`b365e9ec` holds the same production lines. Two built forms stand behind these rows, each a release build in a clone
and target directory of its own:

1. The diff with one constant changed, the client program's path. The binary's sha256 opens `0acdc368`. Its rows: the
   unit's streams and stops, the mark under a unit, and repeats of the put-back's rows and of two failed layings.
2. The diff with the same constant at a stand-in. The binary's sha256 opens `827085cb`. Its rows: a laying under a
   restart loop, with and without the mark, a unit stopped by the manager's word, and five of the seven rows of a hold,
   the fill to the spool's budget behind a held record log among them.

Every row that neither these lists nor its own bullet puts on a built form, and that names no other commit, ran on
`7ca134c7b9d6` itself. One set of rows ran with the word `serve` on `182d2dbd02b0`, and its bullet names that build.

- **The lease (steps 3 to 6).** Beside a live service the copy under the lease ended at status 1 with nothing copied in 22
  of 22 tries, and on a stopped root at status 0 in 10 of 10. The ends of `flock` at an absent name and at a file inside
  the data directory, and the answer of `lslocks`, are measured as step 3 states them. In these rows `fuser -v` on the data
  directory named the holder; the code at `7ca134c7b9d6` leaves the dumpable flag of the service's process set.
- **A copy with no lease.** Of 30 copies taken beside a running service under a feed, one run a row, 25 held every key
  answered ahead of the copy, 3 were refused at their start by the line on the stored cursor, and 2 started healthy over
  events whose payloads are gone. This is why the copy aside is taken under the lease.
- **A statement and a check with no lease.** Beside a fed service the statement alone left the record store's log under
  1 MB. The integrity check held the log open and grew it: the first check, on files out of the cache, ran 214 s and the
  log reached 268 MB (record store 539.5 MB). No answered arrival was lost in either row. At the log's bound such a
  command holds the service's work for as long as it runs. In two rows the log stood at its bound of 256 MiB for 65 s and
  for 32 s, the
  service handled nothing meanwhile, and behind the reader's end every answered goal was handled, 12,000 of 12,000 and
  24,000 of 24,000. The `sqlite3` commands that these lines give for a file of the root run under the lease, so on a
  stopped root alone. Two later sets of rows at `7d937f78650c` looked into a running root by another program ("The later
  rows"): while it held one read transaction and the log stood under its bound, every post was answered 202 and every
  task was done in two rows, one look by `tod status` read `pending=19` where the control read at most 1 (the row
  "A look into a running root" does not say how the word reached the running service), and the store's log grew for as
  long as the look stood. Behind such a look at the record store the service folds that store's log into the main file by
  itself, so an operator who sees that log long on a running root once the look has ended has nothing to do. The spool's
  log behind a look is unread.
- **The tell of such a hold.** The health file, standard error and the `status` of the health document (`GET /v1/health`;
  `HealthFile::document`, `crates/tod/src/serve/health.rs`) do not tell it. The document's `host_ms` against the clock
  does. In seven rows, five on the second built form and two on `7ca134c7b9d6` itself, the document stood up to 331 s old
  while it read `healthy`, and its `state` first read `stale` 85 to 390 s behind the start of the hold. Every post was
  answered 202 through a hold of 600 s and handled behind its end. From the build that holds
  `docs/decisions/670-the-health-document-and-two-lines-tell-a-reader-that-holds-a.md` on, as read in the code and in none
  of these rows, a hold of the log of a compartment of the blob store at its bound, 256 MiB, or 448 MiB where the first use
  left a long log and its rounds have not caught up yet, shows in the document, whose
  `status` reads `degraded` with the `reason` `log_pass_held` while a listed source or project has a delivery unread, and
  in a line of standard error that opens with `tod serve: blobs: compartment ` and names the compartment, and both can
  come again behind the end of the hold until that compartment's next commit (`HealthFile::listing`,
  `crates/tod/src/serve/health.rs`; `turned`, `crates/tod/src/serve/run.rs`). By later outside runs, each on one host, at commits not recorded here: the first such
  document came 5.0 to 5.2 s behind the cut with one path fed and 10.0 to 10.1 s with two, in six lives, and 5.5, 15.5 or
  40.5 s with eight. Behind a reader's end at 448 MiB one sync took 11.6 s, posts waited up to 0.4 s, and an end of the service
  waited for it (once). Behind a kill 2 s into such a sync the first healthy document came 14.2 s behind the start, and an end
  inside the copy waited 19.8 s (two runs). No answered post was lost.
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
- **`tod status` on a stopped root.** At that commit the first word at status 0 folds the three logs: the main files change, and
  the logs and index files of the record store and the blob store leave. Since the change of issue 682 a compartment's log of
  4,096 frames or more that is not yet in its main file stays beside it (not played). A later one changes the spool's index
  file alone, and the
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
  by `cp` in its own order was written in 227 to 241 ms, and no start of a restarting unit fell inside a laying: that is no
  proof that none can, and the mark and the stop word stay the guard. The five were laid with `--reflink=never`, in two of
  the five rows with `--sparse=always` beside it, and with no sync. They ran on `7ca134c7b9d6` itself with the second
  build (`b5f71619`), the service as the measurement's own child under a unit of the user's manager: four at a restart
  interval of 2 s, and one at 100 ms with the start limit off. The stop word that step 7 states was said in the same five
  rows, on that tree and by that build. By reference, as step 6 words the line, the copy ended inside 6 ms, on the tree and
  by the build of the next bullet.
- **The sync and the first start (steps 6 and 7).** These rows ran on `182d2dbd02b0` unchanged, with the measurement's own
  test files and not with the word `serve`, by a release build whose binary's sha256 opens `1b45ddfd`: one XFS volume, a
  root of 2.1 GB with 2,010 keys, and the service as the measurement's own child under a unit of the user's manager. Where
  the copy shared its blocks, the sync took 9 to 23 ms in three rows, and the start read healthy inside 0.4 s behind the
  start word in four rows, three of them with the sync. Where the laying wrote the bytes, by `cp -a --reflink=never`, the
  sync took 15.5 to 15.7 s in five rows. The start then read healthy 0.2 s behind its word in three rows, and with no sync
  15.6 to 16.3 s on in three rows. A service at work behind each form of the laying took 300 posts of 1 MiB in 8.93 to
  8.96 s, with the same pending age and the same rest, in two rows of each form. That workload appends, and it times the
  spool's commits.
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
  `0|0|0`, the integrity check of step 5 told the damage at status 11, and the laying of step 6, which had four acts and no
  read of the holders then, brought a healthy start
  with 25 of 25 keys handled. This is one row, on `7ca134c7b9d6` unchanged with the second build (`b5f71619`). A start on
  that store wrote its start line and then its refusal, as step 2 says. Two refusal lines that step 5 does not list were
  read in that row, `tod status: the status read failed` and the line of step 2 that ends with `corrupt error, code 11`;
  both fall under "Any other line: stop".
- **What the reads print (the state, steps 2 and 4).** The opening of a line under `journalctl -o cat` and in the plain
  form, the health file written anew by each start, and the first line of `sqlite3` at a terminal are measured as those
  places state them, in the plays' rows on `7ca134c7b9d6` unchanged, with the host's `sqlite3` 3.40.0. The command of step 2
  that prints the start lines ran in the second play, on systemd 252, in the form that step 2 words now; the form of
  `a5a55558` printed no entry. The order of a start's lines, and the command that prints the lines of one process, ran
  with the word `serve` on `182d2dbd02b0`: the
  diff above with the client program's path at a stand-in, a release build whose binary's sha256 opens `4b8dd93b`, and a
  unit of the user's manager whose program is that binary's `serve`, on a root of 2.1 GB with 2,010 keys. The command ran
  in three rows, the start refused by `rows` in two, and the start on two zeroed pages in three.
- **The lines played.** Twice a script that says each act by the wording of this file and of `the-replacement-word.md`
  played both procedures under a unit of the user's manager, each time at a head of these files. At `c8583683` it played 43
  acts on a sound stopped root, each good end as the lines state it, both procedures to a healthy start, and all 25
  answered keys were handled. At `a5a55558` it played 54 acts: the same on a sound root, then on a record store with two
  zeroed pages, then through step 6, step 7 and the second procedure. Each act that `a5a55558` had changed was played, and
  all 25 answered keys were handled.

  In every play the unit started the measurement's own test program, which runs the serve entry of the package's library
  on the tree of `7ca134c7b9d6` unchanged, since the binary of that tree holds no word `serve`. `tod status` and
  `tod replace-spool` ran from that tree's built binary, the second build (`b5f71619`). The operator's record names the
  head of the lines and that build.

  Not played as worded here, since they changed behind `a5a55558`: the second reading of step 1; the sentences of step 2
  around its journal commands; the holder and flush checks of step 3; the first command of step 4; the WAL and holder checks of step 5; step 6 as
  five acts, with its test of the copy, the read of the holders, the checked flush, the read of the laid root, cancellation reconciliation and the second run
  behind a start inside a laying; the second reading and the lines of the start in step 7; the removals of both files; the
  `fuser` command of the second procedure; and the stop of the unit ahead of a hand-over.

  Not played: a root refused by the word `rows` in fact, a start with no trust anchor, the bad ends of steps 4 and 5 but
  for those of the damaged record store above, the other rows of the word's table, and a left-over `spool-next-<ms>`.
- **The lines played at the head.** The two lists above say what the two earlier plays left out. At `1c90686e` a session
  that built none of these files played both procedures by scripts that hold each command as worded there: 25 plays of
  500 acts. In the removals alone the operand of `rm` was typed as the recorded absolute path, since a rule of that
  session bars a variable there, so their tests and their ends are measured and their operand as worded is not. 473 acts
  ended at the stated good end, 24 at another end that the files name, and 3 at neither, each of the three a read of the
  holders beside a running service without root's rights. One run a row:

  - A told cut, the main file one version of a row ahead of its log: five stops of a unit under a feed, and one of a unit
    that restarts. Steps 1 to 5 and 7 brought each to a start that read healthy twice, with every answered key handled
    once.
  - A root of two lives, once by each answer of step 2. By "yes" and by "no" step 6 brought a start that read healthy
    twice, with 200 of 200 keys of the laid copy handled; by "yes" the 500 keys since that copy were absent, as step 2
    says. By "no" the statement ended at status 11, a start and `tod status` were refused under the mark, and the copy
    aside kept its bytes.
  - A cancel that found no task: status 1, then the pause at status 0 with `paused=yes`, the mark laid again, and the stop.
  - The reads, each at its good end: the journal command of the state 10 times, the two of step 2 11 times each, the first
    command of step 4 12 times, and `tod status` and check 1 on a laid root 3 times each.
  - The copy of step 3 beside a running service: status 1, no line, and nothing at the copy's name.
  - Check 2 of step 5: status 0 with the log absent and with an empty one, 1 at 4,152 bytes, 2 with a directory that did
    not list and with `data` empty.
  - The statement beside an open read of another `sqlite3`: `1|1|1` at status 0. `fuser` named that program, and behind
    its end the statement gave `0|0|0`.
  - The removals of the cleanup: a copy aside and a moved directory went at status 0, and a path cut short to `<data>`
    behind `=` ended at status 1 with nothing removed.
  - The flush session, opened 16 times: `syncfs` returned the prompt with no line, 14 times of 14.
  - The second reading of step 7, 58 to 66 s behind the first, at 18 starts: `healthy` with the same `pid`, and no
    refusal in the lines of the start.
  - The replacement word: "What was measured" of `the-replacement-word.md` states its rows.

  The host: aarch64, kernel 6.18.65-130.183.amzn2023, XFS with `reflink=1`, `xfs_io` 6.12.0, `sqlite3` 3.40.0, `flock`
  and `lslocks` of util-linux 2.37.4, `fuser` of PSmisc 23.4, systemd 252. The units' program, `tod status` and
  `tod replace-spool` were one release build of ticket 223's branch at `f187926a`, whose sha256 opens `3eefab77`. By that
  branch's code the service clears its dumpable flag at its start (`forbid`, `crates/tod-host-os/src/dumps.rs`), so the
  descriptors of its process are root's to read. The default branch holds no such code yet.

**The later rows.** Each row below was played or read behind the rows above, at the commit and in the setting that it
names, one run a row, and no figure is a bound. *The later play* is an outside play, twice, at `1333f162246f`, on one host
with XFS, 108 acts a play, in a unit of the user's manager with `Restart=on-failure` and `RestartSec=500ms`, whose program
was the play's test program over the service's entry, with no root's rights.

- **The seven steps and the start limit (steps 1 to 7).** The later play. Each of the 40 commands of the seven steps ended
  as its line states, on a fed root that starts healthy; no start refused by the word `rows` was played, and `tod check` was
  not played. The commands of `tod status`, `tod pause`, `tod resume` and `tod cancel` held `"$data"` then. The first
  holders command of step 5, then
  without the path `spool.db`, ended at status 0 beside a holder of `<root>/var/tod`, with both processes named at that
  path. Under the manager's limit of 5 starts in 10 s one start beside a holder ended at status 0, the program ran five
  times, each run was refused with `tod serve: another process holds the root`, and the unit failed with
  `Start request repeated too quickly.`. The start 5 s on ended at status 1 inside 8 ms. Behind `systemctl reset-failed`
  the start read `healthy` at once and 61 s later.
- **The cancels and `tod resume` (step 6).** In the later play a cancel of a done task ended at status 1 with its line.
  Read at `c68eefe9b67e`, the service a plain child process, in two pairs of rows: a cancel ended at status 1 with the one
  line for an id that was never a task, for a task bound behind the copy and for a task whose arrival came behind the
  copy. The order of the ids alone told the tasks apart. Played at `a61af22a016d` on a configured service, in units of the
  user's manager with no root's rights: a cancel that found its task on a laid root ended at status 0 and the task did not
  run behind the start, 8 of 8, and `tod resume` on a laid root ended at status 0 with `paused=no`, once; for a
  configured root see also "What was measured" of `a-first-configured-start-on-a-fresh-root.md`. The rule of the
  arrival's time was not played.
- **Faults laid into a stopped root (the state and step 5).** Read at `c3beb43abe59` on one host (aarch64, XFS), where a
  test program of the measurement ran the service's library entry. The measurement laid each fault once, into a copy of
  one root that was killed while it took in, and none is a state that the service made: three rows of the line on the
  acknowledged position, with the record store's log gone, empty or cut to 20 bytes, six refusals with an engine's code,
  four faults of `blobs/LAYOUT` and two rows of the `(tail)` line.
  With `spool/spool.lock` moved away, twice, the two starts of each time ended at status 1 after 5 s with
  `hold the live spool failed with code 0`, and the health file read `unhealthy` with `spool`. The word ended at status 0
  on that root, and no start made the file. With an empty file of mode 600 at that name the start entered, and its 24 runs
  finished.
- **Refused writes and the health file (steps 5 and 7).** Read at `c3beb43abe59` in the setting of "Faults laid into a
  stopped root", under a
  layer in the service's process that refuses writes. No volume was filled, and a service under a unit that starts it
  again is unread. 9 of 9 services ended inside 1 s of the first refused write, 0 of 765 answered deliveries were absent,
  and the health file kept `healthy` or `starting` with the ended pid. 10 of 10 starts under the layer ended at status 1 by
  a line that names the store. `tod status` and `tod pause` there ended at status 1 with `I/O error, code 4874` or `4618`:
  this row does not say how the layer stood in the process of those two words, which open the stores themselves. The text
  `full error, code 13` was read at starts and at a service's own end. At four faults of the health file, each once,
  the word ended at status 0 and the start wrote a new file.
- **A look into a running root.** Played at `7d937f78650c` on a configured service at the library's entry in a unit of the
  user's manager, with a stand-in provider that answers at once and the repository's test agent, on one host whose file
  system was not recorded: two plays with a look, and a control for each. A `sqlite3` opened read only held one read
  transaction for 150 s on the record store's file while 152 tasks ran, and for 200 s on the spool's while 602 ran. Every
  post read 202, 150 of 150 and 600 of 600, every task was done, and the spend rows equalled the control's. The health
  file read `healthy` and `tod status` ended at status 0 in 109 of 109 looks, with no journal line. This row does not say
  how that word reached the running service: with no front named, as in check 3 of step 5, it ends at status 3 there
  (`held`, `crates/tod/src/forward.rs`). One look read `pending=19`
  where the control read at most 1. The record store's log stood at 46,333,552 bytes against 4,144,752 with no reader, and
  the spool's at 14,844,392 against 4,140,632, each read once when the reader left. The adapters of the record store and of
  the spool try to fold a log behind a commit once it holds 1,000
  frames, and a reader can hold that back. Unread: a reader held until a bound of the volume.
- **Behind such a look.** Played at `7d937f78650c` in the setting of "A look into a running root", but for the provider's
  answer time,
  which this play's record does not name, and on one XFS volume. Under a look 100 tasks were done and the record store's
  log stood at 31,143,112 bytes beside a main file of 69,632. The look ended at 40 s, and the main file read 69,632 at
  41 s and 356,352
  at 46 s. The log's file kept its length, 31,151,352 bytes, in every look of the next 57 s, and a clean stop left no log
  file. A start on a root killed by signal 9 with a log of about 93 MB under a held look read healthy in 683, 791 and
  867 ms, against 248, 258 and 297 ms with a log of about 4 MB, from the unit's start to the first `healthy` of the health
  file, which was read every 50 ms. Behind each start the sink held its 300 lines and the health document read `pending` 0
  for `triage`. Unread: a log near the 256 MiB that a start walks, a look still held when the unit starts, and the spool's
  log.
- **The pages played again (steps 1 to 7).** Played at `92a9c3140e05` by an outside operator, on the default release
  build of the merge base `1fd9b06ac0a4`, which starts no session: one host, XFS with `reflink=1`, one unit of the
  user's manager with `Restart=on-failure`, a fresh root fed 445 posts, no root's rights, one run a row. Of 234 acts 208
  ended at the good end and 26 at another worded end; `tod check` was not played. The read of the holders ended at status 0
  in both forms beside a plain holder, and at status 1 with no line beside a holder in a private user namespace. The one
  retry behind a read that
  named no process was run at steps 3 and 5. One start beside a holder ran five times, each run refused. The next was at
  the start limit, and the one behind `reset-failed` read `healthy` twice. The command of step 5 made `spool/spool.lock`,
  and the start entered. `tod status: the stores did not open` was read under the mark and with the data directory absent.

*Played on 30 December 2026* on one host, once each, on a made root of the build that these lines came with: `tod spend`
with a carry that wrote, the same figure again and a lower one; and the look at the start limit behind six kills by signal 9
in a unit of the user's manager (`systemd` 252), to its `reset-failed` and the start behind it. The counts and the cases
that the text above gives as an outside play, or as played on roots laid by hand, are of plays of others. Later on that day,
at `6841b20aeba6`, once each with no unit: acts 1 to 3 of the carry behind a gain and two raised caps, and a start ahead of act 1; a figure typed
too high and its way back; the line on a busy error, code 5; the read of "A held log", with no log at its cut; and `cursors=`.
An outside operator played those acts of the carry, that way back and `cursors=` too, at `32798ce13`, once each, in units.
*Played on 31 December 2026* at `df20e047f7a0`, once each, in units of the user's manager, with no root's rights: from a refused start
by step 1, the read, *End* and step 7 to a healthy start, with a holder of a compartment's file, of the spool's too, and of an index
alone; and "A held log", no log at its cut, with the service at work and gone.

**Not measured:** each end of the word `tod check` that this page does not mark as played, but for its time and memory in
step 6; the command that makes a mark
durable; the longer text of `index`, the longer text of `tail` behind a real fault of a volume, a refusal that
says that a store's log does not stand on the
volume, a refusal for a failed cut of an index, the rule on an older build in "The state", and a refusal behind the cut
of a store's index, none of which a play of these lines met
(`docs/decisions/564-a-start-keeps-a-whole-store-and-tells-a-lost-pass.md`); "Three lines end at the copy aside", whose
first and third lines rest on cases of `the_status_judges_a_root_as_a_start_does` (`crates/tod/tests/serve.rs`), the
third for the cursor of `triage` on a case of `crates/tod/tests/start/root.rs`, and whose second line is read in the
code; the two lines behind that list, on the spool's log and on the record store's log, whose forms at a start and
`tod status`, and for the second at `tod pause`, `tod resume` and `tod cancel`, stand in the landed cases
`s11_the_status_and_a_start_refuse_a_spool_log_with_answered_appends_behind_a_failing_frame` and
`s10_each_word_and_a_start_refuse_a_log_with_commits_behind_a_failing_frame` (`crates/tod/tests/serve.rs`), and whose
forms at `tod replace-spool` are read in the code alone for the second and stand for the first in `crates/tod/tests/start/refused_root.rs`
(`a_spool_log_with_answered_appends_behind_a_failing_frame_keeps_each_file_of_the_root`); the text with code 5 in step 5, which rests on a case of the
spool's adapter
beside a holder, the operand `spool.db` of the two `fuser` commands there, and the second of the two at a line that names
a file; the one retry of step 4 and that of `the-replacement-word.md` where no row of the read of the holders names a
process; in step 5 too the read of the volume's room at a refused write with its two ends; any read of the
holders with root's rights, which the host of the play at the head does not grant; in
that play, a unit of the system's manager, since each unit was one of the user's manager, and a client program other than
the stress stage's synthetic feed; a pair made with the page count alone moved, which would show what sorts the
statement's ends after a laying by hand; a volume that is full in fact; a start with no trust anchor; a crash between the
copy and the sync; a writeback failure during copying, which the flush session is there to tell; a file system that
shares no blocks; a root larger than 2.1 GB laid by reference; a workload that changes pages in place on a root laid by
reference; a copy laid from another volume; the end `database is locked` of step 4, which is read in SQLite's
documents; the ends at which steps 4 and 5 stop, which are read from what each command needs, but for status 2 of check
2 and the refused writes at check 3; a line `-- Boot <id> --` in step 2, read in the output of systemd 252 on another unit;
a host restart inside the
procedure; an `sqlite3` older than 3.37.0 at the first command of step 4; a read of the holders on a root whose directory
is a mount point; the room ahead of a copy; the second run
of the five acts; in step 6 the read of the arrival's time, the hand-over of a cancel with the key of its delivery, there
and in the cleanup, the stop at another end of the pause or of `tod resume`, the replay of an incomplete list of cancels,
and "The hand-over of a stop" with the words said behind it; in step
7 the read of the lines where `MainPID` or the file's `pid` is another at each read, a start in an hour that the clock
repeats, the look at the start limit for a process that failed or a restart, the read there of the starts ahead of `from`,
and the stop at a second round of that limit; the operand of the cleanup's
removal as worded; `<data>` taken from a line of the unit.
