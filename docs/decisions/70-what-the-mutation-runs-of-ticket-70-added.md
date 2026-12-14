# What the mutation runs of ticket 70 added
Area: Invariant tests

The mutation stage of this ticket ran cargo-mutants with `.cargo/mutants.toml` over `tod-kernel` and over the
files of `tod-core` that the ticket changes, each mutant judged by the tests of its own package. The run
figures stand in the pull request's text. This entry records the tests the runs added, the mutants this
ticket reads as equivalent, and how a timeout counts.

**Tests the runs added.**

- `chain_depth_limits_hold` sends over 59 and over 60 scopes, pins the mark's commit at 63 and at 64 entries,
  and requires one read of each scope row in both. A mark whose commit holds exactly `TRANSACTION_BOUND`
  entries commits on the rows it read; only a mark past the bound rereads its rows before it answers
  `TooLarge`.
- `paused_chain_binds_no_new_task` runs its rows on the store's id ahead of its cycle. A walk that loads the
  store's row as a scope of the chain then fails an assertion there (a pause on a scope below the store's id
  pauses the bind), so that defect ends in a failed assertion as well as in a walk that runs to the run's time
  limit on a cycle.
- The full `Scope` and `SourceCursor` of the record store's conformance fixture set bit 63 in `paused_at`,
  `pending_after_ms`, `pending_alert_at` and the failure time. Four wrong stores,
  `Fault::KeepsTheLow63BitsOf` over `Wide::PausedAt`, `Wide::PendingAfterMs`, `Wide::PendingAlertAt` and
  `Wide::FailedAt`, each drop bit 63 of one field on a put, and the first suite refuses each with the cut field
  named in its text. A store that keeps a field's number signed fails the suite even where every other field of
  the row reads back whole.

**Equivalent mutants.** `|` read as `^` in `mint_bits` of `ids.rs` gives the same id: the expression joins a
time shifted left by 80 bits with a draw masked to its low 80 bits, and the operands share no bit. The ten
equivalent mutants of "What the mutation runs of ticket 63 added" stand as that entry gives them.

**Timeouts.** A mutant that only times out stands as a timeout, outside the missed count, as the lead ruled for
ticket 63, and the nextest profile stays as it was. The timeouts on lines this ticket leaves as they were are
those of ticket 63's entry: the loop ends of `visit_rows`, `completion_of` and `intake`, and
`Transaction::is_empty`, `longest_note` and `exact_time_reads`.

**Missed mutants left with the lead.** The missed mutants in the code of the two record store suites, between
`conformance` and the file's test module, stand on lines this ticket leaves as they were. Each changes what a
suite puts or how it bounds a fixture and needs a wrong store that only the unchanged suite refuses; they stay
with the lead, where ticket 63's entry left them.

The file `.cargo/mutants.toml` keeps the test tool alone, and no skip attribute is written.
