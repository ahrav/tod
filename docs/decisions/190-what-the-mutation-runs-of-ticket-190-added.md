# What the mutation runs of ticket 190 added
Area: Invariant tests

The mutation stage of this ticket ran cargo-mutants with `.cargo/mutants.toml` over the files of `tod-core` and
`tod-store-sqlite` that the ticket changes, each mutant judged by the tests of its own package. The run figures
stand in the pull request's text. This entry records the tests the runs added, the mutants this ticket reads as
equivalent, and the mutants it leaves with the lead.

**Tests the runs added.**

- `the_form_level_is_the_highest_level_of_a_kind` requires `FORM_LEVEL` to equal the highest
  `RecordKind::level` and to read 2. Four mutants of the constant's loop give 1, and the core's own tests held
  no case on the constant.
- `Fault::TradesTheStepTimes` is a wrong store that puts a trace entry with `started_at` and `ended_at`
  exchanged, and `the_first_suite_catches_a_store_that_trades_a_step_s_two_times` requires the first suite to
  refuse it. The full fixture holds `u64::MAX - 1` and `u64::MAX`; with two equal times the suite passes that
  store.
- `a_journal_whose_metadata_cannot_be_read_fails_the_preflight` links the store file under a name of 252 bytes,
  whose journal name passes the filesystem's bound of 255: `preflight` fails at "refuse a rollback journal beside
  the store file" with the class I/O.

**Equivalent mutants.** The configuration takes no entry and no skip attribute for them, by "Report equivalent
mutants in the raw count".

- `form.rs`, the loop of `FORM_LEVEL`, `>` read as `>=`: the added case assigns `highest` the value it holds.
- `form.rs`, the loop of the compile-time assertion, `<` read as `==` or `>`: the loop then checks no kind. The
  block's value is `()` and the tree at this head passes the assertion, so the built code is the same.
- `form.rs`, `BoundedSize::finalize` read as `Ok(Default::default())`: `Record::validate_body`, the one caller
  that serializes into a `BoundedSize`, maps the finalized value to `()`.
- `|` read as `^` between operands that share no bit: `(len & 0x7f) as u8 | 0x80` in `DeliveryId::to_bytes`;
  `level.get() | 1 << 32` in `unknown_schema_version_is_invalid`, where every level is 1 or 2 by the
  compile-time assertion; and the three joins of the four one-bit open flags in `open_file`.
- `lib.rs`, `migrate`, `meta.level < layout::FORM_LEVEL` read as `<=`: `check` has refused a level above
  `FORM_LEVEL`, so the mutant adds the raise where the level equals it. There the statement's own
  `AND form_level < ?1` matches no row, and it changes none.
- `lib.rs`, `check_length`, `log > 0` read as `log >= 0`: the mutant returns `Ok` for every file of whole pages
  and reads no page count. With no log the engine counts the main file's pages, a part page as one, and its
  `lockBtree` refuses a header that counts more with `SQLITE_CORRUPT`; `check` reads the schema before
  `check_length`. So for a file of whole pages the comparison with `PRAGMA main.page_count` holds wherever it
  is reached, and the two differ only where that pragma itself fails. A case that cut one page and two pages
  from a store of 200 records read `Damaged` with code 11 at `open` and `from_connection` under the mutant too.
- `lib.rs`, `adopt`, the guard `!dir.as_os_str().is_empty()` read as `true`: the `unix` VFS names a connection's
  file by an absolute path, by the empty text or not at all. `Path::parent` of the first is not empty and of
  the second is `None`, so the guard is true wherever its arm is reached.
- `layout.rs`, `holds`, `==` read as `!=` in the `Integer` and the `Real` arm: every expected cell is one of
  `type`, `name`, `tbl_name` and `sql` of the scratch layout's catalog, text or null, so a number in the store's
  cell fails `value.data_type() != *kind` whatever the arm computes.
- `store.rs`, `records_due`, `key.kind() < kind` read as `<=`: the arm before it takes `key.kind() == kind`.

**Missed mutants left with the lead.** Four stand on lines this ticket leaves as they were and get no case here.

- `lib.rs`, `enter`, `file.permissions().mode() & 0o200` read as `|` or `^`. The engine opens a mode 0400 file
  read-only for an ordinary user, and `writable` then gives the same answer.
  `open_refuses_a_write_protected_store_file` fails under both mutants where the test binary runs as root of a
  user namespace, and passes as an ordinary user, which is how the gate runs it.
- `lib.rs`, `open_file`, `|` read as `&` before `SQLITE_OPEN_PRIVATE_CACHE`: the handle then opens without the
  no-mutex and the private-cache flag. A case needs a process that turned the engine's shared cache on.
- `store.rs`, `Inner::idle`, the guard `connection.is_autocommit()` read as `true`. Each caller this step read
  reaches `idle` behind `settle`, which rolls an open transaction back or closes the connection; the step did
  not prove that for every path.

The missed mutants in the code of the two record store suites, on lines this ticket leaves as they were, stay
with the lead, where "What the mutation runs of ticket 70 added" left them.

**Timeouts.** A mutant that only times out stands as a timeout, outside the missed count, as that entry states.
