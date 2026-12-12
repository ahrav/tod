# A refused store keeps its files as they were
Area: SQLite record store

This entry changes "What a refusal leaves unchanged", "A refused connection must not checkpoint at an
unverified sync level", "`from_connection` judges the file before its first read" and "Four rules from the
second delta round on the store file", by the campaign lead's ruling of 2026-12-10 on the second closing round
of pull request 45 (its findings C3, C5 and C7, and the declines below).

The close policy stands before every refusal. `open` and `from_connection` read the log's metadata before the
connection's first read of the file. Where the log holds bytes, or its metadata reads with an error, the
connection's close checkpoint is turned off before that read, and the admitted handle takes back the setting
that the connection had before the call (off for `open`'s own connection). A refused handle or connection then
closes without the checkpoint, so the main file keeps its bytes and the log keeps every frame it held. The promise
reaches as far as the close policy: a refused pending step can leave in the log uncommitted frames that the
engine's cache spilled before the step failed, which stand outside it and which recovery reads past. The earlier entries turned the
checkpoint off only before the readback of `synchronous` and on the length check's last refusal. A refusal after
the readback (`InTransaction` after a rollback that took effect, `query_only`, a vetoed `read_uncommitted`, a
`temp` object, a vetoed `BEGIN` or `COMMIT`, a denied page-size read, every reason of the checks, a refused
pending step) closed with the checkpoint at `FULL`: it folded the log into the main file and removed the log,
and beside a main file cut inside a page it also wrote zeros past the cut. The order of the refusals stays; the
log's metadata read refuses nothing, and an error on it is refused where it was before. Where the log is absent
or empty, a refusal after the readback closes with the checkpoint at `FULL` as before, which removes the empty
log and index that the refused connection opened. A refusal before the readback still leaves that empty log and
index, which the next close by a sole connection at `FULL` removes. Tests compare the main file's bytes and the
log's bytes before the call and after the close for the refusals of `open` and `from_connection` that the suite
reaches beside a log that holds a commit, on a whole store and on one cut inside its last page, and for the
refused pending steps of the unit tests; an absent log reads there as no bytes.

The whole-page rule stays, and its reason is this one. The adapter leaves the judgment of a log's frames to the
engine, so the length check refuses as `Damaged` with the corrupt code a main file that ends inside a page,
with or without a log beside it, also where the engine's own recovery could rebuild the cut page from the log.
Such a store is repaired with the engine's tools and opens after that. The earlier entry gave as the reason
that a killed process always leaves whole pages; it does not: a file-size limit, or a page larger than the
kernel's write unit, can leave part of a page, and the log can hold the cut page. `open`'s rustdoc states the
rule and its reason.

Declined, with the reason:

- A main file's name replaced between the caller's open and the preflight (C6), and a page-aligned cut beside
  a log that holds an unrelated commit (C4): the caller keeps the store's directory and its entries in place
  for the call, and this increment's fault model is a killed process.
- An authorizer that ignores the reset of the repair setting (C2): the caller hands over a connection with no
  authorizer of its own, as the record store's transaction unit states it, and `from_connection`'s rustdoc
  says so.
- The moved-name test's snapshot does not assert that the log stands in it (C8): the fixture writes the log
  with a checked write just before the snapshot, and the listing after the refusal equals the one before.
- No test drives the whole-page rule through the recheck under the write lock (C9): the recheck calls the
  same length check on the same path, which the tests drive on both constructors, and the layout of this unit
  has one step, so a pending step exists only in the unit tests' step lists.
- The reset tests match the authorizer's `Debug` text and the spelling `RESET` (C10): the adapter runs that
  statement as a constant, and the lead kept the same pattern under the earlier ruling on the closing round.
