# A whole copy of the data directory is taken with the service stopped
Area: Service

The first start of a build at form level 3 raises a standing record store from level 2, and no binary lowers a level
(`528-the-spend-record-rises-to-form-level-3-for-a-hold-s-call.md`, *the entry*). A copy taken ahead of that start is
the one way back to an earlier build. This entry decides the rules of the runbook's page on that start,
`docs/runbook/a-first-start-that-raises-the-record-store.md`, and of its page on a copy,
`docs/runbook/a-copy-of-the-data-directory.md`. A point is a point of the page named. *Played* and *measured* are the
rows of 27 December 2026 that the two pages give, with their setting under "What was measured". A session that built
neither page played both at `dc315488ed94`: 18 plays, 397 acts, 353 at their good end, 39 at another end that the page
names, 4 at neither and 1 unrun at a password prompt. The lines of the pages that changed behind that play are commands
that it ran, ends that it read, or sentences that send an operator to a stop or to a record, and they were not played
again.

## The rules of a copy

- **The service is stopped first, and the copy is taken ahead of every word of `tod` (point 1).** No other way to take
  one is written. Played: the first word at status 0 changed files of the data directory. Measured at `c48f2880e4eb` and
  `7ca134c7b9d6`: behind each of 32 refusals by the line on the stored cursor, on logs with one byte changed, the
  spool's log was empty. The rows of a copy under a running service are at point 5.
- **The copy is read back by `diff` ahead of any word, and the deployment's record holds the ends (point 3).** Status 0
  says that `diff` read the same names and bytes in both. It says nothing of a mode, of an owner or of whether the
  directory was sound. Played: behind the first word the same command ended at status 1 on a copy that had read status 0.
  So from that word on the record alone tells what was read. The ends of the taking close with the next `tod status` on
  the data directory, whose status judges no copy. The record also lists the operator words said since the copy, which
  step 6 of the first procedure needs. The copy is kept as it was read, with no word and no start on it. No landed line
  gives a command that tells a change of the copy behind its read back, so the operator writes down what wrote to it, and
  such a copy is not laid. Ahead of step 6 the operator stops where the record does not show, for the whole time since the
  read back ended at status 0, that nothing wrote to the kept copy and that nothing was removed from it, and the record's
  line on this is the operator's knowledge of who wrote to the copy and no judgment of the copy.
- **In a new root `var` and `var/tod` are made at mode 0700 as the service's user, and the mark of a root under restore
  stands there for the whole of the copy (point 4).** The mark is laid ahead of the copy, since the copy lands at the name
  that a start opens. It is taken away only once the flush and the read back have reached their good ends. One of the two
  roots serves: where the new root's unit is started, the unit of the old root stays stopped, and where the old root serves
  on, its taking closes as point 3 says. The new root
  and each directory above it stay the deployment's duty
  (`216-the-layout-under-var-tod-and-a-set-up-that-one-rename-comple.md`). The rule on modes words for an operator
  what `304-a-start-refuses-four-states-of-a-root-and-the-set-up-s-syncs.md` asks of a deployment: "The deployment starts
  the service on a root whose `var` and `var/tod` do not stand or stand at mode 0700". Played on both builds: at 0755
  `tod status` ended at status 0 and a start ended at status 1 with
  `tod serve: root: <new>/var: a directory, mode 0755, user <uid>: permission denied`, the line whose form
  `367-a-refused-start-and-a-loop-s-fault-print-one-line-that-names.md` gave.
- **A copy taken under a running service is discarded, whatever `tod status` reads on it (point 5).** Measured at
  `c48f2880e4eb` and `7ca134c7b9d6`, each set alone on the host: of 32 such copies, the main file read over 6 s on a log
  of the first filling, 31 read status 0 and started healthy, and 28 of them were broken. The page's row "A copy under a
  running service" gives the rest, with the settings at which such copies were refused.
- **For a refused comparison that leads to a laying, the act is the whole directory of one copy (point 6).** No file of a
  store is moved or removed by hand, and no file of a copy is laid into a data directory that stands. Measured on the
  production lines of issue 528's change laid on `7ff3483cc338`: a refused record log moved aside left a refused start in
  3 of 4 rows, with 60 to 120 events absent. Measured at `7ba22e8b544f`: a whole blob file of an earlier moment beside
  later records read status 0 and started healthy with 40 of 960 named blobs absent and no line. So status 0 behind a
  put-back says nothing of the blob store where single files were laid. The first procedure's row "Five failed layings"
  stands beside these.

## Three rules of the raise beyond the entry

- **An operator whose store can hold a hold stops ahead of the raise (point 1).** The entry has an operator drain a
  scope's holds on the earlier build, and no command of `tod` settles a hold or reads one. A store that only the service
  of `tod serve` wrote holds none (`FixedPeer`, `crates/tod/src/serve/peer.rs`). For any other store the operator reads
  the deployment's record, and stops where a provider was wired or the record does not say.
- **What the way back needs is read ahead of the raise (points 2 and 4).** The copy is the one way back, and step 6 of the
  first procedure lays it only with the earlier build, a `sqlite3` that reads the store, the room, and a record store that
  passes its integrity check. Each read is one of that procedure, or the build's own `tod version`. A bad end stops the
  operator while the store still stands at level 2. A good end judges no copy.
- **From the first start of the new build on, the root is treated as raised, whatever the start answered (point 5).** By
  the entry a start that is refused behind the record store's open has raised the store. Played: a start refused at the
  listener left form level 3. A refusal need not tell whether the raise ran. The new build's `tod status` tells it by
  `form_level` where it prints its `store` line: at status 0, and it can at status 1 too (`status`,
  `crates/tod/src/operator.rs`).

## The sentence that this entry ends

`docs/runbook/a-start-refused-by-the-word-rows.md`, step 6: "These lines take no such copy and name no place for one."
The page of a copy now says how one is taken, read back, kept and discarded, beside the data directory on its volume. No
line names another place: its home is the decision entry of the ticket that deploys. On a volume that shares blocks the
copy can hold the very blocks of the data directory, so a fault in such a block is in both.

## The limit

The builds' own open is no check of a copy taken under a running service. The open reads the pages that a statement
touches, and the comparison ahead of it those that a log leads to (`validate` and `read_pair`,
`crates/tod-store-sqlite/src/lib.rs`). Neither reads the whole file, and neither the length of the copy's read nor the
size of the store bounds what they miss. The stop ahead of the copy is the one guard of the copy, its flush and its read
back. The lease of the copy's command keeps the service and a word of `tod` off while `cp` runs, and no other program.
