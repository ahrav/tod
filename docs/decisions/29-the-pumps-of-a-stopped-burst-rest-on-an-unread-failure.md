# The pumps of a stopped burst rest on an unread failure
Area: Simulation rig

The probe step of ticket 29 planted kernels that answer a source with a stored failure, inside its staleness
bound, with another state than `Unreadable` (I5.f, which `i5_e` judges). Over seeds 0 to 63 they turned
`sim::i1::` and the digest case red and left `sim::i5::` green on all 64 seeds: its runs hold five failed source
reads, and a pump's retry cleared each stored failure before the probe slot was picked. Invariant 5 is read by
the prefix `sim::i5::`, so that case has to reach the state itself. The lead ruled on the request
`29-probe-i5f` that the change enters ticket 29 with a bound of 940 production lines.

In a stopped plan a step of either pump now also rests, where it starts, while a source's cursor holds a
failure that the probe slot has not read at the run's present count of applied commits and store time. The
probe step keeps what it saw at its
last probe of each source in a map that it shares with the pumps' holds; a probe answered
`Contended` writes nothing there, as before. Once the probe slot has read the failed source, the pumps take it
up again. Case I1 and the digest case run interleaved plans, whose pumps never rest, so their runs are
unchanged: their 128 report lines over seeds 0 to 63 are byte-equal before and after.

The hold orders new pump steps only: a pump reads it where its step starts, and an `intake` already on the
stack runs on. Where a nested pump stores a failure inside the running intake's source read, the running
intake's commit meets the cursor's new version, and its retry inside the same verb reads the source and clears
the failure with its commit before any probe runs. By the kernel's chunk loop the next chunk of an intake whose
`ack` nested the failing pump clears it the same way. In the registered case such a schedule needs a failed
read and an ordered nested step in one run, which cohorts 3 and 7 enable, and there a failed read can end with
no judged probe, so `probe.failure_stored` stays a sampled witness. The test
`an_intake_in_flight_clears_a_nested_pump_s_failure_ahead_of_any_probe` of `scenarios/burst.rs` pins the retry
at seed 561 of case I5's scenario, whose plan orders one pump's step inside the other pump's read, with the
nested read's failure forced.

The engine counts the end of a probe of a source whose cursor holds a failure as a change. A probe applies no
commit, and the fault phase ends once every slot has idled with no change since; without this rule it ended
with both pumps at rest, and the retry fell into the liveness phase, where no fault lands.

A judged probe of a source whose cursor holds a failure, with the store's time at or before the staleness
bound, counts the witness `probe.failure_stored`. It stands in the sweep's list of `tests/intake.rs`, where no
row names a prefix, and in the list of items that case I5 reaches in its own runs.

Measured once with the release binary over seeds 0 to 63: all 192 runs pass on the reference kernel. In
`sim::i5::` the digests of seeds 21, 23 and 58 change and the other 61 stay; seed 23 counts
`probe.failure_stored`, and at seeds 21 and 58 a probe of the failed source is judged past the bound, where
`Stale` and `Unreadable` are both allowed. The planted kernel that answers `Quiet` or `Busy` turns `sim::i5::`
red at seeds 21, 23 and 58, and the one that answers `Stale` at seed 23. The reach rests on the fault plan's
rate: five failed source reads in the 64 runs of `sim::i5::`, one of them probed inside the bound.

This entry adds to `29-the-burst-cases-their-plan-and-the-probe-step.md` and replaces none of it.
