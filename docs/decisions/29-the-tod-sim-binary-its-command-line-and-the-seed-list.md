# The tod-sim binary, its command line and the seed list
Area: Simulation rig

**The command line.** `tod-sim --seeds <file>` or `tod-sim --seed <n>`, each with an optional `--case <name>`,
runs the named case, or every case of `cases::all`, at each seed in the list's order, and writes one report line
for each run, with the failure text of a failed run behind its line. `cli::run` takes the case list, the
arguments and a writer and returns the exit status, so a test drives it with cases of its own; the binary passes
standard output. Every seed and case runs, also after a failure. The statuses:

- 0: every run passed.
- 1: a run failed, or panicked outside the engine's own catch, or its line could not be written. A caught panic
  writes the case, the seed, `failure: panic:` with its payload, a line that says the panic ended the run ahead
  of its report, and both replay commands of `report::replay`, the text a failed report prints too.
- 2: the arguments do not parse (an unknown flag, a flag with no value, `--seed` and `--seeds` together or
  twice, `--case` twice, neither seed flag, a seed that is not a decimal `u64`, an argument that is not
  Unicode), the seed file cannot be read or does not parse, the case list is empty or holds two cases of one
  name, or no case of the list holds the name `--case` gives. An empty list counts, since it
  would otherwise pass the gate with nothing run. The writer holds the reason and the usage line, and no case
  runs.

The binary reads no environment variable, and `main` alone ends the process, with `std::process::exit` after
it flushes standard output. Its manifest entry sets `test = false`; the integration test `tests/intake.rs`
runs the built binary.

**The seed list.** `sim/seeds.txt` holds one decimal seed a line, then `#` and what the seed found. Blank lines
and lines that start with `#`, after leading white space, are skipped. For a failed seed the comment names its
case, its failure id and the short commit it failed on; for a starter seed, its cohort (`seed % 8`) and its
episode digit (`(seed / 8) % 8`). `cli::parse_seeds` refuses a line with no comment or an empty one, a negative
value, a value past 64 bits and a value that is not decimal digits, each with the line's number and its text,
and a list that holds no seed. The list holds the seeds that failed on a case the binary lists, ahead of the
eight starter seeds 0, 9, 18, 27, 36, 45, 54 and 63, which stand in the list always, so that the gate's seed run
reaches every cohort and every episode digit on every commit. A seed that failed in another unit's own test
stays in that unit's pull request's text. No seed failed on a listed case while this unit was built, so the
list holds the starter seeds alone.

**The graded file.** `tests/intake.rs` holds `mod sim { mod i1, mod i5 }`, `mod acceptance { mod p10 }`,
`mod witness` and `mod binary`. Each graded case calls `report::run_case` with the test's own libtest path and
the seed of `seed::read_seed`, writes its report line to standard error, and fails by its own assertion with the
text `run_case` returns. The seed-list case of package 10 replays every listed case at the list's entry at
`seed % len`. The sweep runs the three cases of the scenario with seed 0 as its oracle seed, so `i5_e` counts a
judged probe of cohort 0 under `sim::i5::`.
