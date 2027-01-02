# A copy of the data directory

## The state

A whole copy of `<data>` is to be taken. For the deployment's own copy, which step 6 asks for, and for the copy ahead of
a start that raises the record store (`a-first-start-that-raises-the-record-store.md`), take points 1 to 3. For the data
directory of a new root, take point 4, which says when to take the first three. Points 5 and 6 are rules for every copy.
A whole copy holds every entry of `<data>`: the three stores, `records/`, `blobs/` and `spool/`, and the file
`sink.jsonl`. It also holds, where `<data>` has them, `sandbox/`, which a service configured for the agent makes
(`agent_dirs`, `crates/tod/src/serve/wire.rs`), and each `spool-retired-<ms>` and `spool-next-<ms>` of
`the-replacement-word.md`.

`README.md` says how to read `<root>`, `<data>`, `<unit>`, *status*, *the read of the holders* and *stop*. *The first
procedure* is `a-start-refused-by-the-word-rows.md`, and *step N* a step of it.

## Set the names

    data=$(realpath -e "<root>/var/tod/data") && at=$(date -u +%Y%m%dT%H%M%SZ) && test -d "$data/records" && echo "$data $at"

Good end: status 0 with one line, the path and the time. Write both down. "Set the names" of the first procedure says
what to do at any other end, in a new shell and where the host restarted.

## 1. Stop the unit, then copy, ahead of every word

Read what needs no stop while the unit still runs: the release by `uname -r`, `xfs_info` on the mount point of `<data>`,
and the room, as step 3 reads them. A bad end there leaves the unit as it runs, and no copy is taken. Read all three
again behind the stop, since the root and the room can change. Where `xfs_info` prints `reflink=1`, step 3 names no bad
end of the room: write down what `df -h "$data"` and `du -sh "$data"` print, and go on.

Take two reads more there, and at a bad end leave the unit as it runs. The read of the holders below names a mount point beside a running
service too: go by the rule on one below. Without root's rights the deployment's record names each program that can reach the root,
what holds off whatever starts it, and who reads its process id at the stop and ends it by *End*.

Beside a running service each command of this page that runs under the lease ends at status 1 with no line. `tod check`
ends at status 3 there, and so does `tod status` with no front named. None is a fault of the root: the unit still runs.

Take step 1 to its good end. Then read the holders with root's rights, and end each by *End*, but for the rows that `README.md` sets apart:

    fuser -v "${data%/*}" "${data:?}" "$data"/* "$data"/*/*

Good end: status 1 with no line, or status 0 with rows of mount points alone. **A mount point at `<data>` or below it** is no stop
for the copy, which moves no directory. It is one for each start that counts on step 6 to lay this copy, as at a raise, a gain or a
deploy, since act 2 there moves a directory and no mount: end no process then, make no such start, and hand that over. Write into the
record of any other copy that step 6 lays it over no such root. One at `<root>/var/tod` alone is no stop. `cp -a` copies what the
mounted volume holds (one play), and writes every byte, whatever `xfs_info` prints. So the volume of the copy's name has to show more
room than `du -sh "$data"` prints, here and at points 2 and 4, or stop: `df -h "${data%/*}"`, and for a copy into `<new>` `df -h` on that.

Without root's rights that read is no proof (`README.md`). Write its end into the deployment's record then, and go on
only where the record names every program that can reach the root and each of them is stopped. Otherwise stop. A program that
the record alone names ends by *End* too, with its id and the line of the `ps` of *End* in the record. Behind the signal that `ps`
prints nothing then, at status 1. Where the record lacks that id or its end, stop, and hand it over.

Keep the unit and every other program off the root until the read back of point 3 has ended, and say no word of `tod` on
it before then. These lines give no other way to take a copy:

- The first word at status 0 that opens the stores changes files of `<data>` (played with `tod status`; the row
  "`tod status` on a stopped root" of the first procedure names them). `tod check` opens no store and changes none.
- Behind a refusal that ends with `the stored cursor <n> stands past the last position <m>` an earlier build had emptied
  the spool's log, in each of 32 refusals on logs with one byte changed (measured at `c48f2880e4eb` and `7ca134c7b9d6`).
  A copy taken then holds less than one taken ahead of the first word that opens the stores. A build that judges the
  cursor ahead of the spool's open (`first_steps`, `crates/tod/src/serve/setup.rs`) keeps the spool's files at that line,
  for the cursor of `intake` and for that of `triage`. The line names no source, and the act is the same for each: the
  copy aside, then the stop. A word or a start of an earlier build on that root empties the spool's log all the same.
  From ticket 623 on, a start, `tod status` or `tod replace-spool` that this line or a later judgment ahead of the
  stores' writes refuses, such as one of a blob compartment's log, keeps the bytes of each main file and each nonempty
  log where no layout step was pending at the start. An empty log can disappear or be made anew, its mode and an index can change
  (`docs/decisions/623-a-refused-start-or-word-keeps-each-store-s-main-file-and-log.md`). That holds for the cursor of a
  stored project too, whose line is the same. A `tod pause` can also end with the line of a compartment's log. It keeps
  that compartment's files, and by then it has copied the record store's log into its main file. The order here stays:
  stop, copy, then the first word.

  Behind a refusal that ends with
  `spool: <data>/spool: the acknowledged position <n> stands above the stored cursor <m>` (`spooled`,
  `crates/tod/src/serve/wire.rs`) the word of a build ahead of ticket 623 had changed files of the three stores ahead of
  the line. That was measured with the word of `c68eefe9b67e` on clones by reference of a running root whose service was
  configured for the agent, and with that of `1336a6f62aa1` on two copies by `rsync -a`. A copy taken then does not hold
  the files as they stood ahead of the word. From that ticket on this line too is such a later judgment, and what the
  paragraph above says of the main files and the logs holds for it. The act is the same behind each build: at this line
  take no new copy, keep one that stands, and stop (step 5).

## 2. The copy

Take the flush session, the room check, the command and its ends from step 3, as they stand there:

    test ! -e "$data-aside-${at:?}" && test -d "$data" && flock -n "$data" cp -a --reflink=auto "$data" "$data-aside-$at" && echo "$data-aside-$at"

At status 1 with no line and without root's rights, read `ls -d` on the copy's name and the unit's `MainPID` by
`systemctl show`: where the name stands, take a new `at`, or another `<new>` in point 4; where `MainPID` is not 0, take
step 1 again. Where neither reads so, stop.

Finish the flush ahead of point 3. Where the flush ended in an error, was cut or was not read, record the copy as
discarded (point 5) and stop, as step 3 says: no later flush, read back or start makes up for it. A later try is a new
copy with a new `at`.

"A copy of a spool directory carries `spool.lock` or a new empty file of that name."
(`docs/decisions/161-an-opener-holds-spool-lock-for-the-length-of-open.md`). The command copies `spool/spool.lock` where
`<data>` holds it. In either case make no file in a kept copy (point 3). Where `<data>` holds none, neither does the copy:
write that into its record. The new empty file then belongs to the root that is to start. It is made ahead of that start
and, in a new root, behind the read back of point 4: a regular file of mode 0600 with no second hard link (the same
entry). Without it the second of a start's two opens of the spool is refused (`open`, `crates/tod/src/serve/wire.rs`),
while `tod status` opens the spool once and can read status 0. No landed line gives a command that looks for the name or
makes the file: read a listing of the directory `spool`. Where the name exists, check the entry without following a
symbolic link: it must be a regular file with one hard link that the service's user can open for reading. If the entry
is unusable or you cannot establish those facts, keep the copy unchanged and stop before starting the root. The name
alone and status 0 from `tod status` do not establish that the second open will succeed.

The command does not copy a root that a service holds (step 3). A program that has a store open by the engine beside the running
service, such as `sqlite3`, can hold its log back (for a compartment "A held log" of step 7). For `rsync -a` and `tar` these lines give no command.
"What was measured" holds the rows of their copies, taken without the lease under a running service, each a copy that
point 5 discards.

A copy or a backup of a few hundred megabytes on the service's volume held up the service's posts, where it was written
while the service was up or stood unflushed when the service started. The longest post took 0.4 to 1.3 s, in three rows
of one run each. Those rows rest on one size, one host and one volume, on a file copied with no reflink and on a build
that is not the shipped binary, and their cause is not traced.

The copy stands beside `<data>` on the same volume, so a loss of that volume takes both. On a root whose service is
configured for the agent, a session's unit hides `<data>` and no copy beside it (`Unit::words`,
`crates/tod-sandbox-unit/src/unit.rs`). Before an unpaused start or `tod resume`, check that each kept copy is below
`/home` or `/root` where the unit hides it, or where the service's user cannot read it. If you cannot establish that,
leave the unit stopped or the store paused. Keep the copies out of reach for as long as sessions can run
(`docs/decisions/551-a-triage-session-is-handed-the-prompt-and-three-typed-values.md`; not played): point 10 of
`a-first-configured-start-on-a-fresh-root.md` says what is asked of each ahead of the resume. A deployment can
name another place, whose home is the decision entry of the ticket that deploys. On a volume that shares blocks (step 3)
the copy can hold the very blocks of `<data>`:

- A fault in a shared block is in both, and `diff` can read one block twice.
- The copy takes its room later. Each shared block that the service writes anew takes a new one, for each kept copy up to
  about the size that `du -sh` prints for it (not measured). `du` counts shared blocks in full, so that size is no room
  already taken. Hand it, with what `df -h "$data"` prints, to whoever owns the deployment.

## 3. The read back and the record

With the unit still stopped, and ahead of any word:

    diff -rq --no-dereference "${data:?}" "$data-aside-${at:?}"

Where the two are the same it prints nothing until it ends. Let it end: no time counts as hung, and none was measured on
a fed root. "Set the names" of the first procedure says what to do where the shell answers with a line on a name.

- **Good end:** status 0 with no line. `diff` read the same names and bytes in both. It reads no mode and no owner, and
  it does not say that the directory was sound.
- **Status 1 behind a failed write-back:** each line is `Files ... differ`, and since its last good start the unit's journal holds `I/O error` or `handle is dead`. The kernel's cache can then hold bytes that the volume
  lacks, and so does a copy by shared blocks (`reflink=1`, one volume). Keep this copy, its `at` and a mark of point 4 as they stand. With root's rights read `dmesg | grep -E 'Shutting down filesystem|Filesystem has been shut down'`.
  Go on to act 1 where that prints nothing and one file alone differs: a `blobs/<name>.db` behind the line `copy the compartment's log failed: I/O error, code 5`, or `spool/spool.db-wal` behind `the spool's handle is dead` and a
  failed flush of an earlier copy. Everywhere else keep this copy, lay it nowhere, take no other, leave the unit stopped and hand it over to whoever owns the deployment (not played): at the first line with code 1034, or beside a
  line of `dmesg`, no run took a copy, and behind no other line did a run's copy differ.
  1. Act 2 drops the bytes that the cache alone holds. So first copy `<data>` to `<other>`, an absent name on another volume, by the command of point 2 with `--reflink=never`, finish its flush, take `diff -rq --no-dereference "${data:?}" <other>` to status 0, and keep `<other>` at every end (not played).
  2. Only where the stop covers every program of the host, since this drops the cached pages of the whole host: say once, with root's rights, `sync && echo 1 > /proc/sys/vm/drop_caches`, to status 0.
  3. Say the read back above again, `<data>` against this copy, the one aside or in `<new>`, and write both ends down. Status 0 with no line is the good end: in 4 of 4 runs the service started from such a copy held each post answered 202 (decision file 749), no proof for another root. At status 1, and there alone, record this copy as discarded, take and lay no other, leave the unit stopped and stop (not played). At any other end of an act, or where one cannot be taken, keep this copy and hand it over as above (not played).
- **Any other status 1,** with a line `Only in ...` or `Files ... differ`: record the copy as discarded (point 5), set a new `at`,
  write it down, and take points 1 and 2 again.
- **Any other end,** or a word or a start that ran between the copy and this command: stop, and keep the copy. Behind
  the first word that opens the stores this command tells nothing of it: it then ended at status 1 on a copy that had read
  status 0 (played).

Write into the deployment's record, for step 6: the two ends of point 1, the status and the path of the copy, the end of
its flush, and the end of this command with its time. For as long as the copy is kept, write down there each `tod pause`,
`tod resume`, `tod cancel` and `tod spend` said since the copy, one that the running service took too, with its time, its
end, the task id of a cancel, and the figure and the name of a `tod spend`. Where none was said, write that down: step 6
needs the cancels and whether the store was paused.
Write down the `spend` lines of `tod status` too, with the time of the read: at each planned stop, and beside the running
service through the front at an interval that the deployment's record names. Step 6 carries the last of them, and what was
charged behind it no line tells. Never open the kept copy for them.
Write each of these times in UTC, by this host's clock. Beside the end of this command write the error that this host's
clock had at that time, as far as the deployment knows it, and write that it is not known where it is not: no landed
line reads it.

For each cancel write down too the time of the arrival whose task it names: when this root first took in the delivery
that the task came from. Beside the task id write the delivery's key, which is the `id` of the posted body, with the
source that took it in, and the start of the sender's first sending of that delivery, its earliest attempt, answered or
not, in UTC or with its offset, with whose clock gave it and that clock's error at that time, as far as it is known: no
landed line reads any of these. Where step 6 reads an arrival, it reads that start and not a recorded time of the
arrival alone, since such a time can be that of a later sending. No landed line gives a command that reads that time:
take it, in UTC, from the deployment's record of the sender, and write beside it whose clock gave it. Write that none is
known where that record does not tie the delivery to the task id, or where a retry, a late answer or the two clocks leave
open on which side of the end of this read back it falls. The time in the copy's name is no such bound: the unit can take
deliveries in behind it. Step 6 reads the arrival's time where it gives a rule for it. Where it gives none, or no time is
known, its stop at `no task stands at the id` stands. Where the data of this root was itself laid from a copy of another
root, directly or through other copies (point 4), write that down: for step 6 the sendings to that root count as sendings
of the delivery.

Keep the copy as it was read. Say no word of `tod` on it and start nothing on it, since a word can rewrite its files
(step 3). Write down anything else that wrote to it: from then on it is not the copy that step 6 asks for. No landed line
gives a command that tells a file changed, added or lost behind this read back, and step 6 reads four names alone.

**Ahead of step 6 of the first procedure, stop** where the deployment's record does not show, for the whole time since
the read back ended at status 0, that nothing wrote to the kept copy and that nothing was removed from it. No landed line
gives a command that tells it: read the deployment's record of the copy instead, and write that line there for as long as
the copy is kept. A start behind a copy that lacks files can read healthy: measured at `7ba22e8b544f`, two runs, a whole
blob file of an earlier moment beside later records started healthy with 40 of 960 named blobs absent and no line.

The ends of the taking close with the next `tod status` on `<data>`. A copy taken at one of the lines of "Three lines
end at the copy aside" of the first procedure has no such close: say no word there, and hand the copy over. Ahead of a
raise that is point 4 of the page of the raise: go there. Otherwise run the `tod` that the unit starts (`README.md`). No
landed line gives a command to identify that executable. Read its absolute path from the deployment's record of the unit
configuration loaded by the manager. If the record does not identify it, stop. Use that path in place of `tod` below:

    env -u TOD_FRONT_FOR tod status "${data:?}"

Where the shell answers this line with `data: parameter null or not set`, `tod` did not run and nothing changed: take
"Set the names" of the first procedure, then the word again.

- **Status 0:** write it down, and start the unit by step 7. The procedure ends there. This status judges no copy: check 1
  of step 5, and `tod check` on the record store, alone look for a damaged page. So ahead of a start on a copy take `tod check` as
  point 4 has it. Of four copies of a live root one passed `tod status` and ended `tod check` at `class=receipt`, and a start on it
  wrote further reports behind the missing line (an outside run). From its next report on, that word reads `class=shared` there in
  the place of `class=receipt` (played). `tod status` writes on a stopped root too:
  for each alert that it records anew a note in `records/` and the alert's text in the source's file below `blobs/`, the
  onset of old work on the source's row, the store's clock mark, and `spool/spool.db-shm` at each run. So a copy on which
  it ran differs from its source in these, and in the logs that the first run used: a compartment's log of 4,096 frames or
  more stays beside its main file.
- **Any other end:** write it down, and read the line by "The line of a refusal" of step 5. A line that holds
  `are not of one life` takes the first procedure from its start. In these three cases begin here again at point 1, with
  a new `at` and a record of its own, ahead of a further word:
  - behind the first procedure;
  - behind the end of each holder, since no read shows that it wrote nothing;
  - behind the one start that the row of the pending layout steps asks for, once its stop has reached its good end. Where
    that line prints again behind the new copy, stop.

  At every other line stop.

The copy is the one that step 6 asks for only where its own record holds the good ends of points 1 to 3 and, as the last
end of this word, status 0.

From that word on "no read of a copy is sure to tell one that stopped ahead of its logs" (step 6), and the record alone does.

## 4. A copy into a new root

A copy into a new root makes no configured root of one that holds the source `intake` alone, and a first configured start
takes `a-first-configured-start-on-a-fresh-root.md`. A root laid from a copy that was taken ahead of a gain lacks the
projects of that gain: "The copy laid back" of `a-configured-root-gains-projects.md` says what a later start and a resend
do there.

`<new>` is a directory that stands, holds no `var` and is on XFS, since a start refuses another file system (`on_xfs`,
`crates/tod/src/serve/setup.rs`). It belongs to the user that the service runs as, and each directory above it to that
user or to root. Its owner alone can write to each of them, for as long as a service runs there (the head of
`crates/tod/src/stores.rs`). A start that reads healthy says nothing of this, and no landed line gives a command for it:
read it in the deployment's record, and stop where the record does not say.

While the unit of `<root>` still runs, set the name:

    new=$(realpath -e "<new>") && test -d "$new" && echo "$new"

Good end: status 0 with the path. Any other end: the path is wrong; correct it and run the command again. Where the shell
answers a later command with a line on `new`, run this one again and then that command. `df -h "$new"` prints the mount
point in its last column. `xfs_info <mount point>` ends at status 0 on XFS: at any other end take another `<new>`.

Before stopping either unit, check that the printed `new` is outside `data`: it must neither equal the recorded path
nor begin with that path followed by `/`. If it names the same directory or a directory below it through another mount,
the same rule holds. If the paths overlap this way or their relationship is unknown, stop without creating `var`.

No landed line gives the unit that starts there, *the new unit*: read instead that
`systemctl show -p WorkingDirectory <the new unit>` prints `<new>` behind `WorkingDirectory=`. Where it prints another
path, or anything else, stop. Take step 1 on the new unit to its good end, and hold off whatever starts it until step 7
does. Then take point 1 on `<root>` and its own unit.

Then, as the user that the service runs as:

    : "${new:?}" && mkdir -m 0700 "$new/var" && mkdir -m 0700 "$new/var/tod" && mkdir "$new/var/tod/restoring"

Good end: status 0. Any other end: stop. The last directory is the mark of step 6, act 1: while it stands, a start and
`tod status` on this root are refused. It bars no start that was under way ahead of it, and a restart of the host ahead of
the good end of the flush can lose it. Write into the deployment's record when you lay the mark and when you take it away:
the rule of the next paragraph reads that record. The mark refuses `tod check` too, by `tod check: the stores did not open`.

**Where the host restarted** behind this command and ahead of step 7 (not played), take step 1 on both units, and keep
whatever starts either of them held off. Then lay the mark again by the command that `tod check` below gives for it, and
read its end:

- **`File exists`, and the deployment's record shows that the mark was laid once and never taken away, and no start on this
  root:** record the path as discarded, and take this point again with another `<new>`.
- **Status 0, or `File exists` with any other record:** a start can have run on this root. So it is where the restart lost the
  mark, where you had taken it away ahead of the restart, also where it stands again, and where the record shows a start or
  cannot show that the mark stayed in place. Act as at status 3 of `tod check` below.
- **Any other end:** keep the root, stop with both units held off, and take no further copy.

Then take point 2 on `"$new/var/tod"`. Open the flush session by
`: "${new:?}" && xfs_io -r "$new/var/tod"`, with `new` set in that terminal first. For the room, compare
`df -h "$new/var/tod"` with `du -sh "$data"`. The command, with the ends of step 3, is:

    test ! -e "${new:?}/var/tod/data" && test -d "$data" && flock -n "$data" cp -a --reflink=auto "$data" "$new/var/tod/data" && echo "$new/var/tod/data"

Finish the flush. Then read back, with the three ends of point 3, and write the end down:

    diff -rq --no-dereference "${data:?}" "${new:?}/var/tod/data"

Behind the good end of the flush and status 0 here, and at no other end, take the mark away. Good end: status 0. Any
other end: stop.

    : "${new:?}" && rmdir "$new/var/tod/restoring"

Where `<new>` is to serve (below), say `tod check` on the new data directory between the mark's removal and the start, and
ahead of every word that opens the stores. Use the `tod` that the new unit starts, by the path that its own unit
configuration names (the good end, status 3, `class=receipt` and `class=operation` are played, the other ends are not):

    tod check "${new:?}/var/tod/data"

It prints nothing until it ends, and it keeps the root's lock for its whole time. Let it end: no time counts as hung. Read
at `7b9af6d35b9f` on a warm cache, the word took 4.2 ms over 3,007 rows, 10.8 ms over 10,007, 29 ms over 30,007 and 5.9 s
over 2,620,515 (1.0 GB), and 11.5 s on a copy written with direct output. Its memory grows with the rows of the record
store: the peak was 3.9 MB at 10,007 rows, 5.9 MB at 30,007 and 263 MB at 2,620,515, about 100 bytes for each row more. Each
figure is a reading of one host and no bound, by a `tod` that held no read across the stores and the sink.

An end by a signal, whatever the shell prints for it, is no verdict on the root: take it as any other end below. At every
end write the status and the whole line into the deployment's record. This command lays the mark again where an end below
asks for it, once the new unit is stopped:

    : "${new:?}" && mkdir "$new/var/tod/restoring"

Good end: status 0. Where it answers `File exists`, an entry stands at that name already and is the mark: leave it as it is.
At either of the two, make the entry durable, and read the end of this command too (neither of the two was played here):

    : "${new:?}" && xfs_io -r -c fsync "$new/var/tod"

Good end: status 0 with no line. Behind it the mark outlasts a restart of the host; ahead of it a restart can bring this
root back with no mark. Go on then with the act that sent you here. The mark bars no start that was under way ahead of it,
so whatever starts the new unit stays held off beside it. Any other end of either command, `No such file or directory` for a
lost `var/tod` among them: keep both units held off, record the path and the end, and take no further copy until whoever
owns the deployment has answered, since nothing shows that this root has a mark that lasts.

- **Good end:** status 0 with one line that opens with `check records=whole` and holds `serves=1`. The word changed no
  file. Status 0 says that the record store's trees are whole and that the reads below found no fault across the stores and
  the sink. It does not say that a start admits the root: the word passes a log with whole commits behind a frame that
  fails, which `tod status` and a start refuse. Go on with the senders' records below, and then with `tod status`.
- **Status 0 with `check records=whole pages=<n> frames=<n> rows=<n> indexes=14` and nothing behind it** (not played): this
  `tod` walked the record store whole and holds no read across the stores and the sink. Record the line, and that the
  reads below were not made. Go on with `tod status` below.
- **A line that ends with `class=operation` or `class=trace`:** the file of a compartment lacks the payload of a stored
  operation or of a trace entry. It names no id, and a further copy of the root ends so again (not played). Act as at any
  other end below, and write the line down. A copy taken under a running service is discarded by point 5.

  One case has another end for `<root>`: it served with that row ahead of this copy, and its health document, not
  `health.json`, read `healthy` ahead of the stop of point 1. The service no longer needs the row then, as behind a
  `tod cancel` that `alert kind=unheld` asked for: the stored operation stays, `tod status` passes it, and this word refuses
  the root from then on. A start still admits the root, and it serves. Write each task that was so cancelled, with its
  delivery's key, into the deployment's record. No word makes such a root whole: plan a new one at a quiet hour. Until it serves,
  step 6 of the first procedure stops at this line on each copy of `<root>` taken since the payload was lost, though that copy
  closed at status 0 of `tod status`: write so beside each. Now stop the new unit, lay the mark on `<new>` again,
  record that path as at any other end, and take "`<root>` serves on" of "Which root serves". Where the first reading of step
  1 or the new unit's lines show that a start ran on `<new>` meanwhile, both units stay stopped as at status 3.

  An only copy that ends at `class=trace` with `operations_unheld=0` lacks no operation's payload
  (`docs/decisions/653-the-word-check-reads-the-payloads-of-operations-and-trace-en.md`). Remove no byte of it, start
  nothing on it, and hand it over with the line. Whoever owns the deployment decides on a start on a second copy of it, laid
  in a root that no sender reaches and paused first where it is configured. Where the room holds no second copy, stop. A
  healthy start there does not show that the copy is whole.
- **Status 3:** another process held the lease, so a start may have run on this root, and the root may no longer be as laid.
  Stop the new unit by step 1, and lay the mark again. Record the path as a root that a start may have run on, with the time
  of this end, and not as a discarded copy: arrivals that such a start answered stand there alone, and a task of the copy can
  have run there. Keep the directory, and keep both units stopped, with whatever starts them held off. Hand the path to
  whoever owns the deployment. Only once they have accounted for what that root may have taken in and run, take this point
  again with another `<new>`.
- **`tod check: not judged: layout <n>`,** or a `tod` of the new unit that holds no such word, which answers at status 2
  with a line that opens with `usage: tod status`: this read is no gate for the root. Record the line, and that the word did
  not walk the record store: the read back above stands, and behind the line on the layout the comparison of each main file
  with its log too. Go on with `tod status` below.
- **Any other end:** stop the new unit by step 1, since a start that waited for the lease can have come up behind the word,
  and write down the first reading of that step (not played behind this word). It shows the unit at one instant, and does not
  show that no start ran. Then lay the mark again, and stop. The mark was away, so record the path as a root that a start may
  have run on, and not as a discarded copy, with that reading and the time of this end. Hand it over as at status 3, with
  both units stopped and whatever starts them held off.

  Two ends of the reads across the stores behind the walk come to this branch too (neither is played): a line of the word
  with `serves=0`, and a delivery that a sender records as acknowledged ahead of the copy and that this root lacks, as `<stop>` below has it.

  Where the line is `tod check: not judged: a rollback journal`, `tod status` on a root with no mark names the same fault by
  one of three texts, by the store that the journal stands beside: the record store, a compartment or the spool (read at
  `7913a4c131c1` on a scratch root, with a journal of mode 0600, and in no play):

      tod status: the stores did not open: stores: <data>: the record store's adapter refused the store: refuse a rollback journal beside the store file failed: other error, code 0
      tod status: the stores did not open: stores: <data>/blobs: the blob of no bytes does not read back: refused: the compartment's file: Unsupported { check: "refuse a rollback journal" }
      tod status: the stores did not open: spool: <data>/spool: find the spool file without a rollback journal failed with code 0

Step 6 of the first procedure says what the good end of this word tells. The word walks the record store alone. Behind the
walk it compares the stores and the sink of this root with each other: each stored event's payload, each stored cursor, the
payload of each operation and trace entry, and
each receipt of an operation confirmed to `private`. With `serves=0` on its line the root holds neither a spool
nor a sink: take that as any other end. `pending_unheld` on the line counts the pending events whose payload is not held, so
it is 0 at every good end.

The good end leaves two things open (not played). A sink of a later moment than the record store passes: `lines` above
`receipt` on the line is a sign of it, and so is `part` above 0, where the sink ends inside a further line. An operation that
was sent and not yet confirmed shows either as well, so neither is a stop. A `part` above 0 at the good end is no line: the
next start removes those bytes and publishes the operation whose line they began, where its row stands `Dispatched`, and
until then `tod status` leaves them in place. The publish follows only where the session's working place is empty, as a
session's unit leaves it: with files left in it 0 of 4 followed on one host, and 4 of 4 once it was moved aside. And the
word tells a payload that is absent and none whose bytes differ: a hash that stands is no proof that a read answers its
bytes.

**The senders' records** stand in `the-senders-records.md`. Take that page here with the record of each sender: behind the good end
above, and ahead of `tod status` below and of every start of the new unit but the one start of the pending layout steps. Set
its name first, and read one line, the data directory of `<new>`:

    checked="${new:?}/var/tod/data" && echo "$checked"

- `<checked>`: the path that this printed. `<second>`: `<root>`, the root that was copied. Keep each file outside all of `<new>` too.
- `<back>`: "Behind the senders' records", below. `tod status` on the new root comes there, and then "Which root serves".
- `<stop>`: "Any other end" in the list of `tod check` above. An `absent` line that a sender had marked 202 is that stop, unless `<root>`
  lacks the delivery too: the copy was made from it, and `"$data"` is its data directory.
- `<when>`: once the new unit has started healthy, and only where `<new>` serves by "Which root serves". Where `<root>` serves on, this
  comparison sends nothing, to neither root, and no class waits. Each sender goes on against `<root>` as on any day, and `<root>` drops
  a repeat of an id that it holds.
- *`spooled`, `open` and `unbound`* wait for the start of the new unit, but for a body that no start finishes ("The classes" there). Ask
  "Which root serves" ahead of that start.
- *`cursors=<n>`* goes by the builds of `<root>` and of each root that its data came from. *`not judged: layout <n>`* goes by step 6.

Point 5 holds whatever `tod check` reads.

Behind the senders' records or the record that they were not compared, whichever end of that page led there, and at
`not judged: layout <n>` with neither, say `tod status` on the new data directory, by the same `tod`, as step 6 does on a laid
root (not played behind `tod check`):

    env -u TOD_FRONT_FOR tod status "${new:?}/var/tod/data"

It compares each main file with its log as a start does, and opens the stores (`first_steps`,
`crates/tod/src/serve/setup.rs`). A run at status 0 uses the logs, so from then on the root is no longer as laid, and the read
back above tells nothing of it. A compartment's log of 4,096 frames or more that is not yet in its main file stays beside it,
so the `-wal` files of the directory `blobs` travel with their main files, and none of them is removed by hand. Write its
status and its lines into the deployment's record.

- **Good end:** status 0. Go on with "Which root serves".
- **The line of step 5 that names the pending layout steps:** the store loses nothing at this refusal, and the act is a
  start. Go on with "Which root serves". Where `<new>` serves, act as step 6 says at that line, with the names set for
  `<new>` as the start below has them: check 1 of step 5 to its good end first, then the one start. A bad end of that check
  is any other end here, and so is this line where step 6 counts it as one.
- **Any other end,** status 3 among them: act as at any other end of `tod check` above.

The name `<new>/var/tod/data` holds no time: where point 2, step 3 or point 3 asks for a new `at`, take step 1 on both
units. Record the path as discarded only where its mark stood throughout, by the deployment's record, and that record shows
no start on this root: leave the mark standing then, and take this point again with another `<new>`. Where the mark was away
at any time, or the record shows a start or does not say, a start can have run on this root: act as at status 3 of
`tod check` above.

**Which root serves.** The two roots hold one state at the copy. Where both serve, an unfinished task can run in both, and
each arrival, `tod pause`, `tod resume` and `tod cancel` behind the copy reaches one of them alone. Ahead of the start
read in the deployment's record which root serves, and what keeps the unit of the other off, at a boot too. No landed
line gives either: stop where the record does not say. What `<root>` takes in behind the copy is absent from `<new>`.
A receipt is `line-<n>`, the number of a report's line in `sink.jsonl`. That of a report which `<root>` writes behind the
copy's moment names nothing on `<new>`, until a later report there takes that number: from then on it names that other
report. That of a report whose whole line the copy holds names it on both roots, whenever the receipt was given.

- **`<new>` serves:** where the new unit is started, the unit of `<root>` stays stopped. Ahead of that start read in the
  deployment's record that the comparison with the senders above went on, or that it was not made (not played). The one start
  of the pending layout steps is the exception. The comparison comes behind that start and its stop, as step 6 says, and ahead
  of every further start of the new unit. Do not record it as not made to pass here: step 6 says at which end it is. No line
  of that start uses the `at` that "Set the names" prints for `<new>`. Write into the deployment's record that `<new>` serves
  from this start, with the start's time in UTC, and that the unit of `<root>` stays stopped.
- **`<root>` serves on:** the new unit stays stopped. The taking closes as point 3 says: write its record, and run its word
  on `<data>` ahead of the start of the unit of `<root>`. The comparison with the senders sends nothing on this road.

A start on `<new>` is step 7's, for the new unit, with the names set for `<new>`: it stands in the place of `<root>` in
the command of "Set the names". Where the two directories stand at 0755, as a mask can leave them without `-m`,
`tod status` reads status 0 on the copy and the process of a start ends at status 1 with this line, then with the same
line for `<new>/var/tod` (played on both builds; `make_owned_dir`, `crates/tod/src/stores.rs`; `unmade`,
`crates/tod/src/serve/setup.rs`):

    tod serve: root: <new>/var: a directory, mode 0755, user <uid>: permission denied

The cure is `chmod 0700` on the directory that the line names, and then the start again. The refused start writes no
`health.json` (`docs/decisions/304-a-start-refuses-four-states-of-a-root-and-the-set-up-s-syncs.md`), so step 7's read of
it ends at status 1 with `No such file or directory` (second play). Read the line in the journal then, by "The lines of
this start" of step 7.

## 5. A copy that is discarded

A copy taken under a running service is discarded, whatever `tod status` or `tod check` reads on it, and so is one that
points 2 to 4 or point 6 discard. Lay it nowhere, start it nowhere, and record its path as discarded. In a new root its
mark stays. An only copy that ends at `class=trace` is kept, as point 4 has it.

`tod check` is no guard against such a copy. Of 114 copies taken under a running service it refused 7 by its reads across
the stores and 14 by its walk, and of 32 taken by `cp -a` none (one host, not played here). It does not tell a record
store that lost its last few commits alone. Its class `payload` tells a root on which a task would stand for good on an
event with no held payload. A root that it refuses still starts and takes posts, so read it ahead of each start of a laid
root, as step 6 and point 4 have it.

Where such a copy was started all the same, stop its unit by step 1. Record its path as a root that a start ran on and not
as a discarded copy, and hand it over as at status 3 of point 4: arrivals that it answered stand there alone. Where one
task is claimed and refused at each start, take the delivery's key first (point 10 of
`a-first-configured-start-on-a-fresh-root.md`), or write down that it is not known. `tod cancel` then ends that task, with
the service stopped and ahead of any mark on the root. In an outside play it was said at the operator's endpoint, and the
claims ended inside one second. The operation stays stored as dispatched, and the cancel tells nothing of what else the copy
lacks.

A set of clones by reference of a running root is such a copy, whatever its service is configured for. The word of
`c68eefe9b67e` refused 139 of 363 such sets of a root whose service was configured for the agent, and 0 of 32 taken under
a service with no configuration, at a slower take-in. Each count is of its own setting ("What was measured").

The stop ahead of the copy is the one guard of the copy, its flush and its read back. The lease of the command keeps the
service and a word of `tod` off while `cp` runs, and no other program (step 3).

The builds' own open is no check of a copy taken under a running service. A main file whose pages are of several moments
was served by each build measured on one, and `tod status` and the health file read `healthy` on it. The service's open
reads the pages that a statement touches, and the comparison ahead of it those that a log leads to (`validate` and
`read_pair`, `crates/tod-store-sqlite/src/lib.rs`): neither reads the whole file. Neither the length of the copy's read
nor the size of the store bounds what they miss. A refusal seen on one try is no evidence for the next.

## 6. The whole directory of one copy

Where a line holds `are not of one life` and the first procedure leads to step 6, the act is the whole directory of one
copy: step 6 as it stands, behind the stop of point 3. No file of a store is moved or removed by hand. No file of a copy
is laid into a data directory that stands. Status 0 of `tod status` behind a put-back says nothing of the blob store where
single files were laid, and no word tells there that the last commit stands. None tells a changed byte inside a stored row
that no index holds, a log laid under the header of an earlier filling, or an index whose header counts frames of the last
filling as copied. Zeros over the first block of a log of one frame open with that commit gone and no line. A file of
another root's compartment that is left in `blobs` is read by each later start and word, and none repairs it (not played).

A copy is written to a name that is absent. Before the copy in point 2 or 4, check the destination's parent directory
for the name itself: `test ! -e` also passes for a dangling symbolic link. If the name exists, leave it alone and take
a new `at` (point 2) or another `<new>` (point 4). If you cannot establish that the name is absent, stop.
A second pass onto an earlier copy is
no copy unless the tool removes what the source lacks, and these lines give no command for such a tool. Removal alone does
not show such a pass whole, since a tool can pass over a file that changed: it owes the stop of point 1 and the read back
of point 3, as every copy does. `cp`, `tar` and `rsync -a` remove no file of the directory that they write into: record
what a second pass of theirs left as discarded (point 5; "What was measured"). For a copy beside `<data>` the next
act is a new `at`, written down, and points 1 to 3 again: the pass left no copy and changed nothing in `<data>`.

## Cleanup

A copy named `<data>-aside-<time>`, a discarded one too, is kept and removed by the rule and the command of "Cleanup
after recovery" of the first procedure. These lines give no other removal, so a copy in a new root is kept, and a
discarded one there keeps its mark. Each kept copy can take room later (point 2).

## What was measured

*Played:* a play of 27 December 2026 by release builds of `42252c27a131` (form level 2) and `65c0137e8a28` (level 3) on
scratch roots of one host (aarch64, XFS, `cp` 8.32, `diff` 3.8), with no unit and no feed. The rows that the text marks
so are of this play, and so are the command that names a new root, the making of its two directories by one `mkdir`, the
copy's command there and both read backs, with no guard on a name. *Run in the review of these lines,* on 27 December 2026
on scratch directories of one host (aarch64, XFS), using the commands recorded in `dc315488ed94`: the command that makes
a new root with its mark and the one that takes the mark away, each at status 0. Over a `var` that stands or is a link
the first ended at status 1 and made nothing. No
start and no word ran there.

*The second play:* on 27 December 2026 a session that built neither this page nor the page of the raise played both at
`dc315488ed94`, by release builds of that commit (form level 3) and of `42252c27a131` (level 2). Each act was a script
that holds the page's command. 18 plays, 397 acts: 353 ended at the good end, 39 at another end that the page names, 4 at
neither, and 1 stayed unrun at a password prompt. No quoted line differed from what a binary printed. The setting: one
host (aarch64, one XFS volume with `reflink=1`, systemd 252, `cp` 8.32, `diff` 3.8, `fuser` of PSmisc 23.4), units of the
user's manager with `Type=exec`, the stress stage's synthetic feed, and roots of 1 to 3 MB. 261 of the acts are this
page's: 233 good, 23 at another named end, 4 at neither, 1 unrun. The text marks what it took from this play as "second
play". A row is one run where it gives no count:

- **The copy beside `<data>` (points 1 to 3): 106 acts, 105 good, 1 unrun.** Five copies on two roots: four of a drained
  root of 800 to 1,400 keys, one of a root stopped under 200 posts a second, with 487 pending and 5 unread. Each `cp`
  ended at status 0 with the path, each `syncfs` gave the prompt back with no line, and each read back ended at status 0
  with no line. The unrun act is the read of the holders with root's rights. Without them it ended at status 1 with no
  line, 10 times of 10, and the session went on.
- **The word that closes the taking (point 3): 15 acts, all good,** in two runs. The manager reported the executable's
  path, `tod status` by that path ended at status 0, and the start read healthy twice. In a separate probe on a stopped
  unit the manager reported an edited drop-in's program before reload.
- **The start on a new root (point 4): 101 acts, 91 good, 10 at another named end.** Behind the modes of point 4 the start
  read healthy twice, and 1,600 of 1,600 keys were handled once there. With `var` and `var/tod` at 0755, once by the new
  build and once by the earlier one, `tod status` on the copy ended at status 0. The start was refused with the line of
  point 4 for `<new>/var`, behind `chmod 0700` with the same line for `<new>/var/tod`, and read healthy twice behind the
  second `chmod`. Step 7's read of `health.json` behind these four refusals gave the 4 acts at neither end.
- **The mark of a new root (point 4): 13 acts, 6 good, 7 at another named end.** Under the mark, ahead of the copy and
  behind its read back, `tod status` ended at status 1 with `tod status: the stores did not open`, and the start's line was
  `tod serve: stores: <new>/var/tod/restoring: the mark of a root under restore`. The read back run again behind them
  ended at status 0 with no line. `rmdir` behind the flush and the read back ended at status 0.
- **The new unit and its volume (point 4): 15 acts, all good.** Step 1 on three units that were never started, and
  `xfs_info` ahead of the copy.
- **Two refusals: 6 acts, each at the named end.** `mkdir` over a `var` that stood ended at status 1 and made nothing, 2
  acts. Both read backs with a name unset ended at status 1 with `<name>: parameter null or not set`, 4 acts, and no
  `diff` was started.
- **The removal of a copy aside (Cleanup): 1 act, good.** The operand of `flock` and of `rm` was the recorded path, typed
  out.

*The third play:* ten of this page's command lines, played twice at `1333f162246f` on one host with XFS, in
a unit of the user's manager with no root's rights. Each play is one run, and no figure is a bound:

- **The ten ended as stated, 10 of 10.** "Set the names"; the read of the holders of point 1; the copy of point 2; the
  read back and the word of point 3, whose `"$data"` held no guard then; and of point 4 the name of `new`, the `mkdir`
  line, the copy, the read back and the `rmdir` of the mark. The read back run again behind the first word ended at
  status 1 on `spool/spool.db-shm`.
- **Left unplayed:** the flush session on `$new/var/tod`, where `sync -f` ran in its place; the unit of the new root, its
  step 1 and its start; "Which root serves"; points 5 and 6; a root with a holder; a read back at status 1 ahead of any
  word; root's rights; a root of a size where the read back takes seconds.

*The fourth play:* on 29 December 2026 a session that built none of this page played it at `825e129b635f`, by the default
release build, which starts no session. One host (XFS, `reflink=1`), two units of the user's manager, roots up to 10 MB,
no root's rights, one run a row. 217 acts: 195 at the good end, 16 at a named end, 5 with no end stated, 1 unrun.

- **The ten command lines:** 10 of 10 as stated.
- **The copy:** each of 8 by the page's command held `spool/spool.lock`, 11 of 11 names equal behind a clean stop and 15
  of 15 behind a kill. Beside the running unit it ended at status 1 with nothing made.
- **A second pass of `cp -a`** onto a killed root's copy, behind the root's word, left four files. The word refused that
  copy by the line that holds `are not of one life (tail)`.
- **A refusal by `are not of one life`** at a word and at a start, with the laying behind it: once.

*The fifth play:* on 30 December 2026 at `3c2d01023`, one run a row on one host, by the release build, on the stopped
root of a service with no configuration that had taken five deliveries. `tod check` ended at status 0 with `serves=1`,
with no record and with a record of four done lines. A record of four lines ended it at status 1, with one line each of
`unbound`, `absent` and `other`. Beside a running service it ended at status 3. The two `jq` lines on a record, the
lines on `absent` and on the marks each ended as stated. Three bad records ended at status 2 with `form`, `no line` and
`a read failed: entity not found`. *Later that day* at `6841b20aeba6`, once each on made roots configured for the agent: the probe
by that build and by one ahead of the member `project`, which print one line at `tod version`; a copy whose sink lacks its last
line, at status 0 of `tod status` and at `class=receipt`; and a root at `class=operation` that a start admitted, with its report.
An outside operator played that copy, that root and the reading of `cursors=` too, at `32798ce13`, once each, in units. The two `jq`
lines, the lines on `absent` and on the marks, the probe and that reading stand in `the-senders-records.md` now. Outside readers walked that
part from this page on 31 December 2026, as written, on roots of no project, of two and of eight, once in units and twice without. *On that day*
at `0bb44927d`, once on one host by the release build: a copy of a `<data>` that was a made mount in a namespace of its own, with the
read back and `tod check` at status 0. No laying of such a copy was played.

*Measured:* outside measurements of 27 December 2026 on one host and XFS, each at the commit that it names. Their starts
ran the service's library entry by a test program of their own.

- **A copy under a running service (points 1 and 5).** The first procedure's row "A copy with no lease", at
  `7ca134c7b9d6`. Measured at `c48f2880e4eb` and `7ca134c7b9d6`, two runs, each set alone on the host: of 32 copies, the
  main file read over 6 s on a log of the first filling, 31 read status 0 and started healthy. 28 of them were broken:
  the events' scan was refused as corrupt, or events of another moment were read. With two sets side by side, the
  service slower, 8 of 8 were refused. Measured at `8257a110fe50`, the spool copied first: of 66 copies of a 19 MB
  record store 11 read status 0, started healthy and failed the integrity check, at reads of 1.6 s as at 20 s. Of 6 of a
  99 MB store whose record table's last interior page held 440 of about 450 cells, 3 did; at 288 cells, 0 of 19.
- **Single files (point 6).** Measured on the production lines of issue 528's change laid on `7ff3483cc338`: a refused
  record log moved aside left, in 3 of 4 rows, a start refused with
  `the acknowledged position <n> stands above the stored cursor <m>`, with 60 to 120 events absent. Measured at
  `7ba22e8b544f`, two runs: a whole blob file of an earlier moment beside later records read status 0 and started
  healthy with 40 of 960 named blobs absent and no line. The first procedure's row "Five failed layings", at
  `7ca134c7b9d6`.

*Measured on 28 December 2026:* outside measurements on one host (aarch64, XFS with reflink) with no unit, each at the
commit that it names. A test program of the measurement ran the service's library entry, but where a row names another
program. One run a row, and no figure is a bound:

- **Copies without the lease under a running service (point 2).** The torn copies here are of tools run with no lock on
  `<data>`, so without the lease. At `1336a6f62aa1`, 8 of 68 copies by `rsync -a` read status 0 and started with 30 or
  244 events left pending for good, their payload in no blob file of the copy, and 0 of 184 by `cp` and `tar` did. `rsync`
  reads `blobs/` ahead of `records/` and `spool/`. At `c68eefe9b67e`, of 388 copies by `cp -a`, `rsync -a` and `tar` that
  the word passed, 46 held a confirmed operation whose line the copied sink lacks, since each reads `sink.jsonl` ahead of
  the stores.
- **The command of point 2.** At `a61af22a016d`, on a build with the feature `agent`, each root once. On a root with a
  running service it ended at status 1 on the lease, opened 0 files of the data directory and made no directory. On a
  stopped copy of a root whose service was configured for the agent and was killed, it carried all 19 names with equal
  types, sizes and sums, an empty log and `spool.lock` among them. Unread: the command while a service starts or stops
  under it, and a volume that does not honour the lease on `<data>`.
- **What a copy cost the posts of a service (point 2).** At `a61af22a016d`, three rows. A scratch program called the
  service's library entry with a made client, on an engine that calls `fdatasync` at a main file's sync and at a log's; it
  is not the shipped binary. One XFS volume; a root of 352,340 events under 64 posts a second of 512 bytes; the kernel's
  write-back at an expiry of 30 s; a file of 350,842,880 bytes, whole in the page cache, copied with no reflink to the
  service's volume outside its root. Every post was answered 202.
  - A copy left unflushed 9 s ahead of a start: from about 35 to 37 s behind the copy 66 posts took over 100 ms, the
    longest 396.4 ms.
  - A copy alone beside the service: from 34.1 to 35.7 s behind the copy, when the kernel flushed it, 61 posts took over
    100 ms, the longest 461.4 ms. No post took over 11 ms in the 34 s between.
  - A copy with a sync on it: inside the sync of 1,691 ms, 27 posts took over 100 ms, the longest 1,277.3 ms.
  - Unread: another size; a copy under a lowered I/O class or to a second file system; which sync of the service waits.
    The rows do not say how many posts each window held or how the client paced them.
- **Clones by reference of a running root (points 1 and 5).** At `c68eefe9b67e`, on a root whose service was configured
  for the agent, the word refused 139 of 363 sets by the line of point 1 that names the acknowledged position. The spool
  stood 1 to 6 positions ahead, and 9 in one set, and the word had changed eight or nine files of the three stores ahead
  of the line. At `1336a6f62aa1`, on two copies by `rsync -a`, the word had played the three logs into their main files
  ahead of that line. Of 32 sets taken by `cp -a --reflink=auto` under a service of `1336a6f62aa1` with no configuration,
  at a slower take-in, the word of `c68eefe9b67e` refused 0.
- **A second pass onto an earlier copy (point 6).** 38 roots, each once, with the word and the starts of `1336a6f62aa1`;
  the service under the first pass was of that commit on 21 roots and of `113fb88ee126` on 17. A second pass of `cp`,
  `tar` or `rsync -a` left the earlier copy's log and index beside the final main file, and the word and the start refused
  36 of 36. `rsync -a --delete` left 2 of 2 whole; the row names no comparison of bytes.

**Not played:** each end of `tod check` that no row above names, with the first reading of step 1 and the `tod status`
of point 4 behind it; the two commands that lay a mark again and make it durable; the rule of a host restart at the mark
of a new root; the lines of "The state" and of points 1 to 6 that changed behind `dc315488ed94` and that no row above
names, none of them one of the ten command lines; a read of the holders with root's rights, and a unit of the system's
manager; a host restart, a second host, a second volume or one without `reflink=1`; a refusal at the word of point 3 by
any line but `are not of one life`, and the acts behind it, the refusals of point 1 with `stands past the last position`
and `stands above the stored cursor` among them; `rsync -a`, `tar` and a copy without the lease (measured above); a
pause, resume or cancel at status 0; the read of a sender's first sending and of a clock's error; a bad end of the flush
or of the room check; a root without `spool.lock`; the time of a read back on a fed root; a root configured for the
agent, but for the plays that name one; both roots serving; a dangling symbolic link at the copy's name; the room that a kept copy by reference takes
later.
