# The oracle switch and the cost of a snapshot
Area: Simulation rig

With `Oracle::Off` the engine builds no snapshot and evaluates no predicate, call rule or end condition, so no
premise or accepted state is counted. Every read that a decision or a witness counter uses is still made: the
stored task and operation reads of a call's context, the scan of the stored instants where the plan enables
`delay`, the event scan for a cancelled plan at a `deliver` of a `dispatch`, the cursor and acknowledged
positions around a call, and the role steps' own reads. So the digest and every witness counter are equal both
ways for a run whose oracle-on side meets no violation (a failure ends the oracle-on run early), which
`one_seed_gives_one_digest_and_the_oracle_switch_changes_neither_digest_nor_witnesses` pins for six seeds. The
switch turns off the predicates, the call rules and the end conditions alone: every other failure, such as a
bound, a panic, `not-live` or an unclassified error of a role step, fails a run with the oracle off too.

Decision 14's measurement. One snapshot built by `World::snapshot` with one predicate pass through
`engine::evaluate` (the three state functions and the four step functions over a difference of one record) was
timed over 300 changes on a world of 99 records (the fixture's 3 scopes, 2 cursors and 90 subjects, with 4
tasks and 4 pushes), on the aarch64 build host: 0.41 ms in a debug build and 0.023 ms in a release build. The
estimate was 2 ms and 0.15 ms. The debug figure stands below 2.5 ms, so the engine evaluates every function on
every change, with no cut by the record kinds a difference touches. The timing program stood outside the
repository, since the rig reads no host clock.
