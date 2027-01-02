# A root may hold the rule of the first report and the agent together
Area: Service

Ticket 832, an addition to the triage of issue #533 behind `756-a-first-sighting-is-reported-by-the-service-itself-under-tod.md`.
The rule writes each first judgment at once and with no model. The agent is kept for one later turn, an investigation of a
finding whose first report stands. For each grant host code reads the task's rows and picks the runner.

## The two runners and the pick

`ChildRunner::with_second` takes an `InMemoryRunner`, here the rule's, and a function that answers whether the child runs a task.
`Agent::made` installs both. The second runner stands inside the landed adapter because no text under `crates/tod/src`
implements a port (`655-no-text-under-the-package-tod-s-src-implements-a-port-of-the.md`).

- **The order of a submit.** An id that the child's map holds, an id that the second runner holds, the pick, then the acceptance,
  all under the lock on starts. Only a child starts the reaper and takes a launch. Each runner keeps its own 64 ended runs, so the
  two keep up to 128, and the port asks for 64 at the least.
- **A failed pick** is `Unavailable`. It accepts no run, leaves the id free and ends the grant as `NotStarted`, with the landed
  line of a launch that failed, `tod serve: task <id>: no session is launched: ..`. A first report by a session and an
  investigation by the rule are both wrong, so it falls to neither.
- **What it reads.** `serve::peer::investigates` reads the task's row and the wait under `judgment::investigation_wait`. The child
  runs the task where that wait is bound to it and reads `Completed`, and `grants_since_step` is at most 2. The rule has each other
  state. So a third grant with no step ends an investigation that two sessions left without one.
- **What it takes as given.** The code that stores such a wait does so for a task alone whose report reads `Confirmed` and that has
  no other open wait. Nothing stores one yet.

## The settings and the start

With `TOD_TRIAGE=rule`, each of the eight names of the agent other than the cap, set to an empty text too, asks for the agent,
and the landed judgment then reads them all. The cap, `TOD_PROJECTS` and `TOD_REPLAY` ask for none. A library caller's two caps
have to be equal: `tod serve: agent: TOD_SPEND_CAP: differs between agent and rule`.

A start with both takes the order of the rule's start, and asks for no open wait, since its worker carries them. Behind the
listener and ahead of a pending layout step, the sink's repair and the connection rows it looks whether a unit shows the
agent's program and whether a child would inherit a descriptor. On a fresh root both looks come ahead of `data`. The directories
of the agent and the store of jobs are made behind them. A refusal of `data/sandbox` can leave a directory that this start made.

## Limits

- No session starts on such a root yet, and no finding is investigated, as under the rule alone. It touches no promise: the
  runbook claims no investigation of such a root.
- A root that goes back to the rule alone is refused while a wait is open. That is the landed refusal and touches no promise. No
  wait of an investigation can be the open one, since none is stored.
- Beside another thread's `answer` or `stop`, an ended run can leave the second runner between `submit`'s look at its id and its
  check, and the id is then new there with no pick. It touches no promise: each grant of the service has an id of its own, and
  one thread makes its calls.

## Sentences that this file ends or narrows

- `756-a-first-sighting-is-reported-by-the-service-itself-under-tod.md`: "Each of the other eight of the agent's nine names ends
  the start, set to an empty value too, so one unit says one thing". It ends, and the line `TOD_TRIAGE: beside TOD_AGENT` with it.
- The same file: "`agent::judged` for an agent alone". It answers for an agent beside a rule too.
- The same file: "So a start by the rule reads each stored wait and ends at an open one". That is of the rule alone.
- The same file: "A run of the rule makes no call, so its worker gets no look and waits for no room." That is of the rule alone. A
  worker of both has the agent's look, and with no model call on such a root yet the window has room.
