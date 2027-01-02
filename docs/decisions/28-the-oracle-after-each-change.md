# The oracle after each change
Area: Simulation rig

Decision 7 of the simulation rig's specification, as the engine applies it. The engine takes a snapshot inside
`after`, before any other slot runs, for every commit that applied (one answered `Unavailable` among them), every
acknowledgement that applied and every `deliver` that reached its adapter; at a commit that applied it first
raises the run's shared count of applied commits. The record difference of two consecutive snapshots is then at
most one transaction, and it belongs to the calling slot and that slot's verb in flight. "The snapshot before" a
difference is the run's last snapshot, whichever slot took it. With the oracle on, the engine also builds a
snapshot of the fixture before the first pick and judges it by the state functions alone; it is snapshot 1, so
"snapshot N" in a failure text is the state behind change N-1, and every start mark finds a last snapshot for the
registration rule.

All judging goes through one public entry, `engine::evaluate(report, ordinal, point)`, which the loop calls after
a change and at a judged probe, the verdict calls at the end, and which a case of the edited values calls with
values of its own. A `Point::Change` runs the three state functions on the new snapshot (`check_state`, so `i1_b`
runs after every acknowledgement); where a stored record or its version differs from the snapshot before, the step
functions (`check_step`: `i3_c`, `i3_d`, `i6_h` and `i2_a`, so the operation id rule of ticket 24 holds between
every two states the rig checks) and, where the calling slot's own verb in flight is fenced, `i6_c` with that
verb's lease. The entry compares the records with their versions, so a pair of values that edits a record and
keeps its version, as a case of edited values may pass, reaches the step functions; `i6_c` keeps its own test on
versions alone. A difference made inside an unfenced verb is not given to `i6_c`, although a fenced verb waits
further up the stack: episode 2's claim, made inside the holder's commit, is judged by the state and step
functions alone. Then the change runs the call rules it carries: `commit_step` at the first commit that the
calling slot's own port call applies inside a `commit_step`, and the registration rule at the applied commit of
the calling slot's own `register_wait` that puts the marked wait where the snapshot before it holds no wait under
that correlation id, with the run's last snapshot at the verb's start mark and the snapshot behind that commit
(decision 7, ticket 27's `C18`). A commit of the verb ahead of that one, a guard-only commit among them, leaves
the rule on the creating commit, so the I3.b premise counts once for each `register_wait` that creates its wait
(round three's `C15`). The engine hands the registration rule the mark of a `commit_step` as well, at an applied
commit of the calling slot whose puts hold the key of a wait the step names, where the snapshot before that commit
holds no wait under that id and the snapshot behind it holds one, so a rule on a wait that a step stores reads
the input that a rule on a registered wait reads; `slot::registration` counts no premise for a step's mark, and
the I3.b premise stays with `register_wait`. A step whose commits the store
refused reaches no rule. A `Point::Probe` runs `i5_e` over the run's last snapshot stamped with the store's time
at the probe, where the probe's end mark says it is judged. A `Point::End` runs the four end conditions
(`check_end`) once, on a final snapshot with the expected work. The functions run in the order of decision 7's
table, so the first violation of one point is the first of that order.

The entry folds each function's premise count and the end conditions' accepted-state counts into the report. Its
first violation, where the report holds no failure yet, becomes the failure: the clause for a predicate or a call
rule, the end condition's name with its clauses for an end condition. The engine evaluates into a scratch report
outside its lock and merges it under the lock, so no predicate runs under the lock.
