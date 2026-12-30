# What the mutation runs of ticket 662 added
Area: Invariant tests

The mutation run of 29 December 2026 missed seven mutants that change what the program does, and the entries of tickets
645, 646 and 647 call them limits, since the code had no seam where a case could lay the fault. Each of the seven has a
seam now and a case that fails under it. No port changes, and no function answers otherwise than before. The tool is
cargo-mutants 27.1.0 under `.cargo/mutants.toml`, and the run is that at `c68eefe9b67e`. Rows 1 to 7 are the seven.

**The seams.**

- `remains` compares an elapsed time with a wait. It stands once in `tod-store-sqlite`, for `poll` and `checkpoint`,
  and once in `tod-intake-spool`, for `run_checkpoint`, `begin` and `wait_to_retry`. Each caller reads the elapsed
  time where it did before and passes the value, so no clock became a parameter. Each crate holds its own: for one
  comparison a shared home would be a third crate to depend on, or a helper of two adapters in the public surface of
  `tod-core`. The cases judge the comparison itself: none reads an elapsed time equal to the wait where `poll`,
  `checkpoint`, `run_checkpoint` or `begin` calls it, since each of the four reads the system's clock.
- `pass_together` is the gate of `race`. It takes its pause as a value, and `race` gives `std::thread::yield_now`. A
  case on one thread, with no clock, stands in for the absent workers inside the pause. It reads the gate for two
  callers, as the ticket states it, and for three, since a gate that pauses once and does not loop passes with two.
  Behind the gate each worker asserts that `released` reads `count`, so a `race` that leaves the gate out fails
  `a_round_with_every_spawn_delivers_through_each_worker`. A smaller count fails there only where a worker leaves the
  gate ahead of another's arrival: no case judges that argument in every schedule, and the tool makes no mutant of it.
- `race` asserts, before it sends a permit, that it spawned as many workers as `count`. A panic there drops the permits,
  and no worker delivers.
- `preflight_by` holds the body of `preflight` and takes the read of the log's metadata as a value. `preflight` keeps
  its signature and its callers and gives `fs::symlink_metadata`.

**The seven rows.** Each change was laid by hand where the seam puts its operator. The case beside it fails under the
change and passes on the unchanged code. The session that made the run of the counts after laid the seven too, and that
run reads the five mutants behind them as caught, each by the case beside it. The landed case of row 1 stands in the
`mod tests` of `destination.rs`, and that of rows 5 and 6 in `crates/tod-intake-spool/src/tests.rs`.

| # | File | Function | The change | The seam | The case that fails under it |
|---|---|---|---|---|---|
| 1 | `crates/tod-core/src/ports/destination.rs` | `race` | `replace * with /` | the assertion in `race` | the landed `a_round_with_every_spawn_delivers_through_each_worker`, by the assertion: 8 workers against a count of 0 |
| 2 | the same | `race` | `replace < with >` | `pass_together` | `the_gate_pauses_while_a_caller_is_away_and_opens_once_all_are_in`, in the file's `mod tests` |
| 3 | `crates/tod-store-sqlite/src/store.rs` | `poll` | `replace < with <=` | `remains` | `time_remains_below_the_wait_and_none_at_it_or_past_it`, in `crates/tod-store-sqlite/src/tests.rs` |
| 4 | the same | `checkpoint` | `replace < with <=` | `remains` | the same case |
| 5 | `crates/tod-intake-spool/src/lib.rs` | `run_checkpoint` | `replace < with <=` | `remains` | the landed `an_open_lock_retry_requires_time_left_after_the_wait`, through `wait_to_retry` |
| 6 | the same | `begin` | `replace < with <=` | `remains` | the same case |
| 7 | `crates/tod-store-sqlite/src/lib.rs` | `preflight` | `replace match guard !absent(&error) with false` | `preflight_by` | `a_log_whose_metadata_cannot_be_read_fails_the_preflight`, in `crates/tod-store-sqlite/src/tests.rs` |

**What the three entries say of the seven.** The three files keep their bytes. Each text below is quoted as it landed,
and the line under it names the case that fails under the row now. Neither the hook in a worker that the entry of ticket
645 names nor the clock that the other two name was added: the assertion and `pass_together` judge `race`, and `remains`
judges the comparison. The places of ticket 645's entry are of `c68eefe9b67e`, those of the other two of `aa7b66c22`.

`645-what-the-mutation-runs-of-ticket-645-added.md`:

> **The limits, 2 mutants.** Both stand in `race` of `destination.rs`, and both count as missed. The two builds return the
> same receipts and admit the same orders of the eight deliveries. The fault in each is a schedule that starts one
> delivery ahead of the others' release. The absent seam is a hook in a worker between `barrier.wait()` and
> `released.fetch_add`: with one worker held there, `released` stays at 7 or below, so in the code no worker enters
> `deliver`, and under either mutant another worker can. The code has no such hook today. The hook `spawning` runs ahead of
> every permit and orders no delivery, and a handle's `deliver` stands behind the gate and is reached by every worker in
> each build. So the two builds differ by the chance of an overlap, which no made schedule of the suite parts.
>
> - `431:31: replace * with /`: `count` is 0, so the barrier lets each worker through at once and the gate holds none.
> - `452:59: replace < with >`: `released` never exceeds `count`, so the gate holds no worker behind the barrier.

`a_round_with_every_spawn_delivers_through_each_worker` fails under the first, row 1.
`the_gate_pauses_while_a_caller_is_away_and_opens_once_all_are_in` fails under the second, row 2.

`646-what-the-mutation-runs-of-ticket-646-added.md`:

> **Limits, 3 missed rows.** No seam of the code lets a case lay the fault.
>
> | File | Function | Row | Fault | Absent seam |
> |---|---|---|---|---|
> | `lib.rs` | `preflight` | `1947:23: replace match guard !absent(&error) with false` | a file system that fails the metadata read of the log's name and of no neighbour's | a read of that name that a case can fail: `preflight` reads the metadata itself. A name too long for the log's metadata is too long for the journal's, whose error is then the answer. In a mount namespace, a FUSE mount at the log's name whose connection is closed answers `ENOTCONN` there, and the journal's name reads as absent. Both reads were run once by hand on one host, and no case holds them: they need `/dev/fuse`, which no check of the repository asks of a host |
> | `store.rs` | `poll` | `136:39: replace < with <=` | a clock reading equal to the wait | `poll` takes its wait as a value and reads the system's clock inside its handler; a wait of zero parts the builds only where two readings are equal |
> | `store.rs` | `checkpoint` | `332:54: replace < with <=` | a clock reading equal to the wait | `checkpoint` reads the system's clock at its entry and in its handler, as `poll` does |

`a_log_whose_metadata_cannot_be_read_fails_the_preflight` fails under the row of `preflight`, row 7.
`time_remains_below_the_wait_and_none_at_it_or_past_it` fails under those of `poll` and `checkpoint`, rows 3 and 4.

`647-what-the-mutation-runs-of-ticket-647-added.md`:

> **The limits.** Two of the 66, each with the same fault and the same absent seam.
>
> - `1613:41: replace < with <= in run_checkpoint`, in `crates/tod-intake-spool/src/lib.rs`.
> - `2084:65: replace < with <= in begin`, in the same file.
>
> The fault is a clock reading equal to the busy timeout, to the nanosecond: there the mutant waits one `STEP` more. The
> absent seam is a clock. Each function reads the system's clock inside its body, by `Instant::now` and `elapsed`, where
> `until` of the same file takes its clock as a value.

`an_open_lock_retry_requires_time_left_after_the_wait` fails under both, rows 5 and 6.

Five more sentences of the three entries count limits and name no row: the openings of tickets 645 and 647, and one
sentence of "The counts" or "Counts" in each of the three. They report finished runs and stay true of those runs.

**Rows of the three entries that the tool prints otherwise now.** Of the rows that the three entries name, a seam
changes the function or the printed text of eleven. A place on the left is that of the entry.

| Entry | Row there | Row now |
|---|---|---|
| 645 | `452:59: replace < with > in race` | `replace < with > in pass_together` |
| 645 | `452:59: replace < with <= in race` | `replace < with <= in pass_together` |
| 645 | `452:59: replace < with == in race` | `replace < with == in pass_together` |
| 646 | `lib.rs:1946:20: replace match guard log.is_file() with true in preflight` | the same change `in preflight_by` |
| 646 | `lib.rs:1947:23: replace match guard !absent(&error) with false in preflight` | the same change `in preflight_by` |
| 646 | `store.rs:136:39: replace < with <= in poll` and `332:54: replace < with <= in checkpoint` | `replace < with <= in remains` of `store.rs` |
| 647 | `1613:41: replace < with <= in run_checkpoint` and `2084:65: replace < with <= in begin` | `replace < with <= in remains` of the spool |
| 647 | `1613:41: replace < with > in run_checkpoint` | `replace < with > in remains` of the spool |
| 647 | `2084:31: replace match guard busy(&error) && started.elapsed() < timeout with true in begin` | `replace match guard busy(&error) && remains(started.elapsed(), timeout) with true in begin` |

**The three timed-out rows of `race`.** The entry of ticket 645 names three, and two forms of a run read them. The
builder of the seams ran both over `destination.rs` as `ce0f71493210` holds it, ahead of the gate's row for three
callers. In the form that ends a mutant's cases at the first failure, `--max-fail=1:immediate --test-threads=8`, each
reads caught, and each fails the same case when it is laid by hand over the code as it stands here:

- `431:31: replace * with +`: `a_round_with_every_spawn_delivers_through_each_worker` fails by the assertion in `race`,
  8 workers against a count of 6, and no worker reaches the barrier.
- `452:59: replace < with <=` and `replace < with ==`, now of `pass_together`:
  `the_gate_pauses_while_a_caller_is_away_and_opens_once_all_are_in` fails at once, since the first pauses a second time
  and the second not at all.

In nextest's default form, which starts no further case behind a failure and waits for those that still run, both rows
of the gate still read timed out in that builder's run, since a landed round that has started waits at the gate behind
the new case's failure, and which case starts first decides.

**The counts of the four files, before and after.** Those before are of the run at `c68eefe9b67e`, which stands ahead
of the cases of tickets 645 to 647 as well. Those after are of one run at `fe3bfd6f2da0`, on Linux on aarch64 with
glibc, over the four whole files, by a session that built none of the cases. Its form ends a mutant's cases at the first
failure: `cargo mutants --no-shuffle -vV --jobserver=false --jobs 4 --minimum-test-timeout 60`, then
`-- --max-fail=1:immediate --test-threads=8`. It took 115 minutes and was not repeated. `destination.rs` changed behind
that commit, by the assertion behind the gate and the gate's row for three callers. The tool read it again at
`cd61137e9278` and gave the same five numbers. The three production files keep their bytes since `fe3bfd6f2da0`, and
their crates gained cases alone, so the counts stand for them. The cases and the lines that landed between the two runs
move the counts too, so the difference is not this change's alone.

| File | | Commit | Mutants | Caught | Missed | Timed out | Unviable |
|---|---|---|---|---|---|---|---|
| `crates/tod-core/src/ports/destination.rs` | before | `c68eefe9b67e` | 52 | 29 | 7 | 3 | 13 |
| | after | `fe3bfd6f2da0` and `cd61137e9278` | 53 | 38 | 2 | 0 | 13 |
| `crates/tod-store-sqlite/src/store.rs` | before | `c68eefe9b67e` | 235 | 200 | 4 | 2 | 29 |
| | after | `fe3bfd6f2da0` | 233 | 203 | 1 | 0 | 29 |
| `crates/tod-store-sqlite/src/lib.rs` | before | `c68eefe9b67e` | 614 | 521 | 28 | 3 | 62 |
| | after | `fe3bfd6f2da0` | 696 | 615 | 13 | 5 | 63 |
| `crates/tod-intake-spool/src/lib.rs` | before | `c68eefe9b67e` | 596 | 501 | 13 | 11 | 71 |
| | after | `fe3bfd6f2da0` | 812 | 713 | 12 | 5 | 82 |

The builder's own run over `destination.rs` at `ce0f71493210` gave the same five numbers as the two runs after. In the
form above both `<=` and `==` of the gate read caught.

**What is left, 28 missed and 10 timed out.** None of the seven is among them. Each missed mutant is an equal build that
one of the three entries names, and no other mutant is missed. The place on the left is that of `fe3bfd6f2da0`, the one
on the right that of the entry.

| File | Missed | Function | Count | The entry's row |
|---|---|---|---|---|
| `destination.rs` | `189:49`, `312:49`: `\|` as `^` | `conformance`, `conformance_shared` | 2 | 645, the same places |
| `store.rs` | `1088:43`: `<` as `<=` | `records_due` | 1 | 646, `1084:43` |
| the record store's `lib.rs` | `725:26`: the guard as `true` | `SqliteStore::adopt` | 1 | 646, `723:26` |
| the same | `2047:9`, `2048:9`, `2049:9`: `\|` as `^` | `open_file` | 3 | 646, `1990:9`, `1991:9`, `1992:9` |
| the same | `132:12`, `139:11`, `141:14`, `152:12`: `\|` as `^` | `READ_FLAGS` | 4 | 646, `130:12`, `137:11`, `139:14`, `150:12` |
| the same | `139:11`, `141:14`, `152:12`: `\|` as `&` | `READ_FLAGS` | 3 | 646, `137:11`, `139:14`, `150:12` |
| the same | `2161:52`: `-` as `+` and as `/` | `migration_page_limit` | 2 | 646, `2104:52` |
| the spool's `lib.rs` | `955:21`, `956:21`: `\|` as `^` | `IntakeSpool::admit_as` | 2 | 647, the same places |
| the same | `2211:51`: `\|` as `^` | `connect` | 1 | 647, `2194:51` |
| the same | `2520:38`, `2553:30`, `2553:65`: `\|` as `^` | `quiescent` | 3 | 647, `2503:38`, `2536:30`, `2536:65` |
| the same | `2545:29`: `\|\|` as `&&` | `quiescent` | 1 | 647, `2528:29` |
| the same | `120:12`, `126:12`: `\|` as `^`, and `126:12`: `\|` as `&` | `READ_FLAGS` | 3 | 647, the same places |
| the same | `1944:49`: `\|` as `^` | `told` | 1 | 647, `1938:49` |
| the same | `1952:45`: `\|` as `^` | `varint` | 1 | 647, `1946:45` |

| File | Timed out | Function | Count | Where its loop is named |
|---|---|---|---|---|
| the record store's `lib.rs` | `1470:23`: `-` as `/` | `not_as_written` | 1 | 646, `1430:23` |
| the same | `1483:14`: `<` as `<=` | `past_zeros` | 1 | the entry of ticket 657, "What stays" |
| the same | `1525:14`: `<` as `<=` and as `==` | `later_commit` | 2 | the same |
| the same | `1520:39`: `*` as `/` | `later_commit` | 1 | below |
| the spool's `lib.rs` | `1619:20`: `&&` as `\|\|` | `run_checkpoint` | 1 | 647, `1613:20` |
| the same | `1876:16`: `<` as `<=` and as `==` | `walk` | 2 | 647, `1870:16` |
| the same | `1996:23`: `-` as `/` | `not_as_written` | 1 | 647, `1990:23` |
| the same | `2663:46`: the guard as `true` | `until` | 1 | 647, `2646:46` |

`1520:39: replace * with /` in `later_commit` of the record store has its loop in no landed entry, and this change does
not touch its line: where a page has 4,096 bytes the span is 0, so each turn of the piece loop reads no byte and stays
in place, and four cases fail under it by an assertion of their own where every case runs. Five of the caught ones end
by a refused allocation or by the memory bound and by no assertion: the spool's `1829:14` and `2017:14`, and the record
store's `1520:23`, `1603:23` and `1873:23`.

Three more timed-out mutants have their loop in no landed entry:

- `crates/tod-kernel/src/router/mod.rs` `41:28`, `>` as `<` in `bind_events`: with no event the outer loop holds at a
  length of 0 and plans the empty group again.
- `crates/tod-store-sqlite/src/trees.rs` `439:39`, `/` as `%` in `seek`: the middle of the search is 0 or 1, so the low
  end never passes 2, and the loop holds where three or more cells stand and the first two lie below the key.
- `crates/tod-store-sqlite/src/trees.rs` `441:26`, `+` as `*` in `seek`: the low end becomes the middle, so with one
  cell left, and that cell below the key, it stays.

These three and `1520:39` are the four that a run over the whole workspace read as timed out with no loop named, and not
four of the run over this ticket's four files, which lists `1520:39` alone of them; no case is owed for a loop that the
bound of the run ends.

**The counts of the run at `c68eefe9b67e` by file.** Each row below is of that run and that commit: the files that
issues 644 to 647 name, and the line for all 88 files of the kernel's crates. The descriptions of the pull requests of
those four issues name the counts before as not met, and the four entries call them not stated: these are those
counts. By the lead's ruling beside the ticket's text the table stands here, once for the repository. The line for all
holds the 156 mutants of `crates/tod-kernel/src/retrieval/mod.rs` as missed, since that run built the crate without the
feature of that file.

| Issue | File | Mutants | Caught | Missed | Timed out | Unviable |
|---|---|---|---|---|---|---|
| 644 | `crates/tod-core/src/ports/record_store.rs` | 846 | 631 | 58 | 6 | 151 |
| 645 | `crates/tod-core/src/ports/blob_store.rs` | 31 | 17 | 4 | 0 | 10 |
| 645 | `crates/tod-core/src/ports/connector.rs` | 66 | 42 | 2 | 0 | 22 |
| 645 | `crates/tod-core/src/ports/destination.rs` | 52 | 29 | 7 | 3 | 13 |
| 645 | `crates/tod-core/src/ports/entropy.rs` | 24 | 16 | 1 | 0 | 7 |
| 645 | `crates/tod-core/src/ports/intake.rs` | 58 | 30 | 5 | 0 | 23 |
| 645 | `crates/tod-core/src/ports/memory.rs` | 18 | 9 | 8 | 0 | 1 |
| 645 | `crates/tod-core/src/ports/model_access.rs` | 54 | 35 | 3 | 0 | 16 |
| 645 | `crates/tod-core/src/ports/retrieval.rs` | 267 | 190 | 15 | 0 | 62 |
| 645 | `crates/tod-core/src/ports/runner.rs` | 67 | 48 | 2 | 1 | 16 |
| 645 | `crates/tod-core/src/ports/sandbox.rs` | 38 | 22 | 1 | 0 | 15 |
| 645 | `crates/tod-core/src/ports/search.rs` | 11 | 7 | 3 | 0 | 1 |
| 645 | `crates/tod-core/src/ports/task_engine.rs` | 7 | 4 | 2 | 0 | 1 |
| 646 | `crates/tod-store-sqlite/src/layout.rs` | 54 | 42 | 2 | 2 | 8 |
| 646 | `crates/tod-store-sqlite/src/lib.rs` | 614 | 521 | 28 | 3 | 62 |
| 646 | `crates/tod-store-sqlite/src/rows.rs` | 199 | 178 | 10 | 0 | 11 |
| 646 | `crates/tod-store-sqlite/src/store.rs` | 235 | 200 | 4 | 2 | 29 |
| 647 | `crates/tod-intake-spool/src/lib.rs` | 596 | 501 | 13 | 11 | 71 |
| 647 | `crates/tod-core/src/records/form.rs` | 112 | 89 | 5 | 1 | 17 |
| 647 | `crates/tod-core/src/records/ids.rs` | 25 | 18 | 2 | 0 | 5 |
| 647 | `crates/tod-core/src/retention.rs` | 23 | 12 | 4 | 0 | 7 |
| 647 | `crates/tod-core/src/run.rs` | 24 | 18 | 1 | 0 | 5 |
| 647 | `crates/tod-core/src/trace.rs` | 76 | 53 | 8 | 0 | 15 |
| 647 | `crates/tod-kernel/src/connectors/mod.rs` | 107 | 76 | 2 | 0 | 29 |
| 647 | `crates/tod-kernel/src/gate/mod.rs` | 70 | 51 | 0 | 1 | 18 |
| 647 | `crates/tod-kernel/src/intake/mod.rs` | 108 | 87 | 0 | 4 | 17 |
| 647 | `crates/tod-kernel/src/lib.rs` | 43 | 25 | 0 | 2 | 16 |
| 647 | `crates/tod-kernel/src/model/provider.rs` | 45 | 37 | 1 | 0 | 7 |
| 647 | `crates/tod-kernel/src/operator/status.rs` | 24 | 17 | 0 | 2 | 5 |
| 647 | `crates/tod-kernel/src/tasks/mod.rs` | 193 | 134 | 0 | 3 | 56 |
| 647 | `crates/tod-kernel/src/tasks/wake.rs` | 59 | 49 | 0 | 2 | 8 |
| 647 | `crates/tod-kernel/src/worker/inbox.rs` | 160 | 143 | 1 | 2 | 14 |
| 647 | `crates/xtask/src/model.rs` | 100 | 92 | 1 | 0 | 7 |
| | all 88 files | 6,193 | 4,714 | 396 | 45 | 1,038 |

**Four mutants of the retrieval consumer.** `crates/tod-kernel/src/retrieval/mod.rs` stands behind the feature
`retrieval`. A run with that feature over its 156 mutants, at `2fc070facde4`, listed four as missed. Two cases in
`crates/tod-kernel/tests/retrieval.rs` fail under them. None of the seven rows fails either case. They ride with ticket
662 by the lead's ruling of 30 December 2026 beside its text: the files of the kernel that no mutation run had read were
read in that night, and these four of their missed mutants have an input. By the same ruling that test file joins the
files that the ticket may change, the lines of the two cases stand beside its bound of 60 new test lines and not in it,
and this entry names the four and the 47 below. This change's builders made the run at the base and laid each change
below by hand over the cases as they stand here. The run over the four files of the seven rows does not judge them.

| Function | The change | The case that fails under it |
|---|---|---|
| `Retriever::gather` | `268:21: replace && with \|\|` | `an_off_state_answers_a_subject_with_no_claim_ahead_of_the_scope_chain` |
| `Retriever::gather` | `269:21: replace && with \|\|` | the same case |
| `Retriever::gather` | `269:53: replace & with \|` | the same case |
| `Retriever::provider_part` | `454:30: replace > with >=` | `a_find_that_carries_a_candidate_is_sent_where_the_clock_reads_the_deadline` |

47 further ones of the 396 missed mutants stand in `crates/tod-core/src/proofs.rs`, the prover's own file of
harnesses, which no ordinary build compiles. A run under `.cargo/mutants.toml` judges them by the cases of `tod-core`,
which never build that file, so it lists them as missed. In the builder's run with the cases of `xtask` as their judge,
the case `each_lanes_harness_text_holds_its_covers_unwind_assumptions_messages_and_fixed_blocks` fails under each of
them: it reads the harnesses as text and runs no proof.

In `crates/tod-sim/tests/acceptance_p9_report.rs` the reports of package 9 hold no carriage return in any case that
reads their lines by `str::lines`, by the clause "Quoted lines are compared byte for byte" of issue 511.
