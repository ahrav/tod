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
