# cost_per_accepted_report reads the settled spend over the confirmed reports
Area: Measures

Decisions B12 and B28 of the specification in issue 517, for its requirement TR18. The bench target
`cost_per_accepted_report` printed a budget that no run measured. It now prints a figure that its run reads.

**What the bench reads.** `read` of `crates/tod/tests/p7/cost.rs` plays the 24 cases of the twelve pairs of
`crates/tod/tests/p7/pairs.rs` through the triage agent's version at the world seed 0, each in a new world. It adds up the
settled spend of each world's triage scope, and the count of the `Confirmed` operations of the kind `report`. A hold that
still stands at the end of a case fails the run. It writes one line, the sum of the first over the sum of the second, by
`cost_line` of the library.

The stores of each world are in memory. The launch of a session makes its directories on disk, under a new directory
`p7-<process>-<nanoseconds>-<count>` of `CARGO_TARGET_TMPDIR`. The world removes that directory and what it holds at its end.

**What the measure means from here on.** Until a deployment's first reading, the measure reads the model spend that the
triage scope settles while the pair set's 24 cases are replayed over a scripted session, at the model stand-in's prices,
divided by the count of confirmed reports. The repository holds no independent check of a report, so every confirmed report
counts as accepted. The fall from the budget to the first reading is a change of what is read and no saving. The first
reading on a deployment, in a provider's prices, will stand far above it, and that change is a change of meaning too.

**Four inputs fix the figure.** A change of one of them moves the reading:

1. the input lists of the pair set's 24 cases;
2. the body of 100 bytes that each scripted session posts, `BODY` of `crates/tod/tests/p7/version.rs`;
3. the stand-in's prices, `InMemoryModelAccess::PRICE_IN` and `InMemoryModelAccess::PRICE_OUT`, with its 32 output bytes,
   which stand while the world's provider policy admits at least 32;
4. the count of sessions a report: two where the bundle names an artifact, since the first asks a replay, and else one. A
   repeat and an empty delivery run no session.

**This entry states no figure of the measure.** By a ruling of 27 December 2026 the plan keeps its cost figures outside the
repository. So neither the budget before nor the reading after stands here, and the first row of
`tests::a_cost_line_rounds_up_to_a_whole_billionth_and_refuses_a_zero` uses a spend of its own. A run of the bench prints the
reading.

**`cost_line`** takes a `Cost`, whole billionths of a dollar, and a count. It divides in integers, rounds up to a whole
billionth and prints the shortest decimal form, by the helper that also prints `bytes_per_event`. It gives no line for a
spend of 0 or a count of 0. A count of 0 has no quotient. A spend of 0 has the quotient 0, which would read as a report that
costs nothing, so a run that settled no spend gives no reading.

**The reading function is test support.** Under `crates/tod/src` it would put a scripted session into the shipped library
and add a second call site of the worker's pass, which a source check of the service forbids. The bench file mounts it by
path with the world, the pairs and the version. The bench's table in the manifest keeps its bytes and names no feature.

**A failed run** panics. The bench's hook writes the panic as one line on standard error, and the process ends with a
failure status. The bench computes the whole line before writing it. A failure during computation leaves standard output
empty. If standard output accepts a prefix and then fails, the prefix remains; a reader accepts a measurement only after
a successful exit and a complete line. No case runs the bench's `main` as a child:
`measure::the_bench_reads_the_settled_spend_over_the_confirmed_reports` runs `read` over a writer.

**What leaves the library.** `BUDGETS`, `budget_line` and `print_budget_line` leave. The unit case
`tests::budget_lines_match_decision_12` keeps its name and now covers `drained_line` alone.
`tests::a_cost_line_rounds_up_to_a_whole_billionth_and_refuses_a_zero` covers `cost_line`. In `crates/tod/tests/mix.rs`
`mix::on_disk::a_budget_bench_prints_its_one_line` leaves with the macro that included the bench's source, and
`mix::on_disk::a_failed_bench_writes_one_line_to_standard_error_alone` keeps its claim on a failed footprint bench.

**The sentences that this entry ends for this target.** Each file keeps its bytes.

`2-bench-targets-print-budgets-and-a-budget-only-tightens.md`:

- "Each target's `main` passes its own target name to `print_budget_line` of the package's library target, which looks it up
  in the budget table `BUDGETS` and prints one line, `tod-measure {"measure": "<name>", "value": <number>}`, with that budget
  as the value." The form of the line stands.
- "Keying the lookup on the target's own name makes each target print its own measure's budget, and a unit test ties every
  row of the table to a `[[bench]]` table of its name." The unit test ties the measure's name to that table.
- "A bench target cannot reach a module of the binary, so the table stands in the library."
- The table's row "`cost_per_accepted_report` | usd, lower | decision 12 of the specification; `BUDGETS` in
  `crates/tod/src/lib.rs` holds it". The unit and the direction stand.
- "A budget is an estimate from the build plan, so every reading of these targets is a budget and is reported as one."

`40-bytes-per-event-and-hot-bytes-are-measured-the-budget-table.md`:

- "This entry replaces in part "Bench targets print budgets, and a budget only tightens" and "No entry loosens a budget": the
  budget table `BUDGETS` and its unit test shrink from six rows to four (`burst_intake`, `recovery_throughput`,
  `oldest_pending_age`, `cost_per_accepted_report`), whose bench targets still print their budgets, and `bytes_per_event` and
  `hot_bytes` are measured."
- "The constant `MEASURED` names the two measured targets, and the unit test `each_measure_has_a_bench_target` compares the
  manifest's bench targets with the four rows and the two measured names, requires the feature set `store-sqlite` and
  `blob-fs` on the measured targets and no required feature on the four others, and checks that the default features hold
  both." This target still requires no feature.

`60-recovery-throughput-is-measured-over-the-sqlite-store-the-bu.md`:

- "The budget table `BUDGETS` goes from four rows to three; its length stands in its type, and that change is the one changed
  public item."
- "The unit test `budget_lines_match_decision_12` loses the row of `recovery_throughput`, reads no budget line for it and gains
  two known answers for `drained_line` with its refusals; the unit test `each_measure_has_a_bench_target` compares the
  manifest's bench targets with the three rows, the two names of `MEASURED` and `recovery::MEASURE`, and requires both store
  features on the drain's target." The answers and the refusals of `drained_line` stand.
- "The three remaining budget rows and the two storage footprint measures are unchanged."

`69-burst-intake-and-oldest-pending-age-are-measured-the-budget.md`:

- "Joined with ticket 60, the table holds one row, `cost_per_accepted_report`, whose bench target still prints its budget."
- "The unit test `each_measure_has_a_bench_target` compares the manifest's bench targets with that row, `MEASURED`,
  `recovery::MEASURE` and `burst::MEASURES`, each once; it requires `store-sqlite` and `blob-fs` on the footprint targets and
  on the drain's target, those two and `intake-spool` on the burst targets and no required feature on the budget row's target,
  and checks that the default features hold all three." The measure's name stands in the row's place.

`241-a-provider-body-is-stored-as-parts-of-8-192-bytes.md`, which landed after the specification read the code:

- "The six benches of the measure gate call `tod::burst::bench`, `tod::footprint::bench`, `tod::recovery::bench` and
  `tod::print_budget_line`, and none of them calls `Kernel::provider_call`." This bench reaches the provider call through the
  worker. It reads the call's settled cost and no time and no count of store calls, so "equal readings of the gate say
  nothing about this verb's cost" stands for those.

The entries of tickets 224, 348, 369 and 482 describe this bench as one that prints a budget. Two of them say more that ends
for this target:

- `224-a-derived-limit-stands-beside-each-hardware-measure-close-is.md`: "No hardware bounds it and nothing of it is measured:
  its bench target prints a budget, no code path spends on a model, and the replay set holds no case." No hardware bounds it
  still. The bench measures it, and its run spends at the stand-in's prices over the pair set.
- `348-a-handle-s-first-use-compares-the-log-with-the-engine-s-inde.md`: "`cost_per_accepted_report` prints a budget and runs no
  store." It runs the in-memory stores. That entry's conclusion on the readings stands.

Six more landed entries hold a phrase that this change leaves behind, and their conclusions stand:
`366-the-burst-driver-and-the-recovery-driver-mint-their-ids-from.md` (the place of `BUDGETS`),
`40-the-package-tod-wires-the-two-stores-behind-two-features.md` ("the budget table", and a bench that removes its scratch
directory with no recursive removal, a rule that `40-each-run-of-a-bench-or-an-on-disk-case-makes-a-scratch-direc.md` now
holds for the storage benches: this bench removes its tree with `fs::remove_dir_all` when a world drops, and a killed run
leaves it), `384-an-event-s-payload-is-read-in-full-before-the-event-moves-to.md` (the three
measures that run no guard read or count bytes),
`489-the-pending-scan-lists-its-pages-with-no-body-and-reads-on-p.md` ("The bench measures build no worker, so none of them
reads a line of this form.": this bench builds a worker for each case),
`513-a-session-is-launched-by-its-task-into-two-directories-made.md` ("Only a case calls `launch` today." and "A case calls
`launch` ahead of the pass that submits the run.": this bench calls it at each submit of a run, over sessions that start no
program and leave the working place empty; no command of the binary calls it, and the ticket that wires the launch into the
service still owes the bound on the removal) and
`522-host-code-reads-the-task-s-one-delivery-and-a-session-is-han.md` ("its own callers are cases": this bench reaches the
triage launch through `crates/tod/tests/p7/peer.rs`).

**The ruling.** On 27 December 2026 the decision panel admitted, by 2 of 2 seats, the changed meaning of the measure
`cost_per_accepted_report`, the six changed lines of `crates/tod/tests/eval.rs` and the two gaps of the campaign's measures
file as built.
