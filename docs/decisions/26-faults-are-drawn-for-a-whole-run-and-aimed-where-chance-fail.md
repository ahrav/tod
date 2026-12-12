# Faults are drawn for a whole run and aimed where chance fails
Area: Simulation rig

Decision 5 of the simulation rig's specification, as the fault plan of `crates/tod-sim/src/faults.rs` builds it.
`seed % 8` picks the cohort. Cohort 0 is the baseline: no fault, and slots switch at verb boundaries only.
Cohorts 1 to 7 enable sets of the five fault words `crash`, `duplicate`, `reorder`, `delay` and `skew`; each word
stands in three cohorts at least, and one cohort at least holds `delay` and `skew` together. A form of the fault
table runs only where its word is enabled. A run draws one fault rate from 1/64, 1/16 and 1/4. At most three
crashes land in a run, and one slot always lives. Clock moves are `delay` forms and go to exact times: one
millisecond before, onto and past the nearest stored lease expiry, wait deadline or staleness bound.

`(seed / 8) % 8` picks one aimed episode or none: 0 and 7 none; 1 the first; 2 to 4 the second, at
`register_wait`, `request_effect` and the mark of `dispatch` in that order; 5 the third; 6 the fourth. An episode
fires in every cohort but 0 and reports its own words, and a case runs only the episodes its profile lists. A
selected trigger that a run does not reach is counted and fails nothing.

1. A crash before `deliver` inside `dispatch`, on a task the workload plan does not cancel. Words: `crash`.
2. At the commit of a fenced verb, the store clock passes the holder's expiry and the other slot claims the task
   before the commit proceeds; the holder's retry runs with no drawn fault while its frame stands, up to the next
   step of the loop. `commit_step` is left out, as decision 5 rules, since its one commit holds the task and the
   version guard refuses it whatever the fence does. On the reference kernel the task-version guard also refuses
   the stale write of the three aimed verbs; `26-how-each-episode-meets-its-trigger.md` says what the episode
   shows. Words: `reorder` and `delay`.
3. A crash of a task's first holder after its claim applied, then a refill and the store clock past the stored
   expiry. Words: `crash` and `delay`.
4. A lost answer on the first `deliver` of a task the workload plan cancels. Words: `duplicate`.

A run's report lists the words whose fault changed an event; a fault that changed nothing is absent.
