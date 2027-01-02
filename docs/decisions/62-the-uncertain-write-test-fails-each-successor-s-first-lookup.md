# The uncertain-write test fails each successor's first lookup
Area: File destination

This entry adds to `62-a-file-under-the-package-tod-s-tests-implements-the-destinat.md`, whose script stands.
`publisher::uncertain_write` places a fifth fault beside the four of that script: the wrapper answers
`Unavailable` to each successor's first `lookup`, before the file is called. The successor's first call,
`dispatch` at the dispatch cut and `reconcile_task` at the reconcile cut, returns `Unavailable`; the operation
then still reads `Dispatched` with no receipt, the wrapper's fault reads as taken, and the successor's log holds
that one `lookup` and no `deliver`. The same call again finds the line, and the script goes on as before, so the
file ends with the same three lines.

The reason is a measurement of the ticket's probe step. A kernel that reads a failed lookup as a write that
never landed, in `dispatch` and in `reconcile`, was planted in a scratch tree, and every test of the workspace
passed over each of the two: the wired case at four seeds, and one run of the workspace under nextest. No case
held the rule that a send again follows a lookup that found none, and that a failed lookup ends a reconcile
with `Unavailable`, against a lookup that fails. With the fault placed, both planted kernels fail the case at
each of the four seeds, at the first call's answer.

The fault stands in this case because its successors are the callers whose lookup decides between a
confirmation and a second send, over a destination that outlives the holder. A second case in the same file
would share `TOD_TEST_DESTINATION` with the graded one, and the kernel's own cases over the in-memory
destination belong to the ticket that owns them.
