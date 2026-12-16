# The probe's checks of the cases of invariant 11 and the limits of their claim
Area: Simulation rig

The probe step of issue 194 planted single defects in the rule `fact_paths`, in the engine's two values and its
two witnesses, in the first case's shape, in the plant with its control, and in the writer of the reference
kernel, one at a time in scratch copies of the tree of 7b7ff72a. It ran the tests of package `tod-sim` and both
cases at the seeds 0 to 63 against each, and strengthened the tests where a defect inside the ticket's claim
passed them. This entry records what the strengthened tests ask and what the cases leave unjudged. It adds to
the three entries of issue 194 and replaces none of their decisions.

**What the strengthened tests ask.** Each was brought forward by a planted defect that passed every test.

- The scripted case of a nested `dispatch` runs a second schedule at seed 6, in which the second slot's
  `dispatch` reaches its own mark and that commit fails before it applies. An engine that reads the mark where a
  `dispatch` asks its marking commit fails it with `I11.W6`
  (`194-the-oracle-judges-invariant-11-by-the-rule-fact-paths.md`).
- The scripted case of episode 1 counts `fact.after_takeover` exactly once in its fired run, and the scripted
  case of episode 2 counts it zero behind a claim whose first holder did not crash
  (`194-the-first-case-of-invariant-11-and-its-two-witnesses.md`).
- Two unit cases hold the plant: the rewrite of a transaction in `ports.rs`, and the switch in the wrapper of
  each fill and of a refill in `world.rs` (`194-a-planted-writer-that-records-no-cause.md`).

**The writer in the kernel.** The probe planted fifteen wrong writers, and the first case failed for fourteen
within the seeds 0 to 63. Thirteen failed by a clause of `fact_paths`: a missing receipt entry, a missing entry
of an `Unknown` outcome and of an attempt left open, a receipt entry with no input, with another label and
written for an `Unknown` outcome, an error entry with a `Completed` outcome, no cause on the first entry and on
the left-open entry, entries one commit behind their outcome, an entry that cites a key that starts no path, a
first entry that cites another task's event, and the writer that roots a fact at a later event of its task. That
last writer made the settlement that binds a wait's completion put the completion as the cause of the task's
first entry, and the first case failed with `I11.W7` at 47 of the 64 seeds. The fourteenth, a receipt entry
whose id leaves the operation out, collides at a task's second receipt and ends the run at the liveness bound.
The missing entry of an `Unknown` outcome failed the first case at two seeds, 34 and 42.

**What the cases leave unjudged.** Seven planted defects passed every test and every seed of 0 to 63. Each
needs a fixture or a hook of the rig's engine or roles that the files of issue 194 do not hold, and the lead
put the seven on the list of the rig's next cycle, in the order of the lines below.

- A writer defect in the branch of `bind` that binds a wait's completion. The host step of the `tasks` scenario
  hands `bind` the first event of each task alone, and a completion is bound by its settlement or its
  registration, so that branch runs in no case. The case adds no role step.
- A mark read from a marking commit that the store refused, and a count of `fact.after_takeover` at an outcome
  commit that the store refused behind a takeover. The scripted cases cover store refusals on other commits.
  The nested dispatch case stops the marking commit before it reaches the store, so the engine observes no
  store refusal for that mark. The missing schedule needs a third slot to commit between the second dispatch's
  reads and its mark. No scripted case observes a store refusal on the post-takeover outcome commit either.
- A count of `wait.resumed_elsewhere` at the parker's own reclaim of its parked task, and a parker recorded for
  a step that did not park. Both wait for the first scripted fixture that parks a task; the second changes no
  count while a task reads `Pending` behind its holder's step only through a park.
- A map that takes the event of a later `bind` that puts the task again, and a map that takes the task keys of
  a `bind` commit that did not apply. The reference kernel's `bind` puts a task only where it makes one, and
  the keys of a commit that did not apply name tasks that no snapshot stores.
