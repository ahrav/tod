# The store's form level is raised at open
Area: SQLite record store

This entry corrects three sentences of "The form level at `open`" (`37-the-form-level-at-open.md`): the binary's level
as `SchemaVersion::INITIAL`; "The crate's form level is now the core's constant"; and "Raising a lower level at `open`
arrives with the first level 2". It corrects one sentence of "One table for all kinds, with index columns"
(`36-one-table-for-all-kinds-with-index-columns.md`), that a new store's `meta` row records form level 1, and one of
"What a read returns" (`37-what-a-read-returns.md`), a row whose tag is above "the binary's level". The rest of each
entry stands. "Layout steps under `user_version`" (`36-layout-steps-under-user-version.md`), "The kill harness and
the facts it measured" (`37-the-kill-harness-and-the-facts-it-measured.md`) and "The admission order as the merged code
runs it" (`37-the-admission-order-as-the-merged-code-runs-it.md`) are completed here, not corrected: their sentences
stay true and say nothing of the raise.

The binary's form level is the core's `FORM_LEVEL`, the highest level of any record kind, 2 in this change. A store
whose `meta` row holds a higher level is refused as `NewerFormLevel` with both numbers. A new store's `meta` row holds
`(1, 2, 2, 0)`. A read refuses a body whose tag is above its kind's level with `Refused`; the read's detail text calls
that level "this binary's", as in "a stored Subject body is at form level 2, above this binary's 1", and keeps those
words, so a body of a kind at level 1 in a store at form level 2 reads as above this binary's 1.

## The raise

`validate` enters `migrate` where a layout step is pending or the `meta` row's form level is below the binary's.
`migrate` runs one `BEGIN IMMEDIATE` transaction: the checks under the write lock; any pending layout step; the raise;
the checks again; the commit. The raise is one statement, `UPDATE main.meta SET form_level = ?1 WHERE id = 1 AND
form_level < ?1`, guarded by "below the level this binary writes". A raise with no step pending runs neither statement
of `layout::apply`, so the raise is the transaction's only write: one page of the log, which the specification read as 4,152 bytes
with the log's headers. `migrate` returns
with no write where the layout is whole and the level is the binary's. The last check commits only where it finds the
whole layout and the binary's level, and the handle takes the `meta` values of that check; a store that any check
refuses is never raised. `from_connection` raises as `open` does, since `validate` serves both. `commit`, every read and
the in-memory adapter keep their code, and a read leaves each stored body as it was: a level 1 body keeps its bytes
until a put writes the record again, at level 2.

A failure inside the transaction carries the step text "run the pending layout steps" in the open error's public field
`step`, also where no step was pending. The first `open` of an old store starts a `BEGIN IMMEDIATE` that an `open` of a
store at the binary's level does not start. It waits up to the busy timeout (5 seconds for `open`, the caller's for
`from_connection`), and under a peer's held write lock it fails with that step text and the class `Busy` and writes
nothing. An error of the transaction's own `COMMIT` can follow its durability, so a failed `open` leaves the store whole
at level 1 or at level 2, and the caller opens again.

## What the cases observe

The old-store fixture is a store the adapter creates, one commit of three records (an event decoded from the plain
level 1 golden, a trace entry decoded from the full level 1 golden and a task), then, through the test's own
connection, each of the two body cells set to its golden's bytes and the `meta` level set to 1. The fixture's literals
are a second copy of the core's private golden constants. A test that lowers a body by hand sets the tag byte to 1 and
the `schema_version` byte to 1 and cuts the last byte of an event or the last seven of a new entry, by an `UPDATE` of
the body cell, so the row's index columns stay as the store wrote them.

The kill case kills a child by signal 9 at three sites of the raise, each on a fixture with no pending step, with the
hooks on the connection the child hands to `from_connection`. Site 1 is the commit hook, inside the raise's `COMMIT`:
the commit is not acknowledged, the log holds no frame of the raise, and a peer then reads level 1. Site 2 is the log
hook, where the commit record stands in the log and `COMMIT` has not returned: a peer reads level 2. Site 3 is after
`from_connection` returned, with the child's handle alive: a peer reads level 2. After each kill a peer that closes with
its close checkpoint off reads the level and the cells, a plain `open` runs on those files, and the `meta` row and the
cells equal those of a store raised with no kill. The raise child counts the commit hook's firings across
`from_connection`, and the parent requires 1, so the raise commits in one write transaction; the leg of `migrate` in
`migrate_judges_the_store_under_the_write_lock` shows that the migration itself raises a lowered store. These are process
kills: no case cuts power, so the raise's durability across power loss rests on the engine's `synchronous=FULL` and is
observed by no case. The kill sites see the log empty or holding one whole frame; a kill inside the engine's own log
write, which leaves a log of its header alone or of a frame header with no page, and a kill during the plain `open`'s
own raise after a kill at site 1, are observed by no case. A repeated open of a raised store changes no byte of its main file, and the existing case of an
`open` under a held write lock observes that a second open of a store at the binary's level takes no write lock.
