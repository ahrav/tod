# A commit compares the catalog where a header value moved
Area: SQLite record store

This entry replaces a sentence of `37-one-contract-transaction-is-one-sql-transaction.md`, narrows a sentence of
that entry and one of `37-the-closing-round-s-declines-on-the-record-store.md` to a commit that compares the
catalog, completes three sentences of `408-the-three-stores-keep-their-statements-compiled.md` and completes two
sentences of `415-the-record-store-keeps-the-pending-figures-of-asked-sources.md`, each quoted below. Every
other line of those entries stands. The change is the optimization that follows #408: the
measurement that #434 cites read the comparison's cost behind the kept statements of #408.

## The replaced sentence

Lines 19 to 22 of `37-one-contract-transaction-is-one-sql-transaction.md`:

> Step 3 also compares the rows of `main.sqlite_schema`, cell by cell as the cursor reaches them, with the rows
> the handle's checks validated, so a schema change that another connection made after `open`, a trigger for
> one or an edit of the stored text, quarantines the handle at its next commit, whatever the header's schema
> version holds; a `VACUUM` by a peer, which raises that version and keeps the rows, leaves the handle usable.

In its place: behind the `meta` row, step 3 reads two values through kept statements, the data version
(`PRAGMA main.data_version`) and then the schema version (`PRAGMA main.schema_version`), each one row of one
integer. The handle keeps the pair, the two values that its last passed comparison read, and the count, the
number of its commits that left the comparison out since then. The comparison runs at the handle's first
commit, where the data version or the schema version differs from the pair, and where the count stands at
1,023, so it runs at least once in 1,024 consecutive commits of a handle that reach step 3, applied or refused.
It no longer runs at each commit. Where it runs, it compares as the replaced sentence says, with the same
statement and the same verdicts. A comparison that passes keeps the two values it read as the pair and sets
the count to 0, also where a guard or a put then refuses the commit; a commit that leaves the comparison out
raises the count by one, also where a guard or a put then refuses it. A comparison that fails quarantines the
handle with the fault `(Phase::Meta, ErrorClass::Other, 0)`, as before, and a quarantine leaves the pair and
the count as they stand, since a quarantined handle's commit returns ahead of the transaction. No open, read,
`now` or checkpoint reads or writes them, so no open takes a pair: the open's checks stand in an earlier
transaction, behind which a peer may commit. An engine error of either read, or a read that answers no row, is
a fault at `Phase::Meta`, as an error of the comparison's read is; the case
`a_denied_or_ignored_read_of_a_header_value_is_a_fault_at_the_meta_phase` of `tests/put_statements.rs` plants
each through an authorizer that answers `Deny` or `Ignore`. The `meta` row's read stays in every commit.

## What the form holds and its window

A change of the catalog by another connection or another process is met at the handle's next commit (the data
version moves once at each transaction of this handle that finds a commit of another connection). At most
1,023 commits of a handle leave the comparison out behind a passed one, so a change that moves neither value is
met at the 1,024th commit at the latest. There are two such changes: a wrap of the data version's 32 bits
(between two commits of the handle, its own reads find a commit of another connection a multiple of 2^32 times,
and the schema version stands as it was), and an edit of `sqlite_schema` through the store's own connection,
which a caller reaches only by an unsafe function of the engine's binding, since `from_connection` takes the
connection by value.

The limit, by its condition: a change through the handle's own connection that leaves the data version and the
schema version at their values passes a commit until the next periodic comparison, at most 1,023 commits. An edit
of the catalog's text under `writable_schema` is one such change, and a trigger added with the schema cookie
written back is another. No change by another connection or another process passes a commit, the wrap above
aside.

The engine's rules under it, read in the bundled `sqlite3.c` of `libsqlite3-sys` 0.40.0 (engine 3.54.1). The
data version is the pager's count plus the connection's own correction (`sqlite3BtreeGetMeta`, 83227 to 83228).
The count rises at the connection's own commit (65730), which the correction takes back (77178), and in
`pager_reset` (60780 to 60784), which a transaction's start runs once where it finds the log's index changed
(`pagerBeginReadTransaction`, 62273 to 62276). `BEGIN IMMEDIATE` starts such a transaction, so the value a
commit reads holds every commit of a peer up to the commit's own snapshot, and no peer commits behind it until
the transaction ends. The handle's own checkpoints read the log's index header in `sqlite3WalCheckpoint`: the
truncating checkpoint of `room` ahead of `apply`, and behind a commit the NOOP read and the full checkpoint of
`copy` at the threshold. Where one of them loads a peer's header, the engine zeroes the connection's cached
header (71366 to 71374), in every mode, so the handle's next transaction still finds the peer's change and its
data version moves. A connection handed to `from_connection` keeps its caller's `wal_autocheckpoint` setting
and log hook, so behind its commit the engine's automatic checkpoint may run, a PASSIVE one that
`sqlite3WalDefaultHook` starts where the log holds as many frames as the setting (190856 to 190868), or the
caller's log hook runs in its place and may start one; each reads the header in `sqlite3WalCheckpoint`, and
the zeroing above holds for it where it loads a peer's header. `create` and `open` set `wal_autocheckpoint` to
0. The engine's page on its pragmas says the same of `data_version`
(https://www.sqlite.org/pragma.html, read on 20 December 2026): "The integer values returned by two
invocations of "PRAGMA data_version" from the same connection will be different if changes were committed to
the database by any other connection in the interim. The "PRAGMA data_version" value is unchanged for commits
made on the same database connection. The behavior of "PRAGMA data_version" is the same for all database
connections, including database connections in separate processes and shared cache database connections."

The schema version is the header's cookie, which the engine raises at each statement that changes the schema
and which the connection's own transaction reads with its own change; an `UPDATE` of `sqlite_schema` under
`writable_schema` leaves it as it was. Both pragmas compile to a program the engine marks reusable (147645 to
147683), so each is compiled at its first use on a connection and again only behind an expiry of the
connection's statements. The data version and the schema version are values of the main database: a peer's
write to a database it attached moves neither, so the handle's next commit leaves the comparison out and passes,
where the form's base compared and passed.

Behind its admission no statement of a caller's runs on the store's connection: `from_connection` also refuses
an attachment, a connection under `writable_schema` and a `temp` object, and the binding's one safe callback
that is handed the connection (`collation_needed`, behind a feature this workspace leaves off) fires only for a
collation that a statement names and the connection lacks, which no text of the store does.

## The narrowed sentences

Each holds from this entry on for a commit that compares the catalog:

- The table row of step 3 at line 36 of `37-one-contract-transaction-is-one-sql-transaction.md`: "or the
  schema's rows differ". A commit that leaves the comparison out reads no schema rows; the rest of the row holds
  at every commit.
- Lines 9 to 10 of `37-the-closing-round-s-declines-on-the-record-store.md`: "the commit guard compares the
  catalog rows on disk". The guard compares them at a commit that compares, which the pair and the count of this
  entry choose.

## The kept texts

This entry completes three sentences of `408-the-three-stores-keep-their-statements-compiled.md`. The count of
the lane's base stands in `419-the-tasks-at-the-restart-bound-are-a-third-due-entry.md`, which reads 55:

- "The record store keeps 50 texts" and "above the 50" (lines 72 to 77): the record store now keeps 57 texts,
  the 55 that the entry of #419 states and the two reads of a commit, two more than at the base, under the
  cache's 64. The take of #415 leaves both counts as they were: its `PENDING_TIMES` stands in the place of
  `SUMMARY` among the 55, and its summary's read of the data version is the first of the two reads of a commit,
  one kept text for both. The counter case of `tests/kept_statements.rs` holds the count as an exact equality
  on its trace, 55 data texts and 57 kept texts, where its run printed 57 kept texts ahead of the take. The
  reading of 229,480 bytes (lines 36 to 40) is a reading of the 50 texts, and the two reads stand outside it.
- "Transaction statements, pragmas and the statements of an open stay compiled at each use in all three." (line
  89): beside them the two reads of a commit, `PRAGMA main.data_version` and `PRAGMA main.schema_version`, are
  kept texts, each compiled at its first use on a connection.
- "A commit prepares the same text through the cache by `layout::holds_kept`" (lines 92 to 93): this holds where
  a commit compares.

## The summary's read of the data version

#415 landed ahead of this entry: `pending_event_summary` reads `PRAGMA main.data_version` ahead of its count, and
this entry's branch took the default branch with it. The summary's read and the commit's are one kept statement.
This entry completes two sentences of `415-the-record-store-keeps-the-pending-figures-of-asked-sources.md`:

- "It reads the data version: one statement that reads no row of a table, compiled at each use as
  `408-the-three-stores-keep-their-statements-compiled.md` rules for a pragma." (lines 28 to 29): the summary
  reads it through `query_row_kept`, as a commit does, so a connection holds one compiled statement of the text
  `DATA_VERSION`. The first commit or summary prepares the statement. Later calls reuse it while it remains
  cached and valid. A quarantined handle keeps no statement, so its summary compiles the read at each use, as each of its
  reads does.
- "No function of the handle but the summary reads the data version." (line 41): a commit reads it too, inside
  its transaction and behind the `meta` row. Each of the two reads takes the engine's value at its own moment.

The summary's four steps, their order and their answers stand as #415 has them. One thing moves with the kept
statement: the engine asks the authorizer when it prepares the read, including when it recompiles an expired
statement. Reuse without recompilation does not call the authorizer. Two landed cases held the compile at each summary:

- `a_denied_read_of_the_data_version_answers_unavailable_and_the_next_summary_counts` of
  `tests/pending_figures.rs` failed the read at the handle's second summary through an authorizer that answered
  `Deny` for the pragma, and the engine asks an authorizer where it compiles a statement. Its set-up now fails
  the read where it runs: the progress handler consumes one interrupt, so a later query can run. The summary of a handle that keeps figures
  answers `Unavailable`, the handle holds no fault, and the next summary counts the peer's commit.
- `each_data_statement_of_a_serving_path_runs_compiled_from_its_first_use` of `tests/kept_statements.rs` moves
  by an exact equality: it reads the run counters of the data version's statement as 1 to 12, the ten commits
  and the two summaries of its trace on one statement, where it read 1 to 10 for the commits; the schema
  version's stay 1 to 10.

Two stored values stay, since they are written at different moments: `stamp` of #415 holds the data version that
the handle's last full count read, written in a summary, and the pair of this entry holds the data version and
the schema version that the handle's last passed comparison read, written inside a commit's transaction. One
value cannot serve both uses, since each says which act ran behind its value: a pair that a summary's read moved
would leave the comparison out at the commit behind a peer's change of the catalog, and a stamp that a commit's
read moved would leave a peer's insert out of the next summary.

The case `a_summary_beside_a_peer_s_schema_change_leaves_the_next_commit_s_comparison_in` of `src/tests.rs` holds
the pair apart from the summary's read. A handle commits and answers a summary, a peer changes the catalog, by a
trigger or by an edit of the stored text at the same schema version, and the handle's next commit answers
`Unavailable` with the fault `(Phase::Meta, ErrorClass::Other, 0)`, with a second summary between the peer's
change and that commit and without one.

## What a caller sees

- Every commit runs the two reads, and a commit that leaves the comparison out runs no read of the catalog.
- An authorizer of a connection handed to `SqliteStore::from_connection`, which that function's rustdoc asks a
  caller to hand over without one, is asked about each of the two reads where the engine compiles it: the schema
  version at the handle's first commit, the data version at its first commit or its first summary, and each
  behind an expiry. One that answers `Deny` or `Ignore` for either at a commit fails that commit with a fault at
  `Phase::Meta`, where a commit before this entry compiled neither.
- An edit of the catalog through the store's own connection that moves neither value quarantines the handle
  after at most 1,023 further commits, where before this entry the next commit did.

No port's sentence or signature, no stored byte, no layout step and no statement's text but the two new ones
changes.

## What was weighed

- Both values, with a bound. Either value alone leaves the comparison out over a changed catalog: the schema
  version alone in 6 of the independent measurement's cases, 5 of them a peer's, and the data version alone over
  a trigger added through the store's own connection.
- Two kept pragma texts. `rusqlite` 0.43.0 gives the data version three ways and the schema version by the first
  and the third: `Connection::pragma_query_value`, which compiles the pragma at each call;
  `FileControl::DataVersion`, the pager's raw count with no statement, which the connection's own commits raise;
  and any text through `prepare_cached`. The store takes the two pragma texts through `query_row_kept`, one
  statement for each value: one statement for both would read them through the pragmas' table functions, which
  compile the inner pragma at every scan (`pragmaVtabFilter`, 148299 to 148344).
- The pair is kept at a passed comparison, and not at the commit's end, and each commit that leaves the
  comparison out raises the count, applied or refused.
- The handle's first commit compares, and no open takes a pair: the open's checks stand in an earlier
  transaction, behind which a peer may commit.

## The builder's rows

- On the production code of `476345e9`, a one-put commit on tmpfs took 16.5085 microseconds with the
  optimization and 23.1190 without it (medians of twelve round means, a difference of 6.6105 microseconds).
  The control compared the catalog on every commit and retained the summary's kept statement. Each round
  used a fresh store for each build, 200 warm-up transactions and 2,000 timed transactions that each put one
  new task. Both builds used the same release driver; their order alternated by round. The mean paired saving
  was 6.63325 microseconds, with a standard error of 0.01703 within this host session.
- An earlier measurement on a memory file system, read at 8ac38ade, the lane's tree ahead of the take of the
  default branch, against 3dd7a708, the lane's base then, which is that tree without the form: twelve rounds,
  the order of the two alternating by round, by a program outside the repository built in the release profile,
  on the aarch64 host, in one session. A round is one run of the program on a new store: 200 commits of
  warm-up, then 2,000 timed commits, and the round's figure is their elapsed time over their count, a mean.
  Medians of the twelve rounds 16.37 microseconds with the form and 22.61 without, 6.24 less; the twelve paired
  differences have a mean of 6.20 microseconds with a standard error of 0.041, which covers the spread between
  the rounds of that one session, and no run of one build against itself stands beside it. A commit of 30
  puts, twelve rounds of 500 timed commits in the same form: medians 119.90 and 126.46 microseconds, 6.56 less,
  mean paired difference 6.64 with a standard error of 0.151. The 30-put row predates the fourth layout step
  and its column (#419). A memory file system holds no time of
  the commit's sync: on a volume the ticket's independent measurement read a commit of one put at 1,228.3
  microseconds at its base and 1,224.1 with its form, 0.34 percent apart and inside its noise.
- A peer killed inside its commit, run in a scratch copy of the production code of `476345e9` by the unit module's landed child
  pattern, with no file of it in the repository: a child of the test binary opens the store file, edits the
  stored text of `record_delivery` under `writable_schema` at the same schema version, and exits from its
  commit hook, ahead of its commit, or from its log hook, behind it. Behind the first the handle's data version
  and schema version stay at `[2, 39]` and its next commit answers `Ok`; behind the second the pair moves to
  `[3, 39]` and its next commit answers `Unavailable` with the fault `(Phase::Meta, ErrorClass::Other, 0)`.
- A later layout step at an open. No open takes a pair, so the opening handle's first commit compares against
  the rows its checks found behind the step: `a_handle_opened_across_a_layout_step_commits` of `src/tests.rs` and
  `a_store_of_layout_2_reads_equal_behind_the_third_step` of `tests/indexed.rs` open across a step and then
  commit, and both pass at the head. Behind another handle's layout step the `meta` row's read stays in every
  commit: `a_moved_meta_row_quarantines_an_open_handle` holds it at a handle's first commit, and the seven lists
  of `tests/put_statements.rs` without the catalog's read hold it in a commit behind a pair.
- A second handle of one process on one store file: the port's suite commits through two handles of one process
  in turns and at once (`sqlite` and `two_handles_at_once` of `tests/conformance.rs`), and both pass at the
  head. Each commit behind the other handle's reads a moved data version, compares and passes.
- A wrap of the data version cannot be run; it is the window of the section above.
- The independent measurement's table of 25 rows: its author runs it on the pull request's head, and its counts
  enter the pull request's description by the lead's hand ahead of the decision panel's third asking; at this
  entry's head the description holds none of them. The rows with no case of the crate rest on it and on the
  engine's rules above.
- The measure gate's six readings, base against head, are read on the bench host at the lane's stand step,
  behind this entry's head; at this head neither this entry nor the description holds them.

## What waits

- The same form for the blob store and the spool: neither runs a catalog comparison of this kind at each commit,
  and it comes forward with a measurement that shows such a read on their commit paths.
- A bound other than 1,024: the bound costs one comparison in 1,024 commits, which the independent measurement
  reads as under 0.006 microseconds a commit, and it moves with a ruling of the decision panel.
- The deferred sync of the empty chunk's commit is another matter, refuted as built, and no part of this entry.
