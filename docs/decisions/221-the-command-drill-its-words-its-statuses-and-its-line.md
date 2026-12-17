# The command drill, its words, its statuses and its line
Area: Drills and loads

The binary takes `tod drill NAME --destination test --json`, where `NAME` is `stop-intake` or `cancel-wait`. This
stands beside `71-the-command-line-its-exit-statuses-and-its-lines.md` and
`220-the-command-load-its-words-its-statuses-and-its-line.md`, whose words, statuses, lines and usage lines keep
their bytes. `cli::line` reads the arguments after the program's name: a first word `drill` takes exactly a
drill's name, `--destination`, `test` and `--json`, in that order. A line whose first word is `drill` and that
holds anything else ends at status 2 with nothing on standard output and the usage line of `drill` on standard
error, `usage: tod drill stop-intake|cancel-wait --destination test --json`. A missing `--json`, a destination
other than `test`, a name outside UTF-8 and the name `kill-after-accept` are such lines. `kill-after-accept` joins
the words with the drill of issue #209's PR7b, and that pull request replaces the assertion that reads it as
usage.

A drill writes one line to standard output and nothing to standard error, except where the write of that line
fails:

```text
{"v":1,"drill":NAME,"result":"pass"|"fail"|"invalid","seed":N,"invariants":[...],"faults":[...],"violations":[...]}
```

`tod::drill::line` prints it by hand, as the load's line is printed. `invariants` holds the drill's invariant,
`I5` for `stop-intake` and `I3` for `cancel-wait`; `faults` holds the deployment's fault word of the drill, `delay`
and `reorder`; `violations` holds the clause id of each violation the predicates reported, one entry for each
violation in the order of the joined tally, so the control of `stop-intake` prints `I1.e` once for each delivery
of its burst and once for its source. A clause id is a fixed text of the core and holds no quote or backslash.

The seed is a `u64`. `main` takes it from `drill::seed`, the low 64 bits of the host's reading of the nanoseconds
since the Unix epoch, and reads no `TOD_SEED`; the case `no_source_file_of_the_binary_reads_tod_seed` reads every
source file of the package. The library function `drill::world::run(drill, seed, parent, recovery, out)` takes the
seed as an argument, so a repository test replays a printed seed and reads the same bytes.

The status is 0 whenever the line was written, whatever its result, and 1 where the write to standard output
failed; the command then tries one line, `tod drill: standard output failed`, on standard error. A step's error
becomes a verdict and never a panic: an error of a kernel verb, a store or the spool on a step of the script ends
the script and reads as a missed expected answer, and a directory, a set-up or a registration that fails reads as
a world that was not built. By the verdict's order of
`221-the-verdict-s-order-and-why-a-pass-needs-a-premise.md`, a step that errs before the drill observed its fault
leaves that fault unseen and prints `invalid`, and one that errs after prints `fail`, unless a predicate reported a
violation, which prints `fail` in both cases.

`main` reads `TMPDIR` in one function of its own, `parent`, which both `load` and `drill` call. The closed list of
the case `the_sources_read_the_environment_by_the_closed_list_alone`, in `crates/tod/tests/serve.rs` and in
`crates/tod/tests/serve_parts.rs`, names that read, `load::parent(std::env::var_os("TMPDIR"))`, in `src/main.rs`,
where it named `load::run(name, &load::parent(std::env::var_os("TMPDIR")))`; each case still finds the read once
in `src/main.rs` and reports every other read of the environment under `src`.

These landed passages turn false with the word `drill`; each is quoted and ends here, and the landed files keep
their bytes:

- "`cli::line` reads the arguments after the program's name: a first word `load` takes exactly a load's name and
  the word `--json`, in that order, and `cli::parse` takes every other line as before" and "Every other refused
  line ends at status 2 with the existing usage line, the deployment's line of `serve` among them" of
  `220-the-command-load-its-words-its-statuses-and-its-line.md`. In their place: a first word `drill` takes the
  words above and a refused line of `drill` reads the usage line of `drill`; every line whose first word is
  neither `load` nor `drill` goes to `cli::parse`, and each such refused line reads the existing usage line, the
  deployment's line of `serve` among them.
- "`main` reads the line through `cli::line`, which routes it to one of two arms" of
  `220-the-sentences-of-decision-71-that-the-command-load-ends.md`. In its place: `cli::line` routes the line to
  one of three arms, and a drill line calls `drill::world::run`, which writes the drill's
  line. `main` converts the one
  `Exit` of each arm once.
