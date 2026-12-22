# What the mutation runs of ticket 287 added
Area: Invariant tests

The mutation stage of this ticket ran cargo-mutants with `.cargo/mutants.toml` over the lines of the ticket's
diff, over the whole of each production file that the diff touches (`model/mod.rs`, `spend/mod.rs`,
`worker/mod.rs` and `worker/relay.rs` of `tod-kernel`) and over the whole of `tod-kernel`, each mutant judged by
the tests of its own package. The runs read this ticket's branch ahead of its merge of the default branch at
`40084621`, and no run read the merged tree or a line changed behind the runs. Each statement below is of the tree
that its run read. Every mutant that compiles on a
line the ticket adds or changes failed a case before the stage changed one, so the ticket's decision on a
survivor of the run in the changed lines owes no case. This entry records the runs' commands, the one case the
runs changed, the missed mutants of the crate, how a timeout counts, and what the tool generates no mutant for.

**The runs.** The baseline is `cargo nextest run --workspace --no-fail-fast` at the head the stage found. Each
run is `nice -n 10 timeout <limit> cargo mutants --no-shuffle -vV --minimum-test-timeout 60 --jobs 4 -o <dir>`
with cargo-mutants 27.1.0 on one aarch64 host, `TOD_SEED` unset, and one of these selections: `--in-diff <file>`
with the output of `git diff <base>..HEAD` for the diff's lines; `-f <path>` for each of the four files;
`-p tod-kernel` for the crate; and the four `-f` flags in a copy of the base made by `git archive`. The
diff's lines ran once more with `-- --no-fail-fast` behind the flags, which runs every case to its end. There
each of the 36 mutants that compile fails a case: 35 fail a case of `acceptance::p5::`, 33 of them one of the
ticket's four cases, and one, `||` read as `&&` in the pass's test of the task row's lease, fails the unit case
`the_settling_pass_refuses_a_task_row_with_no_whole_lease` alone.

**The case the runs changed.** `the_settling_pass_searches_each_position_a_turn_can_hold`, in the test module of
`model/mod.rs`, states its last position as the number 61,676. It puts one hold under the id of the input entry
at position 61,675 and one under the id of the input entry at position 61,676; the pass releases the first, which
the turn at position 61,676 stands behind, and leaves the second. The case took that number from `MOST_PARTS`,
the constant that ends the pass's search, so it followed a changed constant. Two mutants of the constant's line
`(MAX_MANIFEST_LEN - 84) / 17`, a line this ticket leaves as it was, showed it:

- `/` read as `*` gives 17,824,364. The case then searched that many positions for each of its two holds and
  passed after 165 seconds in a run of that mutant alone with `--timeout 900`; the runs' time limit of 60
  seconds ended it first. The tool read a timeout for a mutant that
  `the_most_trace_parts_fill_the_manifest_bound_at_every_length` fails in under a second.
- `/` read as `%` gives 0. The case's `last - 1` then failed the build of the test binary, and the tool read the
  mutant as one that does not compile.

On the ticket's base the tool reads both as caught. With the number stated, the case fails under each: under the
first the hold under the id of the input entry at position 61,676 is released, and under the second both holds
stand. The tool reads both as caught again.

**The missed mutants of the crate.** No mutant of the four files was missed. Each run over the whole of
`tod-kernel` read the same four as missed, each in `intake/mod.rs`, a file this ticket leaves as it was: the guard
`outcome.stored.is_empty() && outcome.duplicates == 0` read as `true`, and its `&&` read as `||`, in
`Kernel::intake` and in `Kernel::intake_into`. "A chunk's new payloads are stored by one batch put" reads the
four as equivalent while both guards stand, as they did in that tree: `intake_into` has two callers, `intake`,
whose guard read the same outcome behind an error, and the worker's take-in, which drops the answer. The merge
brought "The rule on a chunk's error stands in intake alone", which takes the guard out of `intake_into`. The two
mutants there stand no more, and the equivalence says nothing on the guard that stays in `intake`. The
configuration takes no entry and no skip attribute for them, by "Report equivalent mutants in the raw count".

**Timeouts.** A mutant that only times out stands as a timeout, outside the missed count, as "What the mutation
runs of ticket 70 added" states, and the nextest profile stays as it was. The two runs over the whole of
`tod-kernel`, one ahead of the changed case and one behind it, read eleven others, the same in both, each at a
loop's end on a line this ticket leaves as it was: two in `visit_rows` of `lib.rs`, one in `scope_chain` of
`gate/mod.rs`, two in `intake_into` of `intake/mod.rs`, two in `completion_of` of `tasks/mod.rs`, two in
`restart_alerts` of `operator/status.rs` and two in `walk` of `tasks/wake.rs`, where `page.len() < limit.get()`
read as `==` or as `>` leaves the walk of a wake context running. Under each of those two, cases that make a
waking pass run to the time limit, the four cases of this ticket among them.

**What the tool generates no mutant for.** cargo-mutants 27.1.0 replaces a function's body, a binary or unary
operator, and a match arm or guard. On this ticket's lines it generates no mutant of the two calls of
`settle_left_holds` (the one in `commit` of `worker/relay.rs` stands behind a `let` chain, whose `&&` read as
`||` does not compile), of the ranges `0..=0` and `1..=MOST_PARTS`, of the arm of `turn` that reserves once more
under a minted id, of the `Expect::Absent` check that a reservation's commit carries, of the fence that the
pass's settle carries, of the choice between an outcome entry's stored cost and the hold's amount, or of the `?`
that ends the pass at a failed read or settle. The planted defects of the probe stage cover those forms.

The file `.cargo/mutants.toml` keeps the test tool alone, and no skip attribute is written.
