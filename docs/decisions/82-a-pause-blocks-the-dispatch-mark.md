# A pause blocks the dispatch mark
Area: Worker loop

This replaces the statement that a paused store sends no effect in
`82-a-pause-stops-no-worker-in-this-increment.md`. Dispatch checks the pause when it commits the mark for
each send, including a repeat send. A mark committed before the pause still authorizes its one delivery, as
`70-bind-and-the-dispatch-mark-honor-the-store-s-pause.md` specifies. The pause still blocks task creation by
`bind`. `82-either-worker-entry-point-requires-pause-enforcement.md` replaces the original decision's trigger
for extending the pause to claims and to a run's model and tool calls.
