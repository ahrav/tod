# The store's form level is raised at open
Area: SQLite record store

This entry corrects three sentences of "The form level at `open`" (`37-the-form-level-at-open.md`): the binary's level
as `SchemaVersion::INITIAL`; "The crate's form level is now the core's constant"; and "Raising a lower level at `open`
arrives with the first level 2". It corrects one sentence of "One table for all kinds, with index columns"
(`36-one-table-for-all-kinds-with-index-columns.md`), that a new store's `meta` row records form level 1, and one of
"What a read returns" (`37-what-a-read-returns.md`), a row whose tag is above "the binary's level", and two of "One
contract transaction is one SQL transaction" (`37-one-contract-transaction-is-one-sql-transaction.md`), the fence's
row and reason that name a task body above "the binary's level". It corrects one sentence of "Four rules from the
second delta round on the store file" (`36-four-rules-from-the-second-delta-round-on-the-store-file.md`), that a
store whose log or index is read-only for a cause the owner bit does not show opens. The rest of each entry stands.
"Layout steps under `user_version`" (`36-layout-steps-under-user-version.md`), "The kill harness and
the facts it measured" (`37-the-kill-harness-and-the-facts-it-measured.md`) and "The admission order as the merged code
runs it" (`37-the-admission-order-as-the-merged-code-runs-it.md`) are completed here, not corrected: this entry
changes none of their sentences, which say nothing of the raise. Later entries qualify them:
`56-two-general-indexed-reads-and-eight-index-entries.md` the first two, and
`160-the-record-store-syncs-its-directory-at-open-and-quarantines.md` the third, whose admission now opens the store
directory's handle before its first read and syncs it after the migration.

The binary's form level is the core's `FORM_LEVEL`, the highest level of any record kind, 2 in this change. A store
whose `meta` row holds a higher level is refused as `NewerFormLevel` with both numbers. A new store's `meta` row holds
`(1, 2, 2, 0)`. A read refuses a body whose tag, in its shortest varint, is above its kind's level with `Refused`
and quarantines nothing; a padded tag above the level is `NotCanonical`, which a read counts as damage. The read's
detail text calls that level "this binary's", as in "a stored Subject body is at form level 2, above this binary's
1", and keeps those words, so a body of a kind at level 1 in a store at form level 2 reads as above this binary's 1.
A fence counts a task row whose body is above the task kind's level as damage, unlike a read: the `meta` row read in
the same transaction holds the binary's form level, and each raise of a kind takes the next form level, so a writer
of such a body would first have moved that row above this binary's form level.

`FORM_LEVEL` is the store's compatibility marker, the level of the `meta` row, and no record's version: a put of a
kind whose level is 1 stamped with 2 is `Invalid` on an available handle. `RecordKind::level` is the version a kind's
record is written at and the highest tag its reader takes. The builders' comment check refused each rustdoc sentence
that says so. The rustdoc of the crate and of `checked` in `src/store.rs` each holds one sentence that the paragraph
above corrects for a padded tag: "With a valid key, a body above its kind's level returns `Refused` and leaves the
handle usable" and "With a valid key, the reader refuses a body above its kind's level and reports the stored level
and the kind's level". They are the sentences of ticket 71's reader, joined with this entry's level when this change
took the default branch. The rustdoc of `judge` keeps "since the `meta` row read in this transaction holds the
binary's form level", which the paragraph above corrects, since the check refused its deletion. The docs of `Bad`, of
the unit case `a_newer_task_body_under_a_fence_is_damage` and of the acceptance step `newer_tag`, which said the
same, are deleted.

## The raise

`validate` enters `migrate` where a layout step is pending or the `meta` row's form level is below the binary's.
`migrate` runs one `BEGIN IMMEDIATE` transaction: the checks under the write lock; any pending layout step; the raise;
the checks again; the commit. The raise is one statement, `UPDATE main.meta SET form_level = ?1 WHERE id = 1 AND
form_level < ?1`, guarded by "below the level this binary writes". A raise with no step pending runs neither statement
of `layout::apply`, so the raise is the transaction's only write, one guarded statement. On a fresh log of 4,096-byte
pages with the engine's default powersafe overwrite, which the fixture keeps, it appends one frame, 4,152 bytes with
the log's headers, the figure the specification read; with powersafe overwrite off at `synchronous=FULL` the engine
can append padding copies of that frame. The handle keeps the engine's automatic checkpoint, so where the log
already holds frames at the engine's threshold, the raise's `COMMIT` can also copy earlier pages into `store.db` and
sync it before `open` returns; on the base the same checkpoint runs at the handle's first commit that writes frames.
`from_connection` sets the main file's chunk size on the adopted connection to 0 before its first read, as the blob
store does, so that checkpoint and every later one truncate the main file to whole pages; with a chunk size the
truncation rounds up to the chunk, and the next `open` refuses the store as `Damaged`. `open` makes its own
connection, whose chunk size is 0. `migrate` returns
with no write where the layout is whole and the level is the binary's. The last check commits only where it finds the
whole layout and the binary's level, and the handle takes the `meta` values of that check; a store that any check
refuses is never raised. `from_connection` raises as `open` does, since `validate` serves both. `commit`, every read and
the in-memory adapter keep their code. `open` and every read leave every stored body's bytes as they were. A put of
`Event` or `TraceEntry` writes level 2, a level 1 body of either kind keeping its bytes until a put writes the record
again, and a put of each of the ten other kinds writes level 1.

The step text "run the pending layout steps" stands in the open error's public field `step` for a `Failed` answer of
the transaction's `BEGIN IMMEDIATE` or `COMMIT`, of a pending layout step, of the raise, and of a last check that
finds the store short of this binary's layout or form level, also where no layout step was pending. The checks under
the write lock keep their own steps and typed refusals (among them `Schema`, `Meta`, `NewerLayout`, `NewerFormLevel`
and `PopulatedOlderLayout`), and an engine answer of corruption is `Damaged`. An `open` of a store at both the binary's
layout and its form level starts no `BEGIN IMMEDIATE`; the first `open` of an old store starts one. It waits under the
busy timeout of 5 seconds for `open`, a budget for the engine's lock retries, and under the adopted connection's own
busy policy for `from_connection`, which can retry without limit. Where that policy gives up under a peer's held
write lock, the call fails with that step text and the class `Busy` and writes nothing. Where a layout step or the raise is pending, the
migration's write is the call's first: a store whose log or index the engine opened read-only fails that write inside
the call, at that step text, where a settled store opens and the engine refuses the handle's first write.

An error of the transaction's own `COMMIT` can follow its durability, so a failed call leaves the store whole at
level 1 or at level 2, and the returned error does not tell which. The caller judges the error alone. A `Failed` at
"run the pending layout steps" of class `Busy` wrote nothing and is retried as it stands. One of class I/O or full
can come from the raise's `COMMIT` after its frame reached the log on bytes that no passed sync covers: a later open
that recovers that frame finds the store settled, writes nothing and admits writers, and a power loss can then cut
the log at that frame and drop the commits behind it. No procedure of this adapter proves those bytes durable. A fold
of the log into the main file copies the frame as the system returns it at the fold, and the absence of the log's
name afterwards is no evidence that the bytes reached the device. So after such an error the host keeps every
writer and every opener off that store file, in every process and across a restart, and keeps its files as they
are; it removes no log by hand, since the log can hold committed frames. It then takes the store back from the copy
of the store at level 1 that the upgrade took, with every writer stopped, before this binary first opened it, as
"Each record kind has its own stored-form level" asks, and opens that copy again on sound storage, which raises it
again behind syncs of its own. A host without such a copy has no recovery this adapter can verify. A process kill on
sound storage needs none of this, as the kill cases below show. The rustdoc of `from_connection` held the sentence
"An error from the migration's `COMMIT` can come after the new layout or form level became durable, and the caller
reopens the store to learn its layout"; it is deleted, and this paragraph holds the rule. It completes "Layout steps
under `user_version`" (`36-layout-steps-under-user-version.md`), whose "the next `open` reads its layout" holds for a
`COMMIT` error that follows a passed sync. No case injects a failed log sync inside the raise's `COMMIT`: the kill
cases are process kills, the unit cases fail a directory sync alone, and the caller's precondition that the
connection stands on the engine's `unix` file layer leaves the tests no seam for a failing log sync.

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
`migrate_judges_the_store_under_the_write_lock` shows that the migration itself raises a lowered store, and
`a_raise_that_leaves_the_level_below_this_binary_s_is_refused` shows that the last check refuses a raise that left the
level at 1. These are process kills: no case cuts power. The raise's durability across power loss rests on the
engine's `synchronous=FULL`, on the adapter's checked directory sync after the raise's `COMMIT`, which covers the
log's name where the call's first read made the log, as
`160-the-record-store-syncs-its-directory-at-open-and-quarantines.md` states, and on a file system that honors file
and directory syncs; no case observes any of the three. The kill sites see the log empty or holding one whole frame; a kill inside the engine's own log
write, which leaves a log of its header alone or of a frame header with no page, and a kill during the plain `open`'s
own raise after a kill at site 1, are observed by no case. A repeated open of a settled store commits no migration
write: from a baseline closed with every connection, whose directory holds the main file alone, two opens that each
read and drop leave the directory's names and the main file's bytes as they were. A last close can still fold into
the main file a frame that an earlier commit left in the log. The existing case of an `open` under a held write lock
observes that `from_connection` of a store at both the binary's layout and its form level takes no write lock.
