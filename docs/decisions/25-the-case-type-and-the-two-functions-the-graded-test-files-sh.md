# The case type and the two functions the graded test files share
Area: Simulation rig

A case is a name, which is its full libtest path, the invariant it gives evidence for, and a function from a
seed and an oracle switch to a report. The oracle reads a run and never steers it, so a case whose run meets no
oracle violation gives one trace digest and one set of witness counters with the oracle off and on. A violation
fails the run with the oracle on, which can then stop short of the other run, so its digest and counters can
differ; the sweep still reports each difference beside the failure. A run with the oracle off still fails on a
bound or a panic. Which checks the switch turns off is the engine's entry. Two functions of `tod_sim::report`
stand once for both graded test files.
`run_case` runs the case that a list holds under a given name with the whole oracle on. It takes the seed as
the value its caller read, or the caller's parse error as text, so no other unit imports a type to report a
failed parse. It writes the report line to the caller's writer and returns the report. It returns a text in
place of the report, before it writes anything, where the list holds two cases of one name or none of the given
name, the seed did not parse, or the report names another case or seed; after the line, the failure text where
the case failed; and where the writer fails, for a passing case too, the writer's error with any failure text
behind it. `sweep` runs a list of cases for
seeds 0 to 63 with the oracle off against a list of required witness counters, each with the case prefix it
must occur in, or none for any case of the list. For one seed of each case, which its caller passes, it also
compares the oracle-off and oracle-on runs: the oracle-off run is the loop's own where the seed lies in 0 to 63,
and a run of its own otherwise, whose witnesses count toward no requirement. It compares the digests and the
witness counters of the two runs, and
checks each required premise count on the oracle-on run, which must be one at least in every case under its
prefix. It returns one entry for each requirement that is missing or unequal, one for each failed run, and one
for each report of another case or seed, whose run it leaves out of every comparison. The entry of a failed run
names the case, the seed and the oracle mode; for the oracle-on comparison run, which both replay commands
reproduce, the failure text follows on the next lines. The entry of a report of another identity names the
requested case and seed, the oracle mode, the returned case and seed and any failure id the report carries, and
prints no replay command. A list that holds two cases of one name returns that one line, and no case runs.
