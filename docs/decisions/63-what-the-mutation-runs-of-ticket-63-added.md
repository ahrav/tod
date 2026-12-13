# What the mutation runs of ticket 63 added
Area: Invariant tests

cargo-mutants 27.1.0 ran with `.cargo/mutants.toml` over `tod-kernel` whole and over the two files of `tod-core`
that the ticket changes, `src/ports/record_store.rs` and `src/records/day_one.rs`, on an aarch64 host. Each
mutant is judged by the tests of its own package under nextest.

**`tod-kernel`, 399 mutants.** Before: 253 caught, 9 missed, 7 timed out, 130 unviable. After: 262 caught, 0
missed, 7 timed out, 130 unviable. The nine stood on lines the ticket leaves as they were.

- `protected_check`, the walk of `OwnerLinkTo` that counts no link (`<` read as `==` or `<=`, `||` read as
  `&&`). `finish_names_first_failing_stage` gains three rows. A walk shorter than one page is read once. A walk
  of exactly one page is read a second time and the finish commits. Where a peer's commit between the two pages
  leaves exactly one page and every committed state fails `ProtectedCheck`, the finish fails it too.
- `plan_leased`, `>` read as `>=` at the transaction bound. A finish whose transaction holds exactly
  `TRANSACTION_BOUND` guards and puts commits, and reads the scope row as often as a finish one entry below the
  bound.
- `plan_leased`, `&&` read as `||` where a park meets an open wait of its task. A park lists the completion of
  the wait it names; a peer stores that wait `Open` between the park's read of the wait's key and its read of the
  task's open waits. The first commit conflicts on `Key::Wait`, and the next plan answers `IllegalTransition`.
  The mutant adds a check of the key the transaction also puts, and the store answers `Invalid`.
- `read_part`, the compartment guard of an event part and of an entry part. The acceptance case of the package
  `tod` catches the four; `a_part_is_read_in_the_requests_compartment_alone` catches them in the kernel's own
  tests, so a run that tests the mutant's package alone reports none of them.

**The seven timeouts.** Each mutant changes the test that ends a paging or draining loop: `visit_rows` (`<` read
as `==` or `>`), `completion_of` (`<` read as `==` or `>`, `||` read as `&&`) and `intake` (`==` read as `!=`,
`||` read as `&&`). The loop then reads empty pages or empty chunks without end, and the cases that reach it run
until the 20 second limit of the run, where the suite takes 3 seconds. Four of the seven also fail an assertion
of another case in the same run; three end by the limit alone. A timeout stands as a timeout in the count.

**`tod-core`, the two files, 642 mutants.** Before: 403 caught, 100 missed, 6 timed out, 133 unviable. After: 407
caught, 96 missed, 6 timed out, 133 unviable.

- Four stood in `states_the_fixtures_leave_out`, the fixture the ticket changes: the `Task` arm deleted, and the
  fields `state`, `exposed` and `read_private` deleted from its task. Three wrong stores,
  `Fault::TaskKeepsItsFirst` over `Kept::State`, `Kept::Exposed` and `Kept::ReadPrivate`, keep one field of a
  held task at its first value, and the first suite refuses each at that fixture.
- Ten are equivalent. Five delete one arm of `IndexEntry::rows`, which gives `State::matching` the least key
  of the entry's kind as the start of its walk. With no start the walk begins at the store's first key, and
  `skip_while` drops every key of an earlier kind, so `matching` yields the same rows in the same order. Five
  read `|` as `^` between operands that share no bit: `Mint::draw` joins a run shifted left by 16 bits with a
  `u16` count of draws, and four fixtures join 1 or 2 with `1 << 32` (`put_under_version`,
  `check_guards_a_key_it_does_not_write`, `fence_passes_the_current_token_only`,
  `unknown_schema_version_is_invalid`, where `SchemaVersion::INITIAL` is 1).
- Eighty-six stand in the code of the two record store suites, between `conformance` and the file's test
  module, on lines the ticket leaves as they were. They sit in the functions that mint a suite's rows and
  compute a fixture's bounds, where a mutant changes what a suite puts and a wrong store that the changed suite
  passes would catch it. This ticket diagnosed none of them one by one. They went to the lead with the six
  timeouts, which stand in `Transaction::is_empty`, `longest_note` and `exact_time_reads`.

The file `.cargo/mutants.toml` keeps the test tool alone, and no skip attribute is written.
