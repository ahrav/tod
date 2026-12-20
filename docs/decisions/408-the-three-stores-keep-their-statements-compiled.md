# The three stores keep their statements compiled
Area: SQLite record store

This entry replaces sentences of `36-rusqlite-with-the-engine-compiled-in-five-crates.md`, quoted below, for
the measured read that entry waited for. Every other line of that entry stands.

## The builder's figures

The builder compared the original base (`6d7d5ce2`) with the implementation before it merged `96019fd0`.
The times below describe that comparison. The merged record store has a third layout step and two more
statement texts.

- `cargo tree -p rusqlite -e normal,build` counts 10 crates under `rusqlite` at the base and 13 at the head:
  `hashlink` 0.12.3, `hashbrown` 0.17.2 and `foldhash` 0.2.0 join. `Cargo.lock` holds 98 packages at the base
  and 101 at the head, and no other package changes.
- `cargo deny check` under the local gate's policy reports advisories ok, bans ok, licenses ok and sources ok
  at the head, and `cargo machete` finds no unused dependency.
- The builder's own times, read in twelve interleaved rounds of the base, the head, a copy of the head and the
  base again, each round one run of the benches `burst_intake` and `oldest_pending_age` of the package `tod` in
  each of the four, and one run at the base and one at the head of a program outside the
  repository that times 200 commits of 30 puts on a new store; medians, with the base read against itself
  0.07 percent apart on `burst_intake` (paired ratios from 0.988 to 1.037 over the rounds): `burst_intake`
  2,916.0 events a second at the base and 3,219.5 at the
  head, 10.4 percent more (342.9 and 310.6 microseconds a stored event); `oldest_pending_age` 0.6425 s and
  0.5795 s; a commit of 30 puts 2,339.7 and 2,101.1 microseconds, 10.2 percent less.

## The trade

The feature `cache` costs three crates in the lock file. `hashlink` and `hashbrown` are licensed MIT or
Apache-2.0, and `foldhash` is licensed Zlib, which the gate's policy allows. `hashlink` holds unsafe code of its
own; each of the three adapters keeps `#![forbid(unsafe_code)]`, which covers the crate's own code. A search of
the three crates' sources for `ctor`, `init_array` and `link_section` finds none, so no crate of the stores'
dependency trees registers a constructor, the condition of
`244-a-refused-commit-or-put-enters-no-mutex-of-the-engine-on-the.md`.

Each compiled statement occupies memory while the handle retains it. By the engine's own count of a
statement's memory (`SQLITE_STMTSTATUS_MEMUSED`, the largest reading of each kept text in a run of the three
counter cases of #408 that the builder extended, outside the repository, to print it), a handle of the record
store that has used each of its 50 texts keeps 229,480 bytes, a blob compartment with its default cache 7,296
bytes for its 3 texts and a spool 28,752 bytes for its 6. The record store's figure is read on the tree with
the third layout step, where `pending_of` of that step's ticket (#364) adds two texts; at the 48 texts ahead
of that step the reading was 228,880 bytes.

It buys the time a stored event spends compiling statements: on the default branch the record store compiled
each statement for its one run. The builder's medians above read 10.4 percent more events a second in the burst
and 10.2 percent less time for a commit of 30 puts; the outside measurement that #408 cites read 339.2
microseconds a stored event on the default branch and 309.1 with the three stores' statements kept.

## The replaced sentences

- "The default feature `cache` (a prepared-statement cache) stays off until a measured read needs it."
  Replaced: the feature is on, for the measured read above.
- "the production build keeps `bundled` alone" and "The tests take `hooks` and `backup` and no other feature,
  and a build without tests keeps `bundled` alone." Replaced: the workspace's one `rusqlite` line holds
  `bundled` and `cache`, where C1 of #19 reads `bundled` alone and where the replaced entry has "with its
  default features off and `bundled` on". The record store's tests take `backup`, `hooks` and `trace`; the
  replaced entry names no `trace`. From #408 on the tests of the blob store take `functions`, `hooks`, `limits`
  and `trace`, and the tests of the spool take `hooks` and `trace`.
- "`cargo tree -p rusqlite -e normal,build` counts 10 crates under it on the aarch64 host", "so the lock file
  gains 8 crates with `rusqlite` itself" and "Each is licensed MIT, or MIT or Apache-2.0 (`rusqlite` and
  `libsqlite3-sys` are MIT)". Completed: the count is 13 at #408's head, with the three crates above; the lock
  file holds 101 packages where it held 98; `foldhash` is licensed Zlib; `hashlink` holds unsafe code of its own
  while each adapter keeps `forbid(unsafe_code)`; `cargo deny check` and `cargo machete` pass at the head.

## What each store keeps

Each adapter takes the data statements of its serving paths through `Connection::prepare_cached`, directly or
through a private trait `Kept` whose two methods have the shapes of `Connection::execute` and
`Connection::query_row`. A handle reuses a compiled statement while its connection's cache retains it.
Each text keeps its bytes.

- The record store keeps 50 texts: the three puts, the version read, the row read of `get` and of a fence, the
  scan, the read by delivery, the two pages by correlation, the two pages of open waits, the two pages of the
  source cursors, the two pages of `pending_of`, which the third layout step's ticket (#364) added, the pending
  summary, the clock mark's raise and read, the `meta` read, the schema read of a commit, the 24 texts that
  `records_with` builds and the 6 that `records_due` builds. `hold` sets the connection's statement cache to
  64 texts, above the 50 and above `rusqlite`'s 16.
- The blob store uses the cache for 3 texts: the probe, the upsert and the read of `get`. An adopted
  connection retains its caller's cache capacity. Below three entries the texts can evict each other;
  at zero every use compiles its statement. The read within a bound keeps the
  bound in its text, as `313-the-blob-store-port-reads-within-a-bound-and-the-trace-path.md` has it, and stays
  compiled at each use, so different bounds never evict the three texts from the default cache of 16. That
  costs one compile at each read within a bound, which the kernel makes for a stored manifest, for a tool's
  frame and for each part of a request, and the take-in never.
- The spool keeps 6 texts: the range read of a source, the two inserts of an append, the batch read, and the
  update and the delete of an acknowledgement. The covered count of an acknowledgement, which runs only in a
  file above `DRAIN`, stays compiled at each use.

Transaction statements, pragmas and the statements of an open stay compiled at each use in all three. An open
compiles none of the kept texts: the record store's open checks prepare the schema read through
`layout::holds`, which compiles it at the use, since `settle` hands the close checkpoint setting back behind
those checks and that call expires the connection's statements. A commit prepares the same text through the
cache by `layout::holds_kept`, which runs the comparison of `holds`. `layout::holds` keeps its
signature, which a landed unit case calls. An engine error of a kept statement's compile takes the step, the
phase and the class of that statement's error before this change.

## The planner stability setting

With rusqlite's cache alone most kept statements are compiled again at each use: `rusqlite` clears a
statement's bindings as it returns to the cache, and the engine then compiles again each statement whose plan
read a bound value. Each adapter therefore sets `SQLITE_DBCONFIG_ENABLE_QPSG` on through
`Connection::set_db_config`, in the one function that each connection of a handle passes ahead of its first
kept compile: `hold` in the record store, beside the close checkpoint setting; `admit` in the blob store,
behind its four checks that preserve the connection's settings; `admit` in the spool, beside its hold of the
close checkpoint. A failed call is an engine error of the open at the step "turn on the planner stability
setting". Each of the three counter cases of #408 fails with the setting off, as the builder ran it for
each store, so the cases also observe the setting.

## The quarantine

`Inner::quarantine` sets the record store's statement cache to hold none, which finalizes each kept statement;
from then on each read of the quarantined handle compiles its statement at its use, and a refused commit still
makes no engine call. This is the condition of ruling 6 of #213, which admits "Statements kept by each handle
of the record store" where "a quarantined handle drops its kept statements". The call reads the connection as
an `Option`, since `roll_back` can have taken it, and a second quarantine meets an empty cache. A handle that a
failed directory sync quarantines at its open has its fault set in `synced`, outside `Inner::quarantine`: it
has kept nothing by then, and it keeps the statements of its later reads until it drops or a read quarantines
it. A quarantined handle of the blob store keeps its statements, and a spool's handle that fails closes its
connection, which finalizes them.

## What compiles a kept statement again

The engine expires a connection's compiled statements at a call that changes one of the connection's setting
bits, at the install of an authorizer and at a schema change, and an expired statement is compiled again at its
next run. Of the three adapters' own calls only the blob store's make such a call behind a kept statement's
first compile: the hand-back of the close checkpoint setting in a handle's first put, on a handle admitted under
`Durability::Full` beside a log that held bytes, and the two calls that set that setting on a put that
quarantines the handle. The hand-back stands ahead of that put's first probe, so the probe and the upsert are
first compiled behind it, and a read that a `get` kept ahead of that put is compiled once more at the next
`get`.

## What a caller sees

- An authorizer of a connection handed to `SqliteStore::from_connection` or `FsBlobStore::adopt` is asked about
  a kept statement when the engine compiles it: at the statement's first use on the connection and where the
  engine compiles it again, at the calls above, and no longer at each use. An authorizer that changes its
  answer between two uses of a kept statement, which `adopt`'s contract excludes, is not asked again; the
  landed case `a_read_kept_ahead_of_an_authorizer_s_switch_answers_the_payload` of the blob store reads that.
  An authorizer installed behind a kept read makes the engine compile it again, so the next `get` takes its
  answer.
- Each adapter sets `SQLITE_DBCONFIG_ENABLE_QPSG` on an adopted connection, and the record store sets its
  statement cache to 64 texts.
- A cached statement uses memory until eviction, cache clearance or connection close.
- A handle of the record store that a commit or a read quarantines keeps no statement from then on.

No port's sentence or signature, no stored form, no layout step, no statement's text and no answer of a call
changes.

## What was weighed

- A cache of each adapter's own without the feature, a map from text to statement in each handle: it adds no
  crate, and it needs a statement that borrows its connection stored beside that connection, in three crates
  that forbid unsafe code. The measured form is the feature.
- Keeping the record store's `BEGIN IMMEDIATE` and `COMMIT` as the outside measurement did: they stay compiled
  at each use. In the twelve pre-merge rounds the head and the copy whose record store also keeps them
  read 3,219.5 and 3,211.1 events a second on `burst_intake` at the medians, a median paired ratio copy / head
  of 0.997, where the base read against itself in the same rounds gave paired ratios from 0.988 to 1.037. The
  medians lie 0.26 percent apart, under the 0.5 percent at which #408 has the description name a difference.
- Binding the bound of a read within a bound, or keeping each of its texts: the read stays compiled at each use,
  with its text as `313-the-blob-store-port-reads-within-a-bound-and-the-trace-path.md` has it.
- Emptying the record store's cache once at a quarantine and keeping again: a size of 0 makes every read of a
  handle that a commit or a read quarantined compile as it did before this change.
