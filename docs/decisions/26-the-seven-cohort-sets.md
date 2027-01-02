# The seven cohort sets
Area: Simulation rig

`faults::COHORTS` holds the enabled words of each cohort, in the fault table's order:

| Cohort | Words |
|---|---|
| 0 | none |
| 1 | `crash`, `reorder` |
| 2 | `duplicate`, `delay` |
| 3 | `reorder`, `delay`, `skew` |
| 4 | `crash`, `duplicate`, `skew` |
| 5 | `crash`, `delay`, `skew` |
| 6 | `duplicate`, `reorder`, `skew` |
| 7 | all five |

Each word stands in four cohorts, `skew` in five, and cohorts 3, 5 and 7 hold `delay` with `skew`. Every pair of
words stands together in one cohort at least, so a defect that needs two kinds of fault at once has a cohort,
and cohorts 1 to 6 hold two or three words, so a failing seed's words point at few causes. A profile's switch
`all_words` enables all five words whatever the cohort; cohort 0 then still runs no episode.
