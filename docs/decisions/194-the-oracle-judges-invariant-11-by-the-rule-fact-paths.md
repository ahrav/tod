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
than `Dispatched`. An operation may hold both. An open attempt and a later `Unknown` of one operation are one
error, since the same entries stand for both in the fixed case of invariant 11.

The entries. An entry stands for a fact where its `task` is the operation's task, its `inputs` hold the
operation's key, and it has the kind label `receipt` and no failed outcome for a receipt, or a failed outcome
for an error.

The clauses. `I11.W5` names a receipt with no standing entry, and `I11.W6` an error with no standing entry;
each concerns the operation. `I11.W7` names a standing entry whose walk does not return the stored event that
the engine's map holds for the entry's task; it concerns the entry. A walk that returns a fault, a legacy root
or another event fails it, and so does a task the map does not hold. Every standing entry is judged, so one good
entry hides no other. The walk is the core's `causal_root` (issue 191), called once for each standing entry;
the rule holds no loop over causes and no rule of which record kinds start a path.

The two values, each read from the engine's own marks and from the transactions its wrappers pass to the store,
and none from what a verb returned:

- The event that started a task. At each applied commit under a `bind` mark, each task key among the commit's
  puts is mapped to the event the mark names; a key already mapped keeps its event. `bind` puts a task only
  where it makes one, so the map holds, for each task, the event from which `bind` made it.
- The attempts left open. An operation's id joins the set at the end mark of the `dispatch` whose own applied
  commit put the operation `Dispatched`, where the store still holds it `Dispatched` at that mark. The engine
  reads the stored operation through the observer's handle, with the oracle on and off. The end mark of another
  slot's `dispatch` of the same operation, which the engine may run inside the marking call, adds nothing.

Neither value enters a decision of the schedule or records a decision, so a run's digest is the same with them
and without them, with the oracle on and off. The two values are the field `paths` of the change point, and
the one call of `evaluate` that runs the state functions on a change runs the rule on it, in every case of every
scenario; the oracle's switch turns it off with the rest. A change point that a test or an acceptance case builds
by hand passes `None` and judges no fact, apart from the edited-value case's edit of the rule. The rule adds no
store read and no snapshot to a judgment: it reads the snapshot the judgment builds, which holds the trace
entries. Outside a judgment the engine makes one key read through the observer's handle at the end mark of a
`dispatch` whose own commit marked its operation.

What the rule judges and what stays with a reader. The rule judges the facts a snapshot holds, and every applied
commit has its snapshot, so no stored state of an operation goes unjudged. The rig's destination gives no
definite refusal, so no run stores `Failed`, and the rule's unit cases alone reach that form. No committed case
observes the following, which a reviewer's reading holds: a rule judged at the commits that store an outcome
alone; a map that takes the event of a later `bind`; that the map and the set feed no draw, which the recorded
comparison of report lines shows; that the rule builds no snapshot and holds no loop over causes; the walk's
faults for a dangling key and a cycle, which reach `I11.W7` by the arm the planted case reaches for an entry
with no cause; a path that reaches the right event through another task's entries; an entry put by an earlier
call than the one that stored the fact; and an error's entry once its `Unknown` is replaced outside the set.
A crash grant marks a slot dead and its wrappers answer each later call `Unavailable`, so a `dispatch` cut
behind its mark returns and its end mark runs, as the scripted case of episode 1 shows; a dead slot's call past
the bound of 64 panics past the end mark, and an attempt cut that way joins no set.
No rule of the rig reads an entry's `run`, `trace`, times, component, fault class or code.

The rule stands in the rig and not in the core: it needs two facts that no snapshot holds, which event a `bind`
made a task from and which attempt a call left open, and the engine knows both from its marks.
