# The verdict's order and why a pass needs a premise
Area: Drills and loads

A drill's verdict is `drill::verdict::verdict`, a total function of five facts read in this order: a violation that a
predicate reported is `fail`; else a world that was not built, or a fault that its outside observer did not see,
is `invalid`; else a zero premise count of one of the drill's two named predicates, or a missed expected answer,
is `fail`; else `pass`. Of the 32 combinations of the five facts exactly one, every fact false, reads `pass`; 19
read `fail` and 12 read `invalid`. The case `the_verdict_over_the_32_combinations_of_its_five_facts_passes_one`
holds the table.

A violation comes first because a predicate's violation is a finding whatever else went wrong: stores that break a
clause have shown the break, also where the fault cut the script short. A world that was not built, or a fault
that was not seen, reads `invalid` ahead of the premise counts and the expected answers, since a drill that did not
play its fault shows nothing for or against its invariant. A pass needs a premise count above zero of each named
predicate because a predicate that counted no premise judged nothing: a script that never reached the state the
invariant speaks of would read `pass` with no check behind it. The named predicates are `i5_e` and `end_intake`
for `stop-intake`, and `i3_c` and `end_waits` for `cancel-wait`. `i5_e` counts one premise for each reading it is
handed, so its count above zero shows that the judge read the source's health; `end_intake`, `i3_c` and `end_waits`
count a premise for each pushed delivery, each wait settled before a step, and each stored wait, so theirs show that
the stores held the rows the invariant speaks of.

The facts as `drill::verdict::Judge` and the two scripts read them. A `Judged` holds the facts and the clause ids
of one drill; `Judge::judged` and `Judged::unbuilt` alone build one, and its fields are read through `facts` and
`violations`, so a line that reads `pass` holds no violation and comes from a judge that counted both premises:

- *violated*: the joined tally of every call of `check_state`, `check_step`, `i5_e` and the drill's end condition
  holds a violation.
- *unbuilt*: the drill's directory, its run directory, the set-up, the registration or the kernel's worker id
  failed, or the removal by name of a passing drill failed.
- *unseen*: for `stop-intake`, the reading one millisecond past the bound is not `Stale`, `raise_alerts` did not
  answer exactly one note, or `status` did not list exactly one standing stale alert of `intake`; for
  `cancel-wait`, the completion and the timeout behind the cancel did not both answer `AlreadySettled`. Each script
  sets the fact as soon as the last of these answers returns, ahead of the snapshot that follows it, so a step that
  errs after the fault was seen reads `fail`.
- *unpremised*: the premise count of one of the two named predicates is 0. The case
  `a_judge_that_counted_no_premise_of_a_named_predicate_reads_fail` holds it for a judge that read one snapshot,
  for one that counted `i5_e` alone and for one that counted `end_intake` alone, and for `cancel-wait` for one that
  counted `end_waits` alone and for one that counted `i3_c` alone.
- *missed*: a step answered an error, or an expected answer of the script did not come. Among the expected
  answers: in `stop-intake`, the cursor's good check equals the drill's own clock after the last quiet check, the
  note that `raise_alerts` answers and the one note the store ends with stand at the id of the stale alert whose
  onset is the bound, `status` lists that alert as recorded, and each arrival of the burst is stored as exactly one
  event whose payload reads back from the blob store; in `cancel-wait`, each `AlreadySettled` answer carries the
  first settlement's state, the cancel leaves the task `Cancelled` with a fencing token past the lease's, and each
  arrival taken in is stored as exactly one event, the one whose id the script uses. `unseen` stands from the
  script's first step until the script observes its fault, so a step that errs before that reads `invalid`.

Each drill function takes one switch, `drill::Recovery`, and `Recovery::Left` is the drill's control; the command
line holds no word for it, and `main` passes `Recovery::Played`. The control of `stop-intake` leaves out the
recovery's take-in and reads `fail` with `I1.e`. The control of `cancel-wait` leaves out the early completion's
arrival and the three settlement calls, so the registration stores the wait `Open` at every seed, and it reads
`fail` with `end_waits`. The cases of `dr_2_verdict_is_total` in `crates/tod/tests/drill.rs` hold both controls
at the seeds 0 to 3.
