# What the mutation runs of ticket 81 added
Area: Invariant tests

The mutation stage of this ticket ran cargo-mutants with `.cargo/mutants.toml` over `tod-kernel` and over the
five files of `tod-core` that the ticket changes (`src/ports/compute.rs`, `src/ports/sandbox.rs`,
`src/ports/wiring.rs`, `src/records/day_one.rs` and `src/verbs.rs`), each mutant judged by the tests of its own
package. The run figures stand in the pull request's text. Every mutant that compiles on a line the ticket adds
or changes failed a case before the stage added one. The mutants below stood on lines the ticket leaves as
they were.

**Tests the runs added.**

- `the_call_after_ordinal_u32_max_panics` in `wiring.rs`: a family whose count of `worker` calls stands at
  2^32 - 2 makes one more worker, and the call after it panics. The case
  `a_worker_call_past_the_familys_bound_panics` takes its counts from `MAX_WORKER_ORDINAL`, so it passes with
  that constant read as 2^32 + 1; the new case states the count as a number of its own.
- `the_debug_output_of_ports_names_the_type_alone` in `wiring.rs`: a `Ports` value prints as `Ports { .. }`.
- `each_source_state_has_its_word` in the test module of `tod-kernel`: `SourceState::as_str` gives `quiet`,
  `busy`, `stale`, `unreadable` and `paused`. The package `tod` pins those words in the lines it prints, and a
  run that judges a mutant by its own package's tests met no case of `tod-kernel` that reads them.

**Answered by ticket 70's case.** Five mutants stand in the size recheck of the dispatch mark,
`transaction.len() + 1 > TRANSACTION_BOUND`, a line of ticket 70's lane: `>` read as `<`, `==` or `>=`, and `+`
read as `-` or `*`. `chain_depth_limits_hold` at ticket 70's head sends over 59 and over 60 scopes and pins the
mark's commit and its reads of each scope row at 63 and at 64 entries; each of the five fails it. This
ticket's branch holds that case as ticket 70's lane stood when this lane started, and adds no second case
beside it.

**Equivalent mutant.** `|` read as `^` in `conformance_recovery` of `sandbox.rs` gives the same ids: the
expression `(u128::from(run) << 16) | draw` joins a run shifted left by 16 bits with a draw of 1, 2, 3 or 4,
and the operands share no bit. The equivalent mutants of "What the mutation runs of ticket 63 added" and of
"What the mutation runs of ticket 70 added" stand as those entries give them.

**Timeouts.** A mutant that only times out stands as a timeout, outside the missed count, as the lead ruled for
ticket 63. The timeouts of `tod-kernel` are those of ticket 63's entry: the loop ends of `visit_rows`,
`completion_of` and `intake`, on lines this ticket leaves as they were.

The file `.cargo/mutants.toml` keeps the test tool alone, and no skip attribute is written.
