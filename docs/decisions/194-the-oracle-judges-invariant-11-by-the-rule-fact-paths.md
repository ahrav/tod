# The oracle judges invariant 11 by the rule fact_paths
Area: Simulation rig

This entry adds a rule of the rig to the list of `24-the-oracle-s-predicates-and-end-conditions.md` (the
entry "The oracle's predicates and end conditions"). Invariant 11 of the build plan's addition on observability
asks that each receipt and each error stored on an operation has a trace entry whose causal path ends at the
event that started the operation's task. The conventions W5 to W7 of the stored-records specification (issue
189) say what a writer puts into an entry for that. The rule `fact_paths` of `crates/tod-sim/src/facts.rs`
judges them over one snapshot, beside the two call rules of `slot.rs` and in their form: it takes the judged
snapshot and two values the engine keeps, calls no port and no kernel function, and returns its violations and
a count of the facts it judged as its premise.

The facts. An operation holds a receipt where its `receipt` is set. It holds an error where its state is
`Failed` or `Unknown`, or where it stands in the engine's set of attempts left open and its state is another
than `Dispatched`. An operation may hold both, and the rule judges each of the two apart. An open attempt and a
later `Unknown` of one operation are one error, since the same entries stand for both in the fixed case of
invariant 11.

The entries. An entry stands for a fact where its `task` is the operation's task, its `inputs` hold the
operation's key, and it has the kind label `receipt` and no failed outcome for a receipt, or a failed outcome
for an error.

The clauses. `I11.W5` names a receipt with no standing entry, and `I11.W6` an error with no standing entry;
each concerns the operation. `I11.W7` names a standing entry whose walk does not return the stored event that
the engine's map holds for the entry's task, stored with that task as its own; it concerns the entry. A walk
that returns a fault, a legacy root or another event fails it, and so do a task the map does not hold and a
mapped event that the snapshot stores for another task or for none. The last of these follows the fixed check
of invariant 11, whose root is a stored event that names the task. Every standing entry is judged, so one good
entry hides no other. The walk is the core's `causal_root` (issue 191), called once for each standing entry,
the entries of an unmapped task among them; the rule holds no loop over causes and no rule of which record kinds
start a path.

The two values, each read from the engine's own marks and from the transactions its wrappers pass to the store,
and none from what a verb returned:

- The event that started a task. At each applied commit under a `bind` mark, each task key among the commit's
  puts is mapped to the event the mark names; a key already mapped keeps its event. `bind` puts a task only
  where it makes one, so the map holds, for each task, the event from which `bind` made it.
- The attempts left open. An operation's id joins the set at the end mark of a `dispatch` whose own applied
  commit put the operation `Dispatched`, where the store still holds it `Dispatched` at that mark; an id stays
  in the set for the rest of the run. The engine reads the stored operation through the observer's handle, with
  the oracle on and off. The marking `dispatch` is the one whose own commit put the mark, a first mark or a send
  again's mark alike, so another slot's `dispatch` that the engine runs inside the marking call adds nothing
  where its own commit put no mark, and adds the operation at its own end mark where its send again's mark
  applied and the operation still reads `Dispatched` there.

Neither value enters a decision of the schedule or records a decision, and neither draws from a stream. A run
that the oracle passes therefore has the same digest and the same witness counters with them and without them,
and with the oracle on and off. A run that the oracle stops at its first violation can end with another digest
and other counters than the same run with the oracle off. The two values are the field `paths` of the change
point, and the one call of `evaluate` that runs the state functions on a change runs the rule on it, in every
case of every scenario; the oracle's switch turns it off with the rest. A change point that a test or an
acceptance case builds by hand passes `None` and judges no fact, apart from the edited-value case's edit of the
rule, which passes an empty `Paths`: its snapshot holds a receipt with no entry, so no standing entry needs the
map. The rule adds no store read and no snapshot to a judgment: it reads the snapshot the judgment builds, which
holds the trace entries. Outside a judgment the engine makes one key read through the observer's handle at the
end mark of a `dispatch` whose own commit marked its operation.

The acceptance cases. Since this entry the edited-value case of
`30-the-effect-row-case-the-two-acceptance-cases-and-their-witne.md` holds sixteen edits: the sixteenth passes
the `confirmed` snapshot to `fact_paths`, which rejects it by `I11.W5` alone, so its witness `edits.rejected`
counts sixteen. The all-words case's list of functions that must count a premise gains `fact_paths`.
`replay_cases::CASES` of `30-replayable-acceptance-cases-and-receipt-witnesses.md` holds a third entry beside
the two acceptance cases, the planted control of invariant 11 of `194-a-planted-writer-that-records-no-cause.md`.

What the rule judges and what stays with a reader. The rule judges the facts a snapshot holds, and every applied
commit has its snapshot, so no stored state of an operation goes unjudged. The rig's destination gives no
definite refusal, so no run stores `Failed`, and the rule's unit cases alone reach that form. No committed case
observes the following, which a reviewer's reading holds: a rule judged at the commits that store an outcome
alone; a map that takes the event of a later `bind`; that the map and the set feed no draw, which the recorded
comparison of report lines shows; that the rule builds no snapshot and holds no loop over causes; the walk's
faults for a dangling key and a cycle, which reach `I11.W7` by the arm the planted case reaches for an entry
with no cause; a path that reaches the right event through another task's entries; an entry put by an earlier
call than the one that stored the fact; an error's entry once its `Unknown` is replaced outside the set; a
send again of another slot whose own mark applied inside the marking call and that joins the set at its own end
mark, since the scripted case of a nested `dispatch` holds two that commit nothing; a mark read from a commit
that the store refused, which needs a third slot's commit between a second dispatch's reads and its own mark
and which no forced grant produces; a map that takes the task keys of a `bind` commit that did not apply, which
names tasks that no snapshot stores; and a
missing entry in a committed run, which only the recorded scratch run without the writer of ticket 205 shows.
The rule's unit cases build each missing entry by hand. The other entries of that list stand with their
subjects: the plant's in `194-a-planted-writer-that-records-no-cause.md`, the witnesses' and the plans' in
`194-the-first-case-of-invariant-11-and-its-two-witnesses.md`.
A crash grant marks a slot dead and its wrappers answer each later call `Unavailable`, so a `dispatch` cut
behind its mark returns and its end mark runs, as the scripted case of episode 1 shows; a dead slot's call past
the bound of 64 panics past the end mark, and an attempt cut that way joins no set.
No rule of the rig reads an entry's `run`, `trace`, times, component, fault class or code.

The seed list. The scripted case of a nested `dispatch` holds two schedules. At seed 35 a failed read ends
the second slot's `dispatch` inside the marking call, and a planted set that took an operation at the end mark
of any `dispatch` failed it there. At seed 6 every port call of the second slot proceeds except its commits, so
its `dispatch` reaches its own mark of the operation inside the marking call and that commit fails before it
applies; a planted engine that read the mark where a `dispatch` asks its marking commit passed seed 35 and
failed seed 6 with `I11.W6`. Seed 31 failed the case's first draft, whose search took it; the case holds no
seed 31 since, and its line in `sim/seeds.txt` records that failure under the rule of
`29-the-tod-sim-binary-its-command-line-and-the-seed-list.md`, at which the seed run replays the binary's
listed cases.

The rule stands in the rig and not in the core: it needs two facts that no snapshot holds, which event a `bind`
made a task from and which attempt a call left open, and the engine knows both from its marks.
