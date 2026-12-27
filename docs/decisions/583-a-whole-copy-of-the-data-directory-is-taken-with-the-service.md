# A whole copy of the data directory is taken with the service stopped
Area: Service

The first start of a build at form level 3 raises a standing record store from level 2, and no binary lowers a level
(`528-the-spend-record-rises-to-form-level-3-for-a-hold-s-call.md`, *the entry*). A copy taken ahead of that start is
the one way back to an earlier build. This entry decides the rules of the runbook's page on that start,
`docs/runbook/a-first-start-that-raises-the-record-store.md`, and of its page on a copy,
`docs/runbook/a-copy-of-the-data-directory.md`. A point is a point of the page named. *Played* and *measured* are the
rows of 27 December 2026 under "What was measured" of the two pages, which give each row's commit and setting.

## The rules of a copy

- **The service is stopped first, and the copy is taken ahead of every word of `tod` (point 1).** No other way to take
  one is written. Played: the first word at status 0 changed files of the data directory. Measured at `c48f2880e4eb` and
  `7ca134c7b9d6`: behind each of 32 refusals by the line on the stored cursor, on logs with one byte changed, the
  spool's log was empty. The rows of a copy under a running service are at point 5.
- **The copy is read back by `diff` ahead of any word, and the deployment's record holds the ends (point 3).** Status 0
  says that `diff` read the same names and bytes in both. It says nothing of a mode, of an owner or of whether the
  directory was sound. Played: behind the first word the same command ended at status 1 on a copy that had read status 0.
  So from that word on the record alone tells what was read.
- **In a new root `var` and `var/tod` are made at mode 0700 as the service's user (point 4).** This words for an operator
  what `304-a-start-refuses-four-states-of-a-root-and-the-set-up-s-syncs.md` asks of a deployment: "The deployment starts
  the service on a root whose `var` and `var/tod` do not stand or stand at mode 0700". Played on both builds: at 0755
  `tod status` ended at status 0 and a start ended at status 1 with
  `tod serve: root: <new>/var: a directory, mode 0755, user <uid>: permission denied`, the line whose form
  `367-a-refused-start-and-a-loop-s-fault-print-one-line-that-names.md` gave.
- **A copy taken under a running service is discarded, whatever `tod status` reads on it (point 5).** Measured at
  `c48f2880e4eb` and `7ca134c7b9d6`: of 32 such copies 31 read status 0 and started healthy, and 28 of them were broken.
  With two sets side by side 8 of 8 were refused. Measured at `8257a110fe50`: 11 of 66 copies of a 19 MB record store,
  and 3 of 6 of a 99 MB one, read status 0, started healthy and failed the integrity check, and so did 0 of 19 of a
  store whose record table's last interior page was less full. The first procedure's row "A copy with no lease", at
  `7ca134c7b9d6`, stands beside these.
- **For a refused comparison that leads to a laying, the act is the whole directory of one copy (point 6).** No file of a
  store is moved or removed by hand, and no file of a copy is laid into a data directory that stands. Measured on the
  production lines of issue 528's change laid on `7ff3483cc338`: a refused record log moved aside left a refused start in
  3 of 4 rows, with 60 to 120 events absent. Measured at `7ba22e8b544f`: a whole blob file of an earlier moment beside
  later records read status 0 and started healthy with 40 of 960 named blobs absent and no line. So status 0 behind a
  put-back says nothing of the blob store where single files were laid. The first procedure's row "Five failed layings"
  stands beside these.

## Two rules of the raise beyond the entry

- **An operator whose store can hold a hold stops ahead of the raise (point 1).** The entry has an operator drain a
  scope's holds on the earlier build, and no command of `tod` settles a hold or reads one. A store that only the service
  of `tod serve` wrote holds none (`FixedPeer`, `crates/tod/src/serve/peer.rs`). For any other store the operator reads
  the deployment's record, and stops where a provider was wired or the record does not say.
- **From the first start of the new build on, the root is treated as raised, whatever the start answered (point 5).** By
  the entry a start that is refused behind the record store's open has raised the store. Played: a start refused at the
  listener left form level 3. A refusal need not tell whether the raise ran, and the new build's `tod status` tells it by
  `form_level` only at status 0.

## The sentence that this entry ends

`docs/runbook/a-start-refused-by-the-word-rows.md`, step 6: "These lines take no such copy and name no place for one."
The page of a copy takes it now, and lays it beside the data directory on the same volume. A place elsewhere is still
named by no line. Its home is the decision entry of the ticket that deploys.

## Limits

- The builds' own open is no check of a copy taken under a running service. The service's open reads the pages that a
  statement touches and no more (`validate`, `crates/tod-store-sqlite/src/lib.rs`). Neither the length of the copy's read
  nor the size of the store bounds what it misses, and a refusal seen on one try is no evidence for the next. The stop
  ahead of the copy is the one guard.
- No landed line changes a unit's program, says where a deployment keeps a second build, or gives the unit of a new root.
  The pages say so at each such step and name what the operator reads instead.
- What was not played stands on each page under "What was measured".
