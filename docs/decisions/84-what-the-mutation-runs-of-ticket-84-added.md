# What the mutation runs of ticket 84 added
Area: Invariant tests

The mutation stage of this ticket ran cargo-mutants with `.cargo/mutants.toml` over `tod-kernel`, over the three
files of `tod-core` that the ticket changes (`src/run.rs`, `src/ports/model_access.rs` and
`src/ports/sandbox.rs`) and over `src/descriptors.rs` and `src/lib.rs` of the package `tod`, each mutant judged
by the tests of its own package. The run figures stand in the pull request's text. Five mutants on lines the
ticket adds passed every case and now fail one; three more stand in code that this target does not compile.

**Tests the runs added.** Four are legs of `wait_budget_reads_and_plans_only`, and each reads `TOD_SEED` as the
other legs do.

- A model that quotes zero: with the budget zero, a model call under the run's open wait is answered quiet with
  the store and the stand-in's log equal, on each of the four routes. The entry
  `84-the-wait-rule-of-a-run-lives-in-the-worker-for-one-run.md` states that a zero quote is refused while the
  budget is zero; the stand-in quotes above zero for every prompt, so the leg's worker reaches it through a
  wrapper that quotes zero. It fails with `budget > 0` read as `budget >= 0` in `Rule::call`, which sends the
  call.
- A settled wait is read once: the run stores a wait, the take-in settles it, and the run names it again. That
  request's ownership load marks the wait, and the reload of the effect behind it makes no read of the wait's
  key through the worker's store. It fails with `Rule::observed` read as nothing and with its `&&` read as `||`,
  under which the reload reads the row again.
- A job read joins nothing: a job read of an id that no row holds is answered invalid. Another session then
  stores an open wait of the task under that id, and the run's model call under the zero budget is answered and
  its effect passes. It fails with the guard `joins` of `owned` read as `true`, which counts that wait in the
  run's set and answers the call quiet.
- `a_refusal_names_its_descriptor` in `descriptors.rs`: the text of `Refusal::Inherited(7)` names descriptor 7,
  and `Refusal::Unreadable` has its own text. It fails with `Display` of `Refusal` read as an empty text.

**Not compiled on this target.** Three mutants replace the body of `inherited` under
`#[cfg(not(target_os = "linux"))]` in `descriptors.rs` with `Ok(vec![])`, `Ok(vec![0])` and `Ok(vec![1])`. The
runs' host is Linux, where the compiler drops that function, so each mutant builds the code as it stands and no
test can fail it there. On a target without the Linux process filesystem the function answers
`Refusal::Unreadable`, and `check` refuses with it.

**On lines of other lanes.** The pull request's text lists each mutant that passed on a line this ticket leaves
as it was, with the lane it belongs to and the run at that lane's head that catches it. Three are equivalent by
"What the mutation runs of ticket 81 added" and its sources (`|` read as `^` where a run shifted left by 16 bits
joins a draw below 2^16, in `conformance_calls`, `conformance_offsets` and `conformance_recovery`), and one more
is: `+` read as `*` in the `reserve` call of `render_tool_result` changes the capacity the result asks for and
no byte of it.

**Timeouts.** A mutant that only times out stands as a timeout, outside the missed count, as the lead ruled for
ticket 63. Beside the loop ends of `visit_rows`, `completion_of` and `intake`, two mutants of the history walk
in `model/mod.rs`, on lines of ticket 80's lane, make that walk run without end: `run_entry` read as `Ok(true)`,
under which four cases fail before the time limit ends the run, and the deleted `!` of the input test, under
which each case that makes a model call runs until the limit.

The file `.cargo/mutants.toml` keeps the test tool alone, and no skip attribute is written.
