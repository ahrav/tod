# Wait oracles match the compartment
Area: Simulation rig

The registration and final-snapshot checks use the compartment rule in
"The scope bounds a flagged claim, and the compartment bounds a completion".
Two events can share a correlation id across compartments. Only the event in
the wait's compartment can complete it.

This replaces the registration premise in "The two call rules judge a step's
one commit and a registration" where it matches a pending
event. It also replaces the event matches for `end_waits` and
`lost_completion_pending` in "The end conditions, and how a row and a task are
found". Each match requires equal compartments in addition to its existing
correlation id, status and task-binding checks.

The registration rule also judges the stored wait: a wait that a
`register_wait` stores, or that a `commit_step` stores under the lease's task
(its key absent from the start snapshot and present after the call's commit),
must stand in the compartment of the lease's task row in the start snapshot,
and a wait in another compartment fails the rule under the clause
`registration` at the wait's key with no premise counted, because the
final-snapshot matches read the stored wait's compartment, so a kernel that
stored a wait elsewhere would take a lost completion out of the count with no
violation.
