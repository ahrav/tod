# The cancel walk processes each task once
Area: Tasks, ledger and gate

`cancel_task` keeps the set of tasks it has visited and skips a task it meets again, so a parent cycle that stored
rows hold ends the walk, with every task it reached `Cancelled` or `Done`. This replaces, in
`57-lease-renewal-the-work-queue-the-wake-context-and-a-cancel-t.md`, the sentence that the walk keeps no visited
set because no verb can make a parent cycle. No verb makes one still, but `tod cancel` runs the walk over any store
an operator names, and a row written outside the verbs can hold one; without the set such a walk never returns. The
set costs one entry per task of the tree. Parent-first order, the order inside a node (the task's commit, then its
waits in batches) and the answers for a `Done` root and a live task at the last token stay as they were.
