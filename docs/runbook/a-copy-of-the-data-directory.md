# A copy of the data directory

## The state

A whole copy of `<data>` is to be taken. For the deployment's own copy, which step 6 asks for, and for the copy ahead of
a start that raises the record store (`a-first-start-that-raises-the-record-store.md`), take points 1 to 3. For the data
directory of a new root, take point 1 and then point 4. Points 5 and 6 are rules for every copy.

`README.md` says how to read `<root>`, `<data>`, `<unit>`, *status*, *the read of the holders* and *stop*. *The first
procedure* is `a-start-refused-by-the-word-rows.md`, and *step N* a step of it.

## Set the names

    data=$(realpath -e "<root>/var/tod/data") && at=$(date -u +%Y%m%dT%H%M%SZ) && test -d "$data/records" && echo "$data $at"

Good end: status 0 with one line, the path and the time. Write both down. "Set the names" of the first procedure says
what to do at any other end, in a new shell and where the host restarted.

## 1. Stop the unit, then copy, ahead of every word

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

Finish the flush ahead of point 3. The copy stands beside `<data>` on the same volume, so a loss of that volume takes
both. A deployment can name another place, whose home is the decision entry of the ticket that deploys.

## 3. The read back and the record

With the unit still stopped, and ahead of any word:

    diff -rq --no-dereference "$data" "$data-aside-$at"

- **Good end:** status 0 with no line. `diff` read the same names and bytes in both. It reads no mode and no owner, and
  it does not say that the directory was sound.
- **Status 1,** with a line `Only in ...` or `Files ... differ`: record the copy as discarded (point 5), set a new `at`,
  write it down, and take points 1 and 2 again.
- **Any other end,** or a word or a start that ran between the copy and this command: stop, and keep the copy. Behind
  the first word this command tells nothing of it: it then ended at status 1 on a copy that had read status 0 (played).

Write into the deployment's record, for step 6: the two ends of point 1, the status and the path of the copy, the end of
its flush, and the end of this command with its time. The record ends with the next `tod status` on `<data>`. Ahead of a
raise that is point 4 of the page of the raise: go there. Otherwise it is:

    env -u TOD_FRONT_FOR tod status "$data"

- **Status 0:** write it down, and start the unit by step 7. The procedure ends there. This status judges no copy, and
  check 1 of step 5 alone looks for a damaged page.
- **Any other end:** write it down, and read the line by "The line of a refusal" of step 5. A line that holds
  `are not of one life` takes the first procedure from its start. Behind that procedure, and behind the end of a holder
  that may have written, begin here again at point 1 with a new `at`, ahead of a further word. Behind the end of any
  other holder run the word again: its last end counts. At every other line this is not the copy that step 6 asks for,
  since the root did not read sound.

From that word on "no read of a copy tells one that stopped ahead of its logs" (step 6), and the record alone does.

## 4. A copy into a new root

`<new>` is a directory that stands, holds no `var` and is on XFS, since a start refuses another file system (`on_xfs`,
`crates/tod/src/serve/setup.rs`). No landed line gives the unit that starts there, *the new unit*: read instead that
`systemctl show -p WorkingDirectory <the new unit>` prints `<new>` behind `WorkingDirectory=`. Take point 1 on `<root>`
and its own unit, and keep the new unit stopped too until the read back has ended.

    new=$(realpath -e "<new>") && test -d "$new" && echo "$new"

Good end: status 0 with the path. Any other end: the path is wrong; correct it and run the command again. Then, as the
user that the service runs as:

    : "${new:?}" && mkdir -m 0700 "$new/var" "$new/var/tod"

Good end: status 0. Any other end: stop. Then take point 2 on `"$new/var/tod"`. Open the flush session by
`: "${new:?}" && xfs_io -r "$new/var/tod"`, with `new` set in that terminal first. For the room, compare
`df -h "$new/var/tod"` with `du -sh "$data"`. The command, with the ends of step 3, is:

    test ! -e "${new:?}/var/tod/data" && test -d "$data" && flock -n "$data" cp -a --reflink=auto "$data" "$new/var/tod/data" && echo "$new/var/tod/data"

Finish the flush. Then read back, with the three ends of point 3, and write the end down:

    diff -rq --no-dereference "$data" "${new:?}/var/tod/data"

This name holds no time: where step 3 or point 3 asks for a new `at`, record the path as discarded, and take this point
again with another `<new>`.

A start there is step 7's, for the new unit, with the names set for `<new>`: it stands in the place of `<root>` in the
command of "Set the names". Where the two directories stand at 0755, as a mask can leave them without `-m`, `tod status`
reads status 0 on the copy and a start ends at status 1 with this line, then with the same line for `<new>/var/tod`
(played on both builds; `make_owned_dir`, `crates/tod/src/stores.rs`; `unmade`, `crates/tod/src/serve/setup.rs`):

    tod serve: root: <new>/var: a directory, mode 0755, user <uid>: permission denied

The cure is `chmod 0700` on the directory that the line names. Such a start writes no health file
(`docs/decisions/304-a-start-refuses-four-states-of-a-root-and-the-set-up-s-syncs.md`), so read its line in the journal.

Arrivals that `<root>` answers behind the copy are absent from `<new>`. No landed line says whether the unit of `<root>`
starts again: read the deployment's record.

## 5. A copy that is discarded

A copy taken under a running service is discarded, whatever `tod status` reads on it. Lay it nowhere, start it nowhere,
and record its path as discarded. The stop ahead of the copy is the one guard.

The builds' own open is no check of such a copy. A main file whose pages are of several moments was served by each build
measured on one, and `tod status` and the health file read `healthy` on it. The service's open reads the pages that a
statement touches, and the comparison ahead of it those that a log leads to (`validate` and `read_pair`,
`crates/tod-store-sqlite/src/lib.rs`): neither reads the whole file. Neither the length of the copy's read nor the size
of the store bounds what they miss. A refusal seen on one try is no evidence for the next.

## 6. The whole directory of one copy

Where a line holds `are not of one life` and the first procedure leads to step 6, the act is the whole directory of one
copy: step 6 as it stands. No file of a store is moved or removed by hand. No file of a copy is laid into a data
directory that stands. Status 0 behind a put-back says nothing of the blob store where single files were laid.

## Cleanup

A copy named `<data>-aside-<time>`, a discarded one too, is kept and removed by the rule and the command of "Cleanup
after recovery" of the first procedure. These lines give no other removal, so a copy in a new root is kept.

## What was measured

*Played:* a play of 27 December 2026 by release builds of `42252c27a131` (form level 2) and `65c0137e8a28` (level 3) on
scratch roots of one host (aarch64, XFS, `cp` 8.32, `diff` 3.8), with no unit and no feed. The rows that the text marks
so are of this play, and so are the two commands that name and make a new root, the copy's command there and its read
back. *Measured:* outside measurements of 27 December 2026 on one host and XFS, each at the commit that it names. Their
starts ran the service's library entry by a test program of their own.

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

**Not played:** this page under a unit; a fed root; a start that served; the flush session; the room check; a removal;
step 6's two `sqlite3` reads, its pause, resume and cancels; a read of the holders with root's rights.
