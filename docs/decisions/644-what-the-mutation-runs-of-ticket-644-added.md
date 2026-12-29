# What the mutation runs of ticket 644 added
Area: Invariant tests

The mutation run of 29 December 2026 at `c68eefe9b67e` listed 58 missed and 6 timed-out mutants in
`crates/tod-core/src/ports/record_store.rs`. This entry gives each of the 64 its end: 44 of the missed ones have a
case that fails them, 14 are equal builds, and the 6 timed-out ones have the loop that the change leaves open, with
an assertion ahead of the loop for three of them. No row is a limit, and no row's line had changed at this ticket's
base. The ticket adds test lines and this entry. Places are those of `c68eefe9b67e`, as the tool prints them.

**The tool and its counts.** The tool is cargo-mutants 27.1.0 with `.cargo/mutants.toml`, each mutant judged by the
tests of `tod-core`. It generates 846 mutants of the file at `c68eefe9b67e`, of which 58 are missed and 6 time out,
and 861 with this ticket's lines. The run at `8cc315be89f2` generated 861 mutants: 694 caught, 14 missed, 1 timed out
and 152 unviable. A session that built none of the cases made it, in the form that ends a mutant's cases at once at the
first failure, by `--max-fail=1:immediate`. The earlier run at the draft's head `da5eb94910ec`, by another such session,
generated 869 mutants: 700 caught, 14 missed, 3 timed out and 152 unviable. It took the default form of nextest, which
starts no further case behind a failure and waits for the cases that still run. In both runs the missed mutants are the
14 equal builds of this entry and no other, and each of the 47 rows with a case is caught. The run at `c68eefe9b67e` is
recorded for this file by its 58 missed and 6 timed-out mutants alone, so its caught and unviable counts are not stated.
Listing the generated mutants gives no verdict on them.
The cases below were each seen red over their mutants laid by hand.

**The cases, by function.** An assertion on a fixture stands inside the suite's helper and reads values that the
helper built, so it asks nothing of a store. The other cases stand in `mod tests` of the file.

- `IndexEntry::rows` (6): `an_index_entry_starts_at_the_least_key_of_its_kind` reads an entry of each of the seven
  kinds that an entry can name, and compares the least key of the six kinds that have one.
- `least_key_wins_one_delivery` (1): an assertion on the later insert's `created_at`.
- `land_paged` (7): `a_paged_fixture_refuses_a_miss_on_the_last_match_of_its_first_page` fails five, and
  `a_paged_fixture_refuses_a_miss_on_its_first_match` fails the sixth, `3573:61`, beside `3573:52` and `3573:76` of
  those five. An assertion that the writes begin and end with a match fails the seventh, `/` read as `%`.
- `correlation_fixture` (1) and `pending_events_of_a_task` (2): an assertion that the candidates at the odd places,
  and no others, hold a task, or a correlation id.
- `task_fixture` (3): the same assertion on the compartment, and one on the owner and the state of each miss.
- `longest_note` (3 missed and 3 timed out): two assertions ahead of its loop, on the bytes that a subject adds and
  on the bytes that the first subjects leave, and one behind the loop on the bytes left to the cursor key.
- `source_holds_its_rules` (1): `source_rules_reject_a_stored_cursor_that_a_read_by_key_hides`.
- `judged_pending_page` (1): `the_second_suite_catches_a_pending_page_that_repeats_its_first_row`.
- `walk_at_the_bound_passes_a_left_event` (1):
  `the_second_suite_catches_a_handled_event_in_a_later_page_of_the_largest_limit`.
- `pending_of_holds_its_rules` (10): assertions on the limit of the walk with a mark between two pages, on the event
  that it changes, on the event that lends the values and on the two changed forms fail eight.
  `the_second_suite_catches_a_stopped_handle_that_lands_a_put_of_an_event` fails the two of `5893:47`.
- `equal_read_holds_its_rules` (3): `an_equality_fixture_refuses_a_miss_on_its_first_match` and
  `an_equality_fixture_refuses_a_miss_on_its_last_match`, and an assertion that the last match's key is the greatest
  that the paged fixture keeps.
- `due_read_holds_its_rules` (2): `the_second_suite_catches_a_store_that_loses_a_wait_of_the_largest_deadline`
  requires the text of the refusal, and an assertion reads the time of the largest match.
- `due_walk_crosses_a_commit` (1): `a_due_walk_across_a_commit_catches_a_first_page_without_its_least_row` requires
  the text of the refusal.
- `moved_to` (2): `moved_to_refuses_a_task_under_a_wait_index` and `moved_to_refuses_a_wait_under_a_task_index`.

**The equal builds.** Each was compared with the unchanged build on the same two inputs. Input A is `conformance` and
`conformance_indexed` over a fresh in-memory store at clock 1,000 with runs 1 and 2. Input B is the same over a store
at clock `u64::MAX` with runs `u64::MAX - 1` and `u64::MAX`. Every one of the 14 builds makes the unchanged build's
16,494 calls on A and its 16,152 calls on B, with the same arguments, the same order and the same answers.

- `Mint::draw` (1), `1110:38: replace | with ^`: the run is shifted left by 16 bits and the draw holds 16 bits, so the
  operands share no bit, on A and on B.
- `put_under_version` (1), `1793:34: replace | with ^`: `2` and `1 << 32` share no bit, on A and on B.
- `check_guards_a_key_it_does_not_write` (1), `1851:34: replace | with ^`: `1` and `1 << 32` share no bit, on A and
  on B.
- `fence_passes_the_current_token_only` (1), `2451:24: replace | with ^`: `2` and `1 << 32` share no bit, on A and
  on B.
- `unknown_schema_version_is_invalid` (1), `4382:51: replace | with ^`: each kind's level stands below `1 << 32`, on A
  and on B.
- `State::matching` (1), `844:43: replace match guard after.kind() < kind with false`: a walk from `after` skips every
  row of an earlier kind, so it yields the rows of a walk from the kind's least key, on A and on B.
- `mixed_kinds_land_together` (1), `2100:46: replace > with >=`: the two keys of a pair differ, and the assertion
  behind the comparison refuses equal keys, on A and on B.
- `paged_read_equals_its_filter` (1), `3965:42: replace > with >=`: the compared key is a row's under another selector,
  so no match holds it, on A and on B.
- `exact_time_reads` (1), `5238:26: replace - with /`: the change adds the time `u64::MAX - 1` to the range. The
  searches step by eight from residues 0, 2 and 4, and that time has residue 6, on A and on B.
- `source_holds_its_rules` (1), `5546:64: replace < with <=`: the walk ahead of the line put the compared cursor under
  `Absent`, so no expected row holds its key, on A and on B. Over a store that lands that put on a held row, the
  expected rows hold the key twice, a walk holds it once at most, and both builds fail the same assertion.
- `source_holds_its_rules` (1), `5597:35: replace - with +`: the loop picks the stopped handle at 1 and the live one at
  any other value, so 0 and 2 pick the same handle, on A and on B.
- `pending_fixture` (1), `5760:28: replace > with >=`: the helper adds an event with a compartment of its own, so the
  fixture holds more than one, on A and on B.
- `pending_fixture` (1), `5763:47: replace && with ||`: the helper adds an event with a task and no correlation id, so
  both forms find one, on A and on B.
- `pending_of_holds_its_rules` (1), `5921:44: replace && with ||`: every event with a task is built by `claimed`, which
  gives it the compartment of a fresh scope, so the two forms of the condition find the same event, on A and on B. An
  event with no task keeps the mint's own compartment, which is that of the event to change.

**The timed-out rows.** A mutant that only times out stands as a timeout, outside the missed count, as the lead ruled
for ticket 63.

- `Transaction::is_empty` (2), `395:9` read as `false` and `395:20` with `==` read as `!=`: the change leaves open the
  loop `while self.attempt(|| self.cancel_open_waits(node))? {}` of the kernel's `cancel_task`, which commits an empty
  transaction at each turn for a task with no open wait. `invariant::i2::late_receipt_settles_after_cancel` runs that
  loop under both changes. `invariant::i3::first_settlement_wins` runs it under the first. Under the second its outcome
  rests on the order that `TOD_SEED` draws: an order that starts with the cancel, the default seed 0 among them, leaves
  the wait open and fails the case, and an order that settles the wait ahead of the cancel runs the loop.
  `conformance::record_store::in_memory` fails under both, and the run still waits for the tests in the loop.
  Both rows end at the bound in the default form of nextest, where the cases that still run are waited for, and both are
  caught in the form that ends at once at the first failure, where `395:9` fails `conformance::record_store::in_memory`
  and `395:20` fails `invariant::i3::first_settlement_wins` at seed 0.
- `longest_note` (3), `4432:30`, `4433:23` and `4433:38`: the change leaves the function's own `while` tens of thousands
  of turns, each of which adds one subject and encodes the whole note. The two assertions ahead of it end the call
  first.
- `exact_time_reads` (1), `5240:27: delete !`: the change leaves open the search for an unused time, which then steps
  through the range up to `u64::MAX - 1` for a time that a stored record holds. This row, `5282:27` at `8cc315be89f2`,
  timed out in both runs.

**What the tool generates no mutant for.** cargo-mutants 27.1.0 generates no mutant inside the arguments of a macro.
An operator inside `assert!`, `assert_eq!` or `matches!` is one that no run changes, in the suites and in the
assertions added here. This ticket's suite lines add 15 mutants, on `let` lines and on one match arm. In the manual
checks, 14 of those mutants failed a case and the deleted match arm did not compile.

The files `.cargo/mutants.toml` and `.config/nextest.toml` keep their bytes, and no skip attribute is written.
