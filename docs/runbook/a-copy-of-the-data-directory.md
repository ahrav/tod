# A copy of the data directory

## The state

A whole copy of `<data>` is to be taken. For the deployment's own copy, which step 6 asks for, and for the copy ahead of
a start that raises the record store (`a-first-start-that-raises-the-record-store.md`), take points 1 to 3. For the data
directory of a new root, take point 4, which says when to take the first three. Points 5 and 6 are rules for every copy.

`README.md` says how to read `<root>`, `<data>`, `<unit>`, *status*, *the read of the holders* and *stop*. *The first
procedure* is `a-start-refused-by-the-word-rows.md`, and *step N* a step of it.

## Set the names

    data=$(realpath -e "<root>/var/tod/data") && at=$(date -u +%Y%m%dT%H%M%SZ) && test -d "$data/records" && echo "$data $at"

Good end: status 0 with one line, the path and the time. Write both down. "Set the names" of the first procedure says
what to do at any other end, in a new shell and where the host restarted.

## 1. Stop the unit, then copy, ahead of every word

Read what needs no stop while the unit still runs: the release by `uname -r`, `xfs_info` on the mount point of `<data>`,
and the room, as step 3 reads them. A bad end there leaves the unit as it runs, and no copy is taken. Read all three
again behind the stop, since the root and the room can change.

Take step 1 to its good end. Then read the holders with root's rights and end each other program that the read names, by
the good end and the mount-point rules of step 6, act 1:

    fuser -v "${data%/*}" "${data:?}" "$data"/* "$data"/*/*

Keep the unit and every other program off the root until the read back of point 3 has ended, and say no word of `tod` on
it before then. These lines give no other way to take a copy:

- The first word at status 0 changes files of `<data>` (played; the row "`tod status` on a stopped root" of the first
  procedure names them).
- Behind a refusal that ends with `the stored cursor <n> stands past the last position <m>` (`registered_in`,
  `crates/tod/src/serve/wire.rs`) the spool's log was empty, in each of 32 refusals on logs with one byte changed
  (measured at `c48f2880e4eb` and `7ca134c7b9d6`). A copy taken then holds less than one taken ahead of the first word.

## 2. The copy

Take the flush session, the room check, the command and its ends from step 3, as they stand there:

    test ! -e "$data-aside-${at:?}" && test -d "$data" && flock -n "$data" cp -a --reflink=auto "$data" "$data-aside-$at" && echo "$data-aside-$at"

Finish the flush ahead of point 3. Where the flush ended in an error, was cut or was not read, record the copy as
discarded (point 5) and stop, as step 3 says: no later flush, read back or start makes up for it. A later try is a new
copy with a new `at`.

The copy stands beside `<data>` on the same volume, so a loss of that volume takes both. A deployment can name another
place, whose home is the decision entry of the ticket that deploys. On a volume that shares blocks (step 3) the copy can
hold the very blocks of `<data>`:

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
- **Status 1,** with a line `Only in ...` or `Files ... differ`: record the copy as discarded (point 5), set a new `at`,
  write it down, and take points 1 and 2 again.
- **Any other end,** or a word or a start that ran between the copy and this command: stop, and keep the copy. Behind
  the first word this command tells nothing of it: it then ended at status 1 on a copy that had read status 0 (played).

Write into the deployment's record, for step 6: the two ends of point 1, the status and the path of the copy, the end of
its flush, and the end of this command with its time. For as long as the copy is kept, write down there each `tod pause`,
`tod resume` and `tod cancel` said since the copy, one that the running service took too, with its time, its end and the
task id of a cancel. Where none was said, write that down: step 6 needs the cancels and whether the store was paused.

Keep the copy as it was read. Say no word of `tod` on it and start nothing on it, since a word can rewrite its files
(step 3). Write down anything else that wrote to it: from then on it is not the copy that step 6 asks for. No landed line
gives a command that tells a file changed, added or lost behind this read back, and step 6 reads four names alone.

**Ahead of step 6 of the first procedure, stop** where the deployment's record does not show, for the whole time since
the read back ended at status 0, that nothing wrote to the kept copy and that nothing was removed from it. No landed line
gives a command that tells it: read the deployment's record of the copy instead, and write that line there for as long as
the copy is kept. A start behind a copy that lacks files can read healthy: measured at `7ba22e8b544f`, two runs, a whole
blob file of an earlier moment beside later records started healthy with 40 of 960 named blobs absent and no line.

The ends of the taking close with the next `tod status` on `<data>`. Ahead of a raise that is point 4 of the page of the
raise: go there. Otherwise it is:

    env -u TOD_FRONT_FOR tod status "$data"

- **Status 0:** write it down, and start the unit by step 7. The procedure ends there. This status judges no copy, and
  check 1 of step 5 alone looks for a damaged page.
- **Any other end:** write it down, and read the line by "The line of a refusal" of step 5. A line that holds
  `are not of one life` takes the first procedure from its start. In these three cases begin here again at point 1, with
  a new `at` and a record of its own, ahead of a further word:
  - behind the first procedure;
  - behind the end of a holder that may have written;
  - behind the one start that the row of the pending layout steps asks for, once its stop has reached its good end. Where
    that line prints again behind the new copy, stop.

  Behind the end of any other holder run the word again: its last end counts. At every other line stop.

The copy is the one that step 6 asks for only where its own record holds the good ends of points 1 to 3 and, as the last
end of this word, status 0.

From that word on "no read of a copy tells one that stopped ahead of its logs" (step 6), and the record alone does.

## 4. A copy into a new root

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

No landed line gives the unit that starts there, *the new unit*: read instead that
`systemctl show -p WorkingDirectory <the new unit>` prints `<new>` behind `WorkingDirectory=`. Take step 1 on the new
unit to its good end, and hold off whatever starts it until step 7 does. Then take point 1 on `<root>` and its own unit.

Then, as the user that the service runs as:

    : "${new:?}" && mkdir -m 0700 "$new/var" && mkdir -m 0700 "$new/var/tod" && mkdir "$new/var/tod/restoring"

Good end: status 0. Any other end: stop. The last directory is the mark of step 6, act 1: while it stands, a start and
`tod status` on this root are refused. It bars no start that was under way ahead of it, and a restart of the host ahead of
the good end of the flush can lose it. Where the host restarted ahead of step 7, take step 1 on both units, lay the mark
again where it is gone, record the path as discarded, and take this point again with another `<new>`.

Then take point 2 on `"$new/var/tod"`. Open the flush session by
`: "${new:?}" && xfs_io -r "$new/var/tod"`, with `new` set in that terminal first. For the room, compare
`df -h "$new/var/tod"` with `du -sh "$data"`. The command, with the ends of step 3, is:

    test ! -e "${new:?}/var/tod/data" && test -d "$data" && flock -n "$data" cp -a --reflink=auto "$data" "$new/var/tod/data" && echo "$new/var/tod/data"

Finish the flush. Then read back, with the three ends of point 3, and write the end down:

    diff -rq --no-dereference "${data:?}" "${new:?}/var/tod/data"

Behind the good end of the flush and status 0 here, and at no other end, take the mark away. Good end: status 0. Any
other end: stop.

    : "${new:?}" && rmdir "$new/var/tod/restoring"

This name holds no time: where point 2, step 3 or point 3 asks for a new `at`, record the path as discarded, leave its
mark standing, and take this point again with another `<new>`.

**Which root serves.** The two roots hold one state at the copy. Where both serve, an unfinished task can run in both, and
each arrival, `tod pause`, `tod resume` and `tod cancel` behind the copy reaches one of them alone. Ahead of the start
read in the deployment's record which root serves, and what keeps the unit of the other off, at a boot too. No landed
line gives either: stop where the record does not say. What `<root>` takes in behind the copy is absent from `<new>`.

A start there is step 7's, for the new unit, with the names set for `<new>`: it stands in the place of `<root>` in the
command of "Set the names". Where the two directories stand at 0755, as a mask can leave them without `-m`, `tod status`
reads status 0 on the copy and a start ends at status 1 with this line, then with the same line for `<new>/var/tod`
(played on both builds; `make_owned_dir`, `crates/tod/src/stores.rs`; `unmade`, `crates/tod/src/serve/setup.rs`):

    tod serve: root: <new>/var: a directory, mode 0755, user <uid>: permission denied

The cure is `chmod 0700` on the directory that the line names. Such a start writes no health file
(`docs/decisions/304-a-start-refuses-four-states-of-a-root-and-the-set-up-s-syncs.md`), so read its line in the journal.

## 5. A copy that is discarded

A copy taken under a running service is discarded, whatever `tod status` reads on it, and so is one that points 2 to 4
discard. Lay it nowhere, start it nowhere, and record its path as discarded. In a new root its mark stays.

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
is laid into a data directory that stands. Status 0 behind a put-back says nothing of the blob store where single files
were laid.

## Cleanup

A copy named `<data>-aside-<time>`, a discarded one too, is kept and removed by the rule and the command of "Cleanup
after recovery" of the first procedure. These lines give no other removal, so a copy in a new root is kept, and a
discarded one there keeps its mark. Each kept copy can take room later (point 2).

## What was measured

*Played:* a play of 27 December 2026 by release builds of `42252c27a131` (form level 2) and `65c0137e8a28` (level 3) on
scratch roots of one host (aarch64, XFS, `cp` 8.32, `diff` 3.8), with no unit and no feed. The rows that the text marks
so are of this play, and so are the command that names a new root, the making of its two directories by one `mkdir`, the
copy's command there and both read backs, with no guard on a name. *Run in the review of these lines,* on 27 December 2026
on scratch directories of one host (aarch64, XFS): the command that makes a new root with its mark and the one that takes
the mark away, each at status 0. Over a `var` that stands or is a link the first ended at status 1 and made nothing. No
start and no word ran there.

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

**Not played:** this page under a unit; a fed root, and the time of its read back; a start that served; the flush session;
the room check; a served root beside a kept copy by reference, and the room it takes; a removal; a refusal at the word of
point 3, and the acts behind it; a start or a word that the mark of a new root refuses; step 6's two `sqlite3` reads, its
pause, resume and cancels; a read of the holders with root's rights.
