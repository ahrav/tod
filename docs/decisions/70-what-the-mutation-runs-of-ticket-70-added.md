# What the mutation runs of ticket 70 added
Area: Invariant tests

cargo-mutants 27.1.0 ran with `.cargo/mutants.toml` over `tod-kernel` whole and over the six files of
`tod-core` that the ticket changes (`src/ports/record_store.rs` and, under `src/records/`, `alert.rs`,
`auxiliary.rs`, `day_one.rs`, `ids.rs` and `mod.rs`), on an aarch64 host, once before and once after the tests
below. Each mutant is judged by the tests of its own package under nextest. Of the 1,116 mutants, 67 stand on
lines the ticket adds or changes.

**`tod-kernel`, 435 mutants.** Before: 290 caught, 1 missed, 8 timed out, 136 unviable. After: 292 caught, 0
missed, 7 timed out, 136 unviable. The other 433 mutants end alike in both runs.

- `mark`, `>` read as `>=` where the mark's commit is measured against `TRANSACTION_BOUND`. The mutant rereads
  the rows of a mark whose commit holds exactly the bound and then commits as the code does, so only the reads
  differ. `chain_depth_limits_hold` now sends over 59 and over 60 scopes, pins the mark's commit at 63 and at 64
  entries, and requires one read of each scope row in both; the mutant reads each row twice at 64.
- `scope_chain`, `||` read as `&&` where the walk stops at the store's id or at a scope it holds. The mutant
  loads the store's row as a scope of the chain and never leaves a cyclic chain. Before, every case that reached
  it held a cycle first, so the run ended by its 20 second limit with no failed assertion.
  `paused_chain_binds_no_new_task` now runs its rows on the store's id ahead of its cycle and fails there: a
  pause on a scope below the store's id then pauses the bind. In the run after, nextest stopped at that failure
  before the case of `verbs.rs` that walks a cycle had started, and the mutant counts as caught; a run that
  starts that case first ends by the limit and counts it as timed out, with the failed assertion in its log.

**The seven timeouts** are those of "What the mutation runs of ticket 63 added": the loop ends of `visit_rows`,
`completion_of` and `intake`, on lines this ticket leaves as they were.

**`tod-core`, the six files, 681 mutants.** Before: 428 caught, 100 missed, 6 timed out, 147 unviable. After: 432
caught, 96 missed, 6 timed out, 147 unviable. The other 677 mutants end alike in both runs.

- Three stood on the ticket's lines of `Mint::record`: `-` read as `/` in `u64::MAX - 2`, `u64::MAX - 3` and
  `u64::MAX - 4`, the values the full fixtures give `paused_at`, `pending_after_ms` and `pending_alert_at`. A
  fourth stood beside them in `u64::MAX - 1`, the failure time of the full cursor. Each quotient fits 63 bits, so
  the changed fixture no longer shows a store that holds the number signed. Four wrong stores,
  `Fault::KeepsTheLow63BitsOf` over `Wide::PausedAt`, `Wide::FailedAt`, `Wide::PendingAfterMs` and
  `Wide::PendingAlertAt`, drop bit 63 of one field on a put. The first suite refuses each where it reads the
  full record back, and each test expects the cut field in that refusal's text.
- Eleven are equivalent. Ten are the ten of ticket 63's entry: five arms of `IndexEntry::rows`, and `|` read as
  `^` in `Mint::draw` and in four fixtures. The eleventh is `|` read as `^` in `mint_bits` of `ids.rs`, which
  joins a time shifted left by 80 bits with a draw masked to its low 80 bits; the operands share no bit, so both
  operators give one id.
- Eighty-five stand in the code of the two record store suites, between `conformance` and the file's test
  module, on lines the ticket leaves as they were: the eighty-six that ticket 63's entry left with the lead,
  less the failure time above. They change what a suite puts or how it bounds a fixture, and each needs a wrong
  store that only the unchanged suite refuses. This ticket diagnosed none of the eighty-five one by one.
- The six timeouts are those of ticket 63's entry, in `Transaction::is_empty`, `longest_note` and
  `exact_time_reads`.

**On the ticket's lines**, 67 mutants: 38 caught, 4 missed, 1 timed out and 24 unviable before; 43 caught, none
missed, none timed out and 24 unviable after.

The file `.cargo/mutants.toml` keeps the test tool alone, and no skip attribute is written.
