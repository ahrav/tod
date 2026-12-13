# A pause stops no worker in this increment
Area: Worker loop

In this increment `claim` takes no pause into account, and a run's model and tool calls go on under a pause. The
pause of #70 still blocks a `bind` that would create a task and each new dispatch mark, a repeat send's among them,
so a paused store makes no new task and commits no new dispatch mark. A mark that committed before the pause still makes
its one delivery, as `70-bind-and-the-dispatch-mark-honor-the-store-s-pause.md` keeps it. A worker that holds a run
relays its reads, steps and waits as before. The take-in's case
`take_in_binds_and_settles_what_was_left_pending` shows the bind's half: under a pause of the store's scope the
take-in creates no task, and after the resume the next take-in binds.

This answers the first half of #53's OQ7 for this increment; unit U4's entry holds the second. Rule S10 (one command
pauses everything) is held by C3 of the specification (#72) until then: no command of the binary starts a run or a
worker, and every peer of this increment is scripted. The question is decided again at the blocking condition of
the specification's Out of Scope (OQ2), the first point at which a real run can act under a pause.
