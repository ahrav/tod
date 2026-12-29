# The way back from a configured root stops at a compare
Area: Service

Ticket 628. The runbook's page `docs/runbook/the-way-back-from-a-configured-root.md` brings a deployment from a
configured root back to the root that it kept aside. This entry decides the rules of that page that no entry holds. A
point is a point of the page. *Played* and *measured* are the rows of 28 December 2026 that the page gives, with their
setting under "What was measured". A row is one run where it gives no count, and no figure is a bound.

## The rules

- **The copy and its read back are closed ahead of any start with no configuration on the configured directory (point
  1).** An operator who cannot hold that order never makes that start. Played: the start is refused and changes
  `spool/spool.db-shm`, and the read back against a copy taken ahead of it then ends at status 1. The rule covers a word
  and a start of an earlier build too. Measured: the word of a build of `113fb88ee126` was refused on each of three
  configured roots and changed six files of the spool and the record store.
- **The configured unit is started once more, and its root drained, ahead of any resend (point 2).** Played, on roots
  stopped while one session hung: sent at once, the bundle whose session was charged had a task on both roots, 1 of 1 in
  each of two plays. Held and drained by the second start, 9 of 9 bundles were done there with 0 second tasks, in two
  plays, at the price of a second session of the bundle that hung.
- **Four landed words are the typed read of a stopped configured root (point 3):** the pause, the start, the stop and
  `tod status`. Played: on 15 of 216 stops, all of one timing, `tod status` alone read drained while a bundle stood
  undone. Behind the four words `pending` counted every undone bundle, 49 of 49. Where they read above 0, the operator
  resumes the store and drains again, once. That branch was not played.
- **The way back stops at the compare (point 4).** Behind it the bodies that the compare names go to the standing unit,
  and no other. Played: without it 5 of 5 bodies held under `intake` had a task on neither root, in four rows, and 3 of
  3 bundles whose answer the sender had not read were handled twice, in two rows. With it both counts were 0. No row
  tells of a body whose sender read no answer and whose id holds no done task, or of a cancelled task: their ids go to
  whoever owns the deployment, who decides on them.
- **The configured root ends paused, with its unit stopped (point 5).** Played, in two plays each: with the root not
  paused one start by hand ran 3 of 3 bundles that had gone to the standing root and charged each, and with the root
  paused the unit ran none in about 54 s.

Two rules stand in fixed words:

- No landed line prints a key or reads a sender's record, so at the compare of the senders' ids an operator stops and sends nothing again.
- A root that the deployment leaves is kept aside with its unit stopped, and a delivery that it handled is sent to the other root only behind the compare, since there it is a second task.

## The landed sentences that the page rests on

Both stand in `550-a-service-configured-for-the-agent-holds-two-sources-and-ano.md`, which keeps its bytes.

- "An unconfigured start still serves the root kept aside." The page takes this start for the standing unit, behind the
  compare.
- "The `spool` line of `tod status` is of `intake` alone. What stands unread under `triage` is read from `unread` in the
  health document of a running service. A stored cursor can cover a delivery before the spool acknowledges it, so
  `unread: 0` does not establish that replacement can proceed." The page waits on `pending` and `unread` of `triage` in
  that document and replaces no spool.

## Limits

- The drain is read on `triage` alone. At `1fd9b06ac0a4` the door and the worker send and receive bundles under
  `triage`, also on a root that holds projects (`605-a-project-is-a-scope-and-a-source-cursor-below-the-triage-ro.md`).
  A build whose door appends under a project's source needs that source in the drain too. No play held such a root.
- The rows show what those plays read. They do not show that a way back loses or doubles no delivery.
