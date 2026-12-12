# Bench targets print budgets, and a budget only tightens
Area: Measures

The package `tod` holds one bench target for each of the six measures, named by the measure and declared with
`harness = false`, and sets `autobenches = false`, so the six `[[bench]]` tables are its whole set of bench
targets. Each target's `main` passes its own target name to `print_budget_line` of the package's library target,
which looks it up in the budget table `BUDGETS` and prints one line,
`tod-measure {"measure": "<name>", "value": <number>}`, with that budget as the value. Keying the lookup on the
target's own name makes each target print its own measure's budget, and a unit test ties every row of the table
to a `[[bench]]` table of its name. A bench target cannot reach a module of the binary, so the table stands in
the library.

| Measure | Unit, better | Budget |
|---|---|---|
| `burst_intake` | events/s, higher | 32 |
| `recovery_throughput` | items/s, higher | 32 |
| `oldest_pending_age` | s, lower | 60 |
| `bytes_per_event` | bytes, lower | 4096 |
| `hot_bytes` | bytes, lower | 409,600,000 |
| `cost_per_accepted_report` | usd, lower | decision 12 of the specification; `BUDGETS` in `crates/tod/src/lib.rs` holds it |

A budget is an estimate from the build plan, so every reading of these targets is a budget and is reported as
one. The ticket that builds a measure's path replaces that measure's budget with a measurement that is no worse
than the budget, and makes that measurement an acceptance line. A budget only tightens: a change that would
loosen one is a new entry here that names this one.
