# A first sighting is reported by the service itself under TOD_TRIAGE=rule
Area: Service

Ticket 756, an addition to the triage of issue #533. One setting has the service judge its bundles by a rule on the key
alone, with no session, no child and no model call. The key is the build, the seed and the invariant.

## The rule and what it rests on

A first sighting of a key is reported, each later delivery of it is a `repeat` that cites the report, and an empty
delivery is `quiet`. That is the landed course (`522-a-held-report-ends-its-finding-s-later-tasks-as-repeat.md`) with an
agent that always answers `new`.

The choice rests on an observed tie. In two passes of the triage comparison over one set of planted defects the agent
gave the same reports as this rule, passed over the same repeats and got the same score in review minutes, a figure of
fixed weights and not of a reader's measured time. A tie is no proof that the two are equal, and a failure that nobody
planted has shown neither better.

## The setting

`serve::agent::ruled` judges two names ahead of the root's making, in any build, with the feature `agent` or without.

| Name | Form |
|---|---|
| `TOD_TRIAGE` | the one value `rule` |
| `TOD_REPLAY` | optional: at most 512 bytes of printable ASCII that hold `{seed}` |

Beside `TOD_TRIAGE` the start needs `TOD_SPEND_CAP`, since the root stores the cap, and reads `TOD_PROJECTS` as before.
Each of the other eight of the agent's nine names ends the start, set to an empty value too, so one unit says one thing:
`tod serve: agent: TOD_TRIAGE: beside TOD_AGENT`. `TOD_REPLAY` with no `TOD_TRIAGE` ends it with
`tod serve: agent: TOD_REPLAY: without TOD_TRIAGE`, whatever else is set. The other lines are the landed `absent` and
`outside its form`, and `TOD_PROJECTS` keeps its own, such as `one name twice`. The name that no value of the agent may hold
can stand in `TOD_REPLAY`, whose form is the table's alone. With both names unset the landed judgment follows. A library
caller meets the same: `agent::judged` begins with `ruled`, and `wire` refuses an agent beside a rule, or a cap of 0.

**No agent is no longer no triage.** Whether a service has the triage source is read from the configured cap
(`Layout::triage_cap`) for the two compares with the stored rows and for the worker's list. `Stepper::for_projects` takes
`None` for a service with no triage, and no longer reads it out of a policy or a project. The door, the alerts and the
health document follow that list, so they read as a configured service's do. What tells the two modes apart is the unit's
environment and the member `by` of a report.

## The peer

`serve::peer::by_rule` drives the landed course `Triage` inside the process, one move for each reply of the relay. It
reads the task's authority and its snapshot at the submit, as a launch does, and no store behind it. Where the course
asks a session, the peer hands it `{"act":"new"}`. The worker keeps the lease, the turns, the deadline and the stop.

- **A failed read is no absent report.** A failed read of the authority or the snapshot leaves the launch's line,
  `tod serve: task <id>: no session is launched: ..`, and no step is asked. A failed read of the first report is a refusal
  other than `Denied`, and the course ends there.
- **A run that ends with no step** leaves `tod serve: task <id> ended with no result: host`, also where the worker ended
  it. So a stop of the service can leave this line for the one task at work. The next grant begins from the rows.

## The two members

A report of this mode gains `"by":"rule"` and, where `TOD_REPLAY` is set, `"replay":"<line>"`. They stand last, behind
`home` and `cited` too, by the rule for `v` 1 of `607-each-judgment-names-its-task-s-project-and-the-projects-whos.md`.
A `repeat`, a `quiet` and each judgment of the agent's road keep their bytes.

The line is for a person, to be run at the build of the deployment's own record that the name in `observed` matches: a
sender wrote that name, so it is no path, address or revision by itself. Each `{seed}` becomes the seed's decimal digits,
and nothing else of a sender enters the line: a person pastes it into a shell, and no list of letters makes a sender's
word safe at every place of it. The service never runs it.

## From the agent to the rule and back

Both roads share the stored rows, so a root changes hands at a stop. An `Intended` judgment of the other road is sent as it
was composed, and a `Dispatched` one is settled under its id (`523-a-killed-run-is-finished-from-the-task-s-own-rows.md`).
The agent's directories `var/tod/agent` and `data/sandbox` stay as they are.

**An open wait is refused.** The rule has no store of jobs, and the worker would take a job at work for gone. So a start by
the rule compares the stored cap and reads the body of each stored wait on the held store as it stands. Both come ahead of a
pending layout step, of the client's directory, of each reference and of the sink's repair. The first checks of the stores,
the spool and the sink come ahead of both, each with its own line. At an open wait the start ends at status 1 with no row
changed: `task <id> holds an open wait, which TOD_TRIAGE=rule does not carry: the root goes on with the agent until that wait
has ended`. Every task of a root with a triage source is a task of triage, so the read asks for no source. A failed read of the
waits ends the start too. The read holds every wait in memory at once, one for each replay job that the root ever had.

## An earlier build

It does not know the setting. Under this mode's unit it ends ahead of any path, by `TOD_SPEND_CAP` alone: at
`TOD_AGENT: absent`, or at `the feature agent: absent from this build`. With no name set it refuses the root as an
unconfigured start does, by the line on the stored cap. With the agent's names and that cap it serves the root as before.

## Sentences that this file narrows

- `550-a-service-configured-for-the-agent-holds-two-sources-and-ano.md`: what it says of a configured service's root,
  sources and scopes holds under the rule too. What it says of the runner, the adapter and the policy holds for the agent, as
  the one `tod peer` of each grant does (`551-a-triage-session-is-handed-the-prompt-and-three-typed-values.md`).
- `550-the-agent-s-names-the-construction-site-and-its-working-figu.md`: a build without the feature `agent` refuses each name.
  Beside `TOD_TRIAGE` it takes `TOD_SPEND_CAP` and `TOD_PROJECTS`.
- `607-each-judgment-names-its-task-s-project-and-the-projects-whos.md`: a task of the triage root writes the landed bytes on
  every root. That holds for the agent; a report of the rule has the two members there too.
- `605-a-project-is-a-scope-and-a-source-cursor-below-the-triage-ro.md`: `TOD_PROJECTS` with none of the nine names is
  refused. With `TOD_TRIAGE` it stands beside `TOD_SPEND_CAP` alone.
