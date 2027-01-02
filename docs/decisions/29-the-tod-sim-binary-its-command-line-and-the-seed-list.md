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
  of its report, and both replay commands of `report::replay`, the text a failed report prints too. The command
  line, like the engine's catch, reads the payload's text and then drops a text payload and leaks any other,
  whose destructor could panic outside the catch.
- 2: the arguments do not parse (an unknown flag, a flag with no value, `--seed` and `--seeds` together or
  twice, `--case` twice, neither seed flag, a seed that is not a decimal `u64`, an argument that is not
  Unicode), the seed file cannot be read, holds more than the 64 KiB of `cli::SEED_FILE_BOUND`
  (`cli::read_seeds` reads at most the bound and one byte, through the standard library; a FIFO with no writer
  still blocks its open) or does not parse, the case list is empty or holds two cases of one
  name, or no case of the list holds the name `--case` gives. An empty list counts, since it
  would otherwise pass the gate with nothing run. The writer holds the reason and the usage line, and no case
  runs. The flags and the case list are checked before the seed file is read, so a bad flag or case name is
  refused for itself.

The binary reads no environment variable, and `main` alone ends the process, with `std::process::exit` after
it flushes standard output. Its manifest entry sets `test = false`; the integration test `tests/intake.rs`
runs the built binary. Each run writes the line `tod-sim: case <case> seed <seed>` to standard error ahead of
its first step, by ticket 28's engine, which drops that write's error outside unit tests: a standard error
that refuses writes changes neither a run's verdict nor the binary's exit status.

**The seed list.** `sim/seeds.txt` holds one decimal seed a line, then `#` and what the seed found. Blank lines
and lines that start with `#`, after leading white space, are skipped. For a failed seed the comment names its
case or its test, its failure id and the short commit it failed on; for a starter seed, its cohort (`seed % 8`)
and its episode digit (`(seed / 8) % 8`). A line ends at `\n` or `\r\n`. `cli::parse_seeds` refuses a line that holds a
control character other than a tab, or a line or paragraph separator, such as a bare carriage return that would
hide a seed inside a comment; a line with no comment or an empty one, a negative value, a value past 64 bits and
a value that is not decimal digits, each with the line's number and its text, its control characters escaped;
and a list that holds no seed.

The list starts with every seed that failed while the increment was built: a seed that failed on a case the
binary lists, and each seed that the text of the pull requests of U1, U3, U4, U6 and U7 names as failed, and of
U9 where it merged first. A unit that lands behind this one enters its own. Behind the failed seeds stand the
eight starter seeds 0, 9, 18, 27, 36, 45, 54 and 63, which stand in the list always, so that the gate's seed run
reaches every cohort and every episode digit on every commit. Under a seed that failed in a unit's own test the
binary runs its listed cases, each on its own schedule for that seed, and the test that found the failure holds
the seed and stays that failure's replay. No seed failed on a listed case while this unit was built. The texts
of pull requests 128, 129 and 130 (U7) name seven seeds, each failed in an engine test that the seed's line
names: 177, 17, 1, 3, 6, 7 and 1497. The texts of the pull requests of U1, U3, U4 and U6 name none.

**The graded file.** `tests/intake.rs` holds `mod sim { mod i1, mod i5 }`, `mod acceptance { mod p10 }`,
`mod witness` and `mod binary`. Each graded case calls `report::run_case` with the test's own libtest path and
the seed of `seed::read_seed`, writes its report line to standard error, and fails by its own assertion with the
text `run_case` returns. The seed-list case of package 10 replays every listed case at the list's entry at
`seed % len`, and fails where the list lacks one of the eight starter seeds. The sweep runs the three cases of the scenario with seed 0 as its oracle seed, so `i5_e` counts a
judged probe of cohort 0 under `sim::i5::`. Beside it, a case of `mod witness` compares each case's digest
and witness counters with the oracle on and off at seed 63, cohort 7, where each case lands a fault.
