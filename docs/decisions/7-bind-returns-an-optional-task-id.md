# `bind` returns an optional task id
Area: Kernel verbs

The table of decision 8 gives `bind` a task id, and the text under it has an event that stays unbound. `bind`
returns the task the event names; otherwise the task of the registered wait that carries the event's correlation
id; otherwise, for an event with no correlation id, a new task. An event with a correlation id and no registered
wait stays `Pending` and starts no task. `Option<TaskId>` states both: `Some` for the task the event is bound to,
`None` for an event that stays unbound.
