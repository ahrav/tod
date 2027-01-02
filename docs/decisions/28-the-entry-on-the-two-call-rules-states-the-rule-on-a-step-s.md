# The entry on the two call rules states the rule on a step's waits once
Area: Simulation rig

This entry corrects one sentence of `27-the-two-call-rules-judge-a-step-s-one-commit-and-a-registrat.md`, in its
paragraph on a `commit_step` mark with no lease that a caller builds by hand. That file reads as it landed, and
every other sentence of it stands where no later entry replaces it.

The landed paragraph states the rule on such a step's waits twice. Its first statement is "its waits are judged
by their keys". Its second is the sentence "A wait is judged by its key alone because `after` alone cannot tell a
wait this step wrote from one an earlier registration kept; telling them apart needs the snapshot before the
commit, which decision 7 does not pass (request `27-review-rulings`)."

The corrected sentence is: "Telling a wait this step wrote from one an earlier registration kept needs the
snapshot before the commit, which decision 7 does not pass (request `27-review-rulings`)."

The reason is the local review of pull request 115 at 2a2e940, whose fourth point ticket 28 took: the entry
states the rule on a step's waits once. The first statement is the rule, and the corrected sentence keeps the
cause alone. The rule is unchanged. Ticket 28's first engine commit made this correction inside the file of
ticket 27. A landed entry keeps its bytes, so the correction stands here.
