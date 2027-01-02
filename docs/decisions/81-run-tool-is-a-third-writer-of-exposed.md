# `run_tool` is a third writer of `exposed`
Area: Tasks, ledger and gate

Decision 13 of the tasks, ledger and gate specification and its record G-1, and "Two facts on a task record what
it took in and read, and `read` commits them"
(`docs/decisions/63-two-facts-on-a-task-record-what-it-took-in-and-read-and-read.md`), name two writers of
`Task.exposed`:
`bind` on the task it creates from an event, and `read` where its served record owes the fact. `run_tool` is the
third. Its one fenced commit puts the task row as it read it with `exposed` true, under the version it read, also
where `exposed` was already true, beside the call's `Open` wait and its call note. So `exposed` is stored when
`run_tool` returns an id, and also when it returns a submit's error, before the run can read any output of the
tool: a tool's output is untrusted content, and the fact stands before the content can reach the run. Like the
other writers, the commit lowers no fact. The put of the task row under its version also makes a dispatch mark
that read the task before the tool call conflict and judge again, so a task that holds `read_private` and then
calls a tool passes no dispatch mark. A tool's result, delivered as an intake event, sets no fact itself; the
`read` that serves that event to the run sets `exposed`, as for every event.
