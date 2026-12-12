# The oracle's unit tests run each function over a table of its inputs
Area: Invariant tests

A probe planted defects in the oracle, one at a time, and ran the unit tests against each. One edit of one
passing history for each check left about half of the hand-written defects unseen: a defect that makes a check
depend on one more input (the state of the wait's task, a second event, the binding of an event, a destination
with no log) passes every single edit that keeps that input fixed. So each function also runs over every
combination of the inputs its clause names, and each case compares the clauses and the counts with a table
written from the decision text above: positions and event sets for `i1_a`, `i1_b` and `end_intake`; event and
wait for `i3_a`; cursor, stored failure, pending event, age and answer for `i5_e`; wait states, times and
deadlines for `i3_c` and `i3_d`; task states and tokens for `i6_h`; state pairs and changes for `i2_a`; lease
task, token, difference, send and held write for `i6_c`; operation, task, receipt, write and send for `end_operations`; wait and
completion for `end_waits`; task, plan and a pair of rows for `end_work`. One case a kind strips every record
kind its functions do not name and compares the whole result with the full history's. The single edits stay,
since each names the check it breaks. A table covers the inputs it lists and no others: a defect that reads an
input outside every table still passes, and the pull request of the probe states the measured share.
