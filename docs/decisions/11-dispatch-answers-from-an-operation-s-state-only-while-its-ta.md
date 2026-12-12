# `dispatch` answers from an operation's state only while its task stands unchanged
Area: Kernel verbs

This entry extends the bullet on `dispatch` in "The reference kernel's verb bodies". `dispatch` reads the task,
refuses it when cancelled and checks the fence, then reads the operation. Where the operation is `Unknown`,
`Confirmed` or `Failed`, the answer comes from the operation's state alone: `OutcomeUnknown` for `Unknown` and
the state for the other two. Before it gives that answer, `dispatch` reads the task's version again. Where the
version changed since the first read, the plan starts over from fresh reads, within the verb's bound of eight
attempts, so a cancel committed between the two reads returns `TaskCancelled`, as decision 8 has `dispatch`
refuse a cancelled task ahead of everything else. Where the version stands, the answer rests on a task and an
operation that held together at one instant, and the call commits nothing. This is the pattern
`request_effect` uses before it returns the id of an operation past `Intended`. Without the second read, a cancel
and a `reconcile` between the two reads let `dispatch` answer `Confirmed` although the caller never held a
current lease while the operation stood confirmed.
