# What the mutation runs of ticket 645 added
Area: Invariant tests

The mutation run of 29 December 2026 over the kernel's crates, at `c68eefe9b67e`, left 53 missed mutants and 4
timed-out ones in twelve port files under `crates/tod-core/src/ports/`. The run used cargo-mutants 27.1.0 with
`.cargo/mutants.toml`, each mutant judged by the tests of `tod-core`. This entry gives each of the 57 its end: 32 have
a case, 19 are equal builds, 2 are stated limits, and the 4 timed-out ones have the sentence of their loop. A row
reads `line:column: change`, as the tool prints it at that commit. All 57 rows stood at this ticket's base
`aa7b66c22500`, where the twelve files have the bytes of the run's commit. The record store's port has a ticket of
its own.

**The cases, 32 mutants.** Each case fails on a build with its mutant laid and passes on the code. The integration
cases stand in `crates/tod-core/tests/conformance.rs` and `conformance_controls.rs`. The unit cases stand in each
port file's `mod tests`, including the case that sets the private call counter at its boundary.

- `BlobStore::get_within`, `51:28` with the guard as `true` and `51:47` as `>=`:
  `the_default_bounded_read_gives_the_bytes_from_a_bound_of_their_length_on` reads four bytes within 3, 4 and 5 through
  an adapter that takes the default body.
- `conformance` of `blob_store.rs`, `179:28` as `*`:
  `suite_refuses_a_blob_one_byte_under_the_bound_read_as_longer`.
- `conformance` of `connector.rs`, `350:35` as `/`:
  `suite_stages_its_last_clock_at_the_largest_time_under_the_largest_run`. `403:68` as `<=`:
  `suite_refuses_a_part_that_holds_the_point_at_its_windows_end`.
- `conformance_shared` of `destination.rs`, `320:50` as `*`: `shared_suite_draws_its_first_finding_from_its_run` compares
  the first id sent with an id derived from literal draws. `374:31` as `+` and as `/`:
  `shared_suite_counts_the_deliveries_of_a_refused_race` requires the count 8 in the refusal's text.
- `suite_arrivals` of `intake.rs`, `466:42` as `>>`, `466:49` as `&`, `471:14` as `!=` and `482:21` as `!=`:
  `conformance` compares the ids of the first five deliveries it built with `run` times 65,536 plus each draw, ahead of
  its first push. It compares subjects, correlation and task separately. The case `conformance::intake::in_memory`
  fails at that comparison. Every row of `suite_arrivals` stands 26 lines lower, including `466:49` as `^`.
- `conformance` of `memory.rs`, `61:32` as `>>`, `68:39` as `&` and `69:40` as `&`: the suite compares its run id and its
  event id in the same way, and `conformance::memory::in_memory` fails there. Behind this change every row of
  `memory.rs` stands 2 lines lower. Both comparisons read values that the suite built, and they hold for every `run`:
  the largest id, `run` = 2^64 - 1 with the draw 11, stays under 2^80.
- The debug texts of `Content`, `Hit`, `Served` and `Reply` in `retrieval.rs`, `62:9`, `215:9`, `258:9` and `275:9`, each
  as an empty text: `each_debug_text_names_its_type_or_variant_and_the_fields_it_shows` states each text whole.
- `Binding::version`, `149:9` as `1`: `a_binding_states_the_version_it_was_made_at`.
- `InMemoryRetrieval::delete`, `397:23` as `*=` and as `-=`, and `State::read`, `655:23` as `>=`:
  `a_lag_that_omits_a_delete_serves_the_write_before_it_as_behind`.
- `Play::step`, `1023:35` as `||`: `suite_refuses_a_call_step_that_lacks_its_rule_or_its_expectation` takes the rule and
  then the expectation from a Bind, a Find and a Read step.
- `Play::call`, `1052:44` as `>>`: `suite_draws_each_call_id_from_its_case_and_the_calls_ordinal` reads the ids in the
  provider's log. For `1052:51` as `^`, `playback_keeps_the_case_bits_when_the_call_ordinal_reaches_bit_32`
  sets the count to `2^32 - 1` at place 1, then makes one call. The code gives `2^32`; the mutant gives 0.
  The case count is bounded, but the number of steps per case is not. At call `2^32 + 1` the unchanged suite
  reuses the first request ID of case 1. The ignored test
  `playback_uses_each_request_id_once_even_after_the_call_ordinal_reaches_bit_32` reproduces that separate defect.
  By scope item 8 of the ticket, the reuse, at line 1052 of `crates/tod-core/src/ports/retrieval.rs`, is a defect of
  landed code and becomes a ticket of its own, and the test stays ignored until that ticket makes it a case that runs.
- `freshness_view`, `1493:5` as `None`, and `cover_view`, `1514:5` as `None`:
  `suite_refuses_a_view_that_holds_a_fixtures_token` plants the token in a `Behind` view and in a `Current` view, once in
  the cover of a Find and once in the content of a Read; the `Current` view of the Find stands under a `Part` cover.
- `Rule::sentence`, `1872:13` as `""` and as `"xyzzy"`: `each_row_of_the_contracts_rule_table_gives_its_rules_sentence`
  compares the sentence of each of the 24 rule words with the table in `fixtures/retrieval/v1/README.md`, and
  `suite_states_the_broken_rules_sentence_in_its_refusal` spells one sentence as a literal in the suite's refusal.
- `conformance` of `search.rs`, `61:32` as `>>`: `suite_indexes_each_text_under_ids_drawn_from_its_run`.
- `conformance` of `task_engine.rs`, `53:32` as `>>`: `suite_leaves_each_task_held_by_a_worker_drawn_from_its_run`.

**The equal builds, 19 mutants.** Each reads `|` as `^` between a value shifted left and a draw that fits under the
shift, so the operands share no bit and the two operators give one value. The configuration takes no entry and no
skip attribute for them, by "Report equivalent mutants in the raw count". Both builds of each row were compared on
two inputs. What each function sent to a recording adapter, or drew, was written down and sorted, and the two texts were
equal byte for byte. For a suite the inputs are the runs 1 and 2^64 - 1.

| File | Function | Count | Mutants | Reason |
|---|---|---|---|---|
| `blob_store.rs` | `conformance` | 1 | `121:44` | the run is shifted by 16 bits, and the draw is a `u16` |
| `destination.rs` | `conformance` | 1 | `189:49` | the run is shifted by 16 bits, and the draw is a `u16` |
| `destination.rs` | `conformance_shared` | 1 | `312:49` | the run is shifted by 16 bits, and the draw is a `u16` |
| `intake.rs` | `suite_arrivals` | 1 | `466:49` | the run is shifted by 16 bits, and the draw is a `u16` |
| `memory.rs` | `conformance` | 5 | `64:53`, `65:72`, `67:50`, `68:39`, `69:40` | the run is shifted by 16 bits, and the draws are 1 to 11 |
| `model_access.rs` | `conformance_calls` | 1 | `537:80` | the run is shifted by 16 bits, and the draws are `0x8000` to `0x8002` |
| `model_access.rs` | `conformance_offsets` | 1 | `629:84` | the run is shifted by 16 bits, and the draws are `0x8100` to `0x8105` |
| `model_access.rs` | `conformance_forward` | 1 | `657:80` | the run is shifted by 16 bits, and the draws are `0x8200` to `0x8203` |
| `runner.rs` | `conformance_polls` | 1 | `624:80` | the run is shifted by 16 bits, and the draws are `0x4000` to `0x4008` |
| `runner.rs` | `submits_once` | 1 | `1071:37` | the run is shifted by 16 bits, and the draws are 0 to 3 |
| `sandbox.rs` | `conformance_recovery` | 1 | `472:80` | the sentence of ticket 81's entry, which holds at the base |
| `search.rs` | `conformance` | 2 | `63:81`, `65:68` | the run is shifted by 16 bits, and the draws are 1 to 6 |
| `task_engine.rs` | `conformance` | 1 | `55:51` | the run is shifted by 16 bits, and the draws are 1 to 3 |
| `entropy.rs` | `InMemoryEntropy::next_u128` | 1 | `42:34` | the high half is shifted by 64 bits, and the low half is a `u64`; the inputs are the first 1,000 draws of the seeds 1 and 2^64 - 1 |

Ticket 241's entry reads the row of `conformance_forward` as equal too.

**The limits, 2 mutants.** Both stand in `race` of `destination.rs`, and both count as missed. The two builds return the
same receipts and admit the same orders of the eight deliveries. The fault in each is a schedule that starts one
delivery ahead of the others' release. The absent seam is a hook in a worker between `barrier.wait()` and
`released.fetch_add`: with one worker held there, `released` stays at 7 or below, so in the code no worker enters
`deliver`, and under either mutant another worker can. The code has no such hook today. The hook `spawning` runs ahead of
every permit and orders no delivery, and a handle's `deliver` stands behind the gate and is reached by every worker in
each build. So the two builds differ by the chance of an overlap, which no made schedule of the suite parts.

- `431:31: replace * with /`: `count` is 0, so the barrier lets each worker through at once and the gate holds none.
- `452:59: replace < with >`: `released` never exceeds `count`, so the gate holds no worker behind the barrier.

**The timed-out mutants, 4.** A mutant that only times out stands outside the missed count, as the entry of ticket 215
counts it. nextest bounds no case of `tod-core`, so a case that waits runs to the tool's bound.

- `race`, `431:31: replace * with +`: the barrier takes 6 of the 8 workers and lets them through, and the other two wait
  in `barrier.wait()` for arrivals that never come.
- `race`, `452:59: replace < with <=`: `released` ends at 8, so each worker stays in the `while` loop behind the barrier.
- `race`, `452:59: replace < with ==`: a worker that reads 8 in `released` stays in the same `while` loop.
- `awaited` of `runner.rs`, `1037:22: replace += with *=`: `idle` stays 0, so the `loop` polls an idle run without
  reaching `idle_bound`. `the_poll_suite_panics_at_its_idle_bound` fails at once, and
  `the_poll_suite_fails_a_last_reply_that_reaches_the_peer_as_another_variant` waits. This row timed out at the tool's
  bound in the run at `f62dd2515637`, where nextest waits behind a failure for the cases that still run, and it reads as
  caught in the run at `87aa8cf28bca`, which ends at the first failure, where `the_poll_suite_panics_at_its_idle_bound`
  fails it. The three rows of `race` timed out in both runs.

**The counts.** The tool lists 693 mutants of the twelve files at the base and 697 at this change. Of the 693, 53 were
missed, 4 timed out, and the other 636 were caught or did not compile. The run at the base is recorded
for these files by its 53 missed and 4 timed-out mutants alone, so the split of the other 636 is not stated. A session
that built none of the cases ran the tool at `87aa8cf28bca`, in a form where a mutant's cases end at the first failure:
of 697 mutants, 486 were caught, 21 were missed, 3 timed out and 187 did not compile. An earlier run, by another such
session at the draft's head `f62dd2515637`, took nextest's default form, which starts no further case behind a failure
and waits for those that still run: of 697 mutants, 484 were caught, 22 were missed, 4 timed out and 187 did not
compile. In the run at `87aa8cf28bca` the missed mutants are the 19 equal builds and the 2 limits of this entry and no
other, and each of the 32 rows with a case is caught; the earlier run read 20 equal builds and 31 cases, since the row
`1052:51` as `^` of `Play::call` took its case between the two runs.

**What the tool generates no mutant for.** cargo-mutants 27.1.0 generates no mutant of a number written in the code or of
an expression among a macro's arguments. The draws of a suite are such numbers. The comparison in `memory.rs` stands
whole inside `assert_eq!` and adds no mutant. The comparison in `intake.rs` builds its expected ids in a closure ahead
of the macro and adds the four new mutants, `*` as `+` and as `/`, and `+` as `-` and as `*`; each fails that
comparison. `Rule::sentence` is replaced whole, so the tool generates no mutant of one rule's text.

The file `.cargo/mutants.toml` keeps the test tool alone, and no skip attribute is written.
