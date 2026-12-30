# What the mutation runs of ticket 662 added
Area: Invariant tests

The entries of tickets 645, 646 and 647 call seven missed mutants of the run of 29 December 2026 limits: each changes
what the program does, and the code had no seam where a case could lay its fault. Each of the seven has a seam and a
case that fails it now. No port changes, and no function answers otherwise than before. The tool is cargo-mutants
27.1.0 under `.cargo/mutants.toml`, and the run is that at `c68eefe9b67e`. A row below is one of the seven.

**The seams.**

- `remains` stands once in `tod-store-sqlite`, for `poll` and `checkpoint`, and once in `tod-intake-spool`, for
  `run_checkpoint`, `begin` and `wait_to_retry`. It compares the elapsed time with the wait. Each caller passes the
  elapsed time that it read before, so no clock became a parameter. A shared home would add a dependency for one
  comparison, so each crate holds its own.
- `pass_together` is the gate of `race`. It takes its pause as a value, and `race` gives `std::thread::yield_now`. A
  case on one thread, with no clock, stands in for the second worker inside the pause.
- `race` asserts, ahead of the permits, that it spawned as many workers as `count`. A panic there drops the permits, and
  no worker delivers.
- `preflight_by` holds the body of `preflight` and takes the read of the log's metadata as a value. `preflight` keeps
  its signature and its callers and gives `fs::symlink_metadata`.

**The seven rows.** Each change, laid by hand where the seam puts its operator, fails the case beside it, and the
unchanged code passes that case.

| # | File | Function | The change | The seam | The case that fails it |
|---|---|---|---|---|---|
| 1 | `crates/tod-core/src/ports/destination.rs` | `race` | `replace * with /` | the assertion in `race` | the landed `a_round_with_every_spawn_delivers_through_each_worker`, by the assertion: 8 workers against a count of 0 |
| 2 | the same | `race` | `replace < with >` | `pass_together` | `the_gate_pauses_while_a_caller_is_away_and_opens_once_all_are_in`, in the file's `mod tests` |
| 3 | `crates/tod-store-sqlite/src/store.rs` | `poll` | `replace < with <=` | `remains` | `time_remains_below_the_wait_and_none_at_it_or_past_it`, in `crates/tod-store-sqlite/src/tests.rs` |
| 4 | the same | `checkpoint` | `replace < with <=` | `remains` | the same case |
| 5 | `crates/tod-intake-spool/src/lib.rs` | `run_checkpoint` | `replace < with <=` | `remains` | the landed `an_open_lock_retry_requires_time_left_after_the_wait`, through `wait_to_retry` |
| 6 | the same | `begin` | `replace < with <=` | `remains` | the same case |
| 7 | `crates/tod-store-sqlite/src/lib.rs` | `preflight` | `replace match guard !absent(&error) with false` | `preflight_by` | `a_log_whose_metadata_cannot_be_read_fails_the_preflight`, in `crates/tod-store-sqlite/src/tests.rs` |

Rows 3 and 4 are one mutant of `remains` now, and so are rows 5 and 6.

**What the three entries say of the seven.** The three files keep their bytes. Each text below is quoted as it landed,
and the line under it names the case that fails the row now.

`645-what-the-mutation-runs-of-ticket-645-added.md`:

> **The limits, 2 mutants.** Both stand in `race` of `destination.rs`, and both count as missed.
>
> - `431:31: replace * with /`: `count` is 0, so the barrier lets each worker through at once and the gate holds none.
> - `452:59: replace < with >`: `released` never exceeds `count`, so the gate holds no worker behind the barrier.

Row 1 fails `a_round_with_every_spawn_delivers_through_each_worker`. Row 2 fails
`the_gate_pauses_while_a_caller_is_away_and_opens_once_all_are_in`.

`646-what-the-mutation-runs-of-ticket-646-added.md`:

> **Limits, 3 missed rows.** No seam of the code lets a case lay the fault.
>
> | File | Function | Row | Fault | Absent seam |
> |---|---|---|---|---|
> | `lib.rs` | `preflight` | `1947:23: replace match guard !absent(&error) with false` | a file system that fails the metadata read of the log's name and of no neighbour's | a read of that name that a case can fail: `preflight` reads the metadata itself. A name too long for the log's metadata is too long for the journal's, whose error is then the answer. In a mount namespace, a FUSE mount at the log's name whose connection is closed answers `ENOTCONN` there, and the journal's name reads as absent. Both reads were run once by hand on one host, and no case holds them: they need `/dev/fuse`, which no check of the repository asks of a host |
> | `store.rs` | `poll` | `136:39: replace < with <=` | a clock reading equal to the wait | `poll` takes its wait as a value and reads the system's clock inside its handler; a wait of zero parts the builds only where two readings are equal |
> | `store.rs` | `checkpoint` | `332:54: replace < with <=` | a clock reading equal to the wait | `checkpoint` reads the system's clock at its entry and in its handler, as `poll` does |

The row of `preflight` is row 7 and fails `a_log_whose_metadata_cannot_be_read_fails_the_preflight`. Those of `poll` and
`checkpoint` are rows 3 and 4 and fail `time_remains_below_the_wait_and_none_at_it_or_past_it`.

`647-what-the-mutation-runs-of-ticket-647-added.md`:

> **The limits.** Two of the 66, each with the same fault and the same absent seam.
>
> - `1613:41: replace < with <= in run_checkpoint`, in `crates/tod-intake-spool/src/lib.rs`.
> - `2084:65: replace < with <= in begin`, in the same file.

Both are rows 5 and 6 and fail `an_open_lock_retry_requires_time_left_after_the_wait`.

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

**The three timed-out rows of `race`.** The entry of ticket 645 names three. In a run that ends a mutant's cases at the
first failure, each reads caught now:

- `431:31: replace * with +` fails `a_round_with_every_spawn_delivers_through_each_worker` by the assertion in `race`, 8
  workers against a count of 6, and no worker reaches the barrier. It reads caught in either form.
- `452:59: replace < with <=` and `replace < with ==`, now of `pass_together`, fail
  `the_gate_pauses_while_a_caller_is_away_and_opens_once_all_are_in` at once: the first pauses a second time, and the
  second not at all.

In nextest's default form, which starts no further case behind a failure and waits for those that still run, the two
rows of the gate read timed out where a round of a landed case has started, since its workers wait at the gate behind
the new case's failure, and caught where none has, so the order in which the cases start decides.

**The counts of the four files.** Those before are of the run at `c68eefe9b67e`, which stands ahead of the cases of
tickets 645 to 647 as well.

| File | Mutants | Caught | Missed | Timed out | Unviable |
|---|---|---|---|---|---|
| `tod-core/src/ports/destination.rs` | 52 | 29 | 7 | 3 | 13 |
| `tod-store-sqlite/src/store.rs` | 235 | 200 | 4 | 2 | 29 |
| `tod-store-sqlite/src/lib.rs` | 614 | 521 | 28 | 3 | 62 |
| `tod-intake-spool/src/lib.rs` | 596 | 501 | 13 | 11 | 71 |

The counts after are those of the run over the four files at this change's head, by a session that built none of the
cases, and the pull request's text takes them. Ahead of that run the builder ran the tool over the 29 mutants of the
added and changed lines, in the form that ends at the first failure: 24 are caught, 4 do not compile and 1 times out.
The one that times out is `replace && with || in run_checkpoint`, whose loop ticket 647's entry names at `1613:20`.

**The counts of the run at `c68eefe9b67e` by file.** Each row below is of that run and that commit: the files that
issues 644 to 647 name, and the line for all 88 files of the kernel's crates. These are the counts before the change
that the four descriptions of those issues name as not met. The line for all holds the 156 mutants of
`tod-kernel/src/retrieval/mod.rs` as missed, since that run built the crate without the feature of that file.

| Issue | File | Mutants | Caught | Missed | Timed out | Unviable |
|---|---|---|---|---|---|---|
| 644 | `tod-core/src/ports/record_store.rs` | 846 | 631 | 58 | 6 | 151 |
| 645 | `tod-core/src/ports/blob_store.rs` | 31 | 17 | 4 | 0 | 10 |
| 645 | `tod-core/src/ports/connector.rs` | 66 | 42 | 2 | 0 | 22 |
| 645 | `tod-core/src/ports/destination.rs` | 52 | 29 | 7 | 3 | 13 |
| 645 | `tod-core/src/ports/entropy.rs` | 24 | 16 | 1 | 0 | 7 |
| 645 | `tod-core/src/ports/intake.rs` | 58 | 30 | 5 | 0 | 23 |
| 645 | `tod-core/src/ports/memory.rs` | 18 | 9 | 8 | 0 | 1 |
| 645 | `tod-core/src/ports/model_access.rs` | 54 | 35 | 3 | 0 | 16 |
| 645 | `tod-core/src/ports/retrieval.rs` | 267 | 190 | 15 | 0 | 62 |
| 645 | `tod-core/src/ports/runner.rs` | 67 | 48 | 2 | 1 | 16 |
| 645 | `tod-core/src/ports/sandbox.rs` | 38 | 22 | 1 | 0 | 15 |
| 645 | `tod-core/src/ports/search.rs` | 11 | 7 | 3 | 0 | 1 |
| 645 | `tod-core/src/ports/task_engine.rs` | 7 | 4 | 2 | 0 | 1 |
| 646 | `tod-store-sqlite/src/layout.rs` | 54 | 42 | 2 | 2 | 8 |
| 646 | `tod-store-sqlite/src/lib.rs` | 614 | 521 | 28 | 3 | 62 |
| 646 | `tod-store-sqlite/src/rows.rs` | 199 | 178 | 10 | 0 | 11 |
| 646 | `tod-store-sqlite/src/store.rs` | 235 | 200 | 4 | 2 | 29 |
| 647 | `tod-intake-spool/src/lib.rs` | 596 | 501 | 13 | 11 | 71 |
| 647 | `tod-core/src/records/form.rs` | 112 | 89 | 5 | 1 | 17 |
| 647 | `tod-core/src/records/ids.rs` | 25 | 18 | 2 | 0 | 5 |
| 647 | `tod-core/src/retention.rs` | 23 | 12 | 4 | 0 | 7 |
| 647 | `tod-core/src/run.rs` | 24 | 18 | 1 | 0 | 5 |
| 647 | `tod-core/src/trace.rs` | 76 | 53 | 8 | 0 | 15 |
| 647 | `tod-kernel/src/connectors/mod.rs` | 107 | 76 | 2 | 0 | 29 |
| 647 | `tod-kernel/src/gate/mod.rs` | 70 | 51 | 0 | 1 | 18 |
| 647 | `tod-kernel/src/intake/mod.rs` | 108 | 87 | 0 | 4 | 17 |
| 647 | `tod-kernel/src/lib.rs` | 43 | 25 | 0 | 2 | 16 |
| 647 | `tod-kernel/src/model/provider.rs` | 45 | 37 | 1 | 0 | 7 |
| 647 | `tod-kernel/src/operator/status.rs` | 24 | 17 | 0 | 2 | 5 |
| 647 | `tod-kernel/src/tasks/mod.rs` | 193 | 134 | 0 | 3 | 56 |
| 647 | `tod-kernel/src/tasks/wake.rs` | 59 | 49 | 0 | 2 | 8 |
| 647 | `tod-kernel/src/worker/inbox.rs` | 160 | 143 | 1 | 2 | 14 |
| 647 | `xtask/src/model.rs` | 100 | 92 | 1 | 0 | 7 |
| | all 88 files | 6,193 | 4,714 | 396 | 45 | 1,038 |

**Four mutants of the retrieval consumer.** `tod-kernel/src/retrieval/mod.rs` stands behind the feature `retrieval`. A
run with that feature over its 156 mutants, at `2fc070facde4`, listed four as missed. Two cases in
`crates/tod-kernel/tests/retrieval.rs` fail them:

| Function | The change | The case that fails it |
|---|---|---|
| `Retriever::gather` | `268:21: replace && with \|\|` | `an_off_state_answers_a_subject_with_no_claim_ahead_of_the_scope_chain` |
| `Retriever::gather` | `269:21: replace && with \|\|` | the same case |
| `Retriever::gather` | `269:53: replace & with \|` | the same case |
| `Retriever::provider_part` | `454:30: replace > with >=` | `a_find_that_carries_a_candidate_is_sent_where_the_clock_reads_the_deadline` |

47 further missed mutants stand in `crates/tod-core/src/proofs.rs`, the prover's own file of harnesses, which no
ordinary build compiles, and the case
`each_lanes_harness_text_holds_its_covers_unwind_assumptions_messages_and_fixed_blocks` of `xtask` over the harness text
fails each of them.
