# The staleness bounds of the burst fixture
Area: Simulation rig

The ticket of the `burst` cases leaves `stale_after_ms` and the plan's sizes to its implementer, to be judged by
the sweep's counters of row 8. `alpha` takes 60,000 ms and `beta` 30,000 ms. Both cursors are created at the
store's start, so `beta`'s bound lies ahead of `alpha`'s while `beta` stays unread, and the drawn clock moves of
the `delay` cohorts, which go one millisecond before, onto and past the nearest stored instant, reach `beta`'s
fixed bound first; a later move reaches `alpha`'s bound, which each good read moves on. No planned clock move is
built.

With these values the sweep over seeds 0 to 63 with the oracle off counted, on the head that added them:
`row8.at_bound` in 18 seeds of the first case, 11 of the second and 27 of the digest case, and
`row8.past_bound` in 16, 12 and 26 seeds. Each case's largest count of liveness port calls over those seeds was
123, 101 and 153, under the smallest bound of 240 that a plan of 20 pushes gives.
