# One intake path a project behind the gate, and the path alone picks the source
Area: Service

Ticket 606, milestone SU2 of issue #603. On a root that holds projects, the admitted path alone decides under which
project a bundle is stored, bound and paid for. The worker and every reader of a source cover each project's source. The
launch refuses a task whose scope reads beyond the task's own compartment. This file stands beside
`605-a-project-is-a-scope-and-a-source-cursor-below-the-triage-ro.md` and ends four of its statements, named below.
A root with no project keeps every answer, row and line. The launch's check alone runs for every task.

## The path word

An entry of `TOD_PROJECTS` is `name:share` or `name:share:word`. The word is 1 to 64 bytes of lowercase ASCII letters,
digits and `-`, which is one path segment. `serve::projects::judged` reads it. Behind the refusals of file 605 stand two
more, each at status 1 ahead of any path: `two entries with no path word`, then `one path word twice`. A word is
configuration alone. No stored row, report line, health member, refusal or log line holds one, so a start cannot tell
that a word moved from one project to another (SL5).

## The gate's table

| Configuration | The pairs that the gate admits |
|---|---|
| no project | the landed four |
| one project with no word | the landed four, where `POST /v1/intake` is that project's |
| every project with a word | the landed pairs of operator, health and reports, and `POST /v1/intake/<word>` for each; `POST /v1/intake` reads the gate's refusal |
| several projects, one with no word | the three landed pairs, `POST /v1/intake` for the one, and `POST /v1/intake/<word>` for each other |

`Gate::for_projects` takes the words in the order of the configuration and builds one path for each. A target is compared
whole and byte for byte. `Action` gains the variant `ProjectIntake`, which carries the place of the admitted path in that
order and has the bound of `Action::Intake`. `Gate::anchored`, `Gate::unwired`, `Action::select` and `Admission` keep
their form. The order of the gate's judgments and its one refusal stand, so the security policy's rules
`listener-private`, `gate-fail-closed` and `anonymous-refused` hold for each path. No listener and no credential is added.

## The door

One value, `serve::wire::Gated`, holds the door's projects: the service makes it beside the gate from the one configured
list, in the pass that takes the gate's words, and the door alone takes it. So the place in the action is the place in the
list. A place that the door's list does not hold reads 503 with 0 bytes behind the read of the body, and the door appends
nothing. `endpoints::handler` passes the empty value, so behind a gate that was built with words it answers 503 on each
project's path. Beside an unwired gate the service makes the list and leaves it full, and that gate admits no request.
`args::parse` gives `wire` an empty project list. Only `served` installs a configured list in `Args`; it passes the
resulting `Gated` to the handler of the same listener and returns an exit status. The public `wire` and `handler_for`
functions therefore do not give an external caller a nonempty list from one service to attach to another listener.

| Body on a project's path | Source | Key |
|---|---|---|
| a bundle, or an empty delivery of the feed `dst` | the project's | the decoded `id` |
| every other body that the door accepts | `intake` | `<label>/<64 hexadecimal digits of the content hash of the decoded id>`, 91 bytes |

- `triage::route::route` still types the body and refuses exactly what it refused. No member of a body, no header and no
  principal picks the project. The arrival names no task and no correlation id.
- The hash keeps the key inside its bound of 256 bytes for every admitted `id`. The label opens it, so a held body of one
  project takes no key of another. The envelope is stored whole and still holds the `id`.
- A held event keeps the scope and the compartment of `intake` and gets no task.
- On a root with projects the door appends nothing under `triage`. A project's arm stands inside the settled guard, so a
  post ahead of the settled write reads 503 with 0 bytes and appends nothing.

**The key space of a feed and of a job's result.** On a root with projects a feed's delivery stands under its project's
source and a job's result under `triage`, so the two share no key space. On a root with no project they share `triage`, and
so they do on a gained root under the build of ticket 605 alone. There limit L8 of ticket 552 stands, a delivery under the
digits of a job's id. A `dst` delivery that `triage` took ahead of the first gain keeps its key there, so L8 stands for
those ids behind the gain too.

## The worker's list

`Stepper::for_projects` gives the worker `triage` and then each project's source in ascending order of the labels, each with
its own budget of deliveries a pass. The list is built ahead of the gain from the configured projects. `Stepper::under`
keeps its signature and lists no project. A job's result still arrives under `triage` and settles a project task's wait,
since both stand in one compartment. Bind and spend change no line: a task takes its event's scope, and a call reads that
scope's own cap.

The loop itself takes in `intake` ahead of the worker's pass where a policy or a project stands. With neither, the worker
lists `intake` alone and the loop takes in nothing itself. The loop's call is the verb `intake`, which commits the cursor
of `intake` at each step, also with nothing unread. The commit that
`589-a-seeking-pass-spares-the-commit-of-a-fresh-good-check.md` spares is one of the worker's seeking pass, so where a
policy or a project stands it is spared for `triage` and the projects' sources alone.

## The readers of a source

| Reader | What it does for each project |
|---|---|
| the loop's alerts | raises stale-intake and old-work alerts for `triage` and for each project's source |
| the loop's rule for stepping again | an idle step that moved the cursor of a listed source, with deliveries left, takes no idle wait |
| the record of a failed append | holds a slot for each source by its id, and the operator's `status` shows it in that project's `spool` line; `tod status` over a stopped root has no such record and prints `-` there |
| `tod status` and the operator's `status` | raise and show each project's alerts, and print one further `spool` line for each project, which ends with `project=<name>` |
| `tod replace-spool` | refuses while a project's delivery is unacknowledged, counts a project's used range as used, and prints one further line for each project |

A word knows the projects from the stored rows, so it needs no name in its environment. Where those rows do not read,
`status` ends with `the status read failed`, and `replace-spool` makes nothing. Beside the texts of files 491 and 550 that
word has three, each ahead of
` found=<list>`:

- `the stored projects did not read`
- `the positions of <label> did not read: <error>`
- `deliveries of the spool's source <label> are not acknowledged (acknowledged=<acked> last=<last> project=<name>); run the
  configured service to acknowledge the deliveries, stop it, and retry replace-spool`

A caller of `serve::replace::replace` that skips the registration's check can meet a fourth, the text of file 605's check
ahead of ` found=<list>`: `the store holds more than 8 projects, the most that TOD_PROJECTS names`. The binary's word
prints that text from the check itself, behind `the stores did not open: `.

`replace` returns the landed report line, which alone holds ` retired=` and ` found=`, and behind it one line for each stored
project, each opened by a line feed. A root with no project returns the landed line alone. A source's text is escaped in
each line and refusal as `status` escapes it.

`operator::run_over` takes the projects with the readings of their sources. `None` says that the stored projects did not
read, and an empty list says that the root holds none. `status` alone reads that argument, and it prints a project's line
only where `Beside::spooled` is set. `run_with` passes the empty list, so on a root with projects it prints no project's
`spool` line. Where `Beside::spooled` is set and the fleet lists `triage`, it also leaves out the stale-intake and old-work
alerts of the projects' sources. Otherwise `status` raises and prints those alerts for each source that the fleet lists.

The landed lines that name `intake` or `triage` keep their bytes. The health document's `sources` still lists `triage` and
`intake` alone; a member for the projects is the next milestone's.

## The launch's check

At the handover the launch reads the task's scope row once. It refuses unless the publish set is exactly the private
sink's id, as ticket 551 built it, and unless the read set is exactly the task's own compartment (`Unlaunched::ReadGrant`).
A task with no row and a scope with no row read as `Unlaunched::Publish`, as they did.
The check runs for every task. The registration's check judges a project's scope at a start and at the two words over a
stopped root, and never while the service runs, so this one meets a scope that changed behind the start.

## Stored forms

No record body changes and no form level rises. The key of a held body changes on a root with projects alone, and a build
that does not know the form reads it as an opaque key. Reader and writer land together, since a root with no project
stores and serves the landed bytes. The way back from a gain is the copy of the stores of file 605 (SL10). No served root
sets `TOD_PROJECTS` under this build (SA3): a report line gains its project in the next milestone.

**Beside the build of ticket 605.** It is the one other build that serves a gained root. It refuses an entry with a word
as `outside its form`. With the words taken out it starts and takes in no project's source, and its `replace-spool` refuses
over a project's unread deliveries, which no start of it takes in. So it is no way back from this build. This build in turn
refuses a text of that build with two or more entries and no word, as `two entries with no path word`; the refusal
`TOD_PROJECTS lacks <entries>` prints entries with no word, since no word is stored.

## The reading that was weighed and left

The door could compare the admitted principal with a configured value for each project. It is not built. That would be a
mapping from a principal to an action on the host, which two landed files rule out:

- `218-the-host-holds-no-table-of-roles.md`: "IAM at the front is the one place of truth for who may do an action (D6 of
  issue #209). The front authorizes each method by IAM before it forwards a request, and the host holds no table of roles,
  no mapping from a principal to an action and no default caller."
- `218-the-principal-is-one-header-read-on-a-verified-connection-al.md`: "The host judges no form of the value."

Both keep their bytes and their force, as does the project's security policy, under which authorization is checked for each
action beside the caller's identity. A project word in the envelope is left out too: a body would then pick its own
project.

## The sentences this widens

Each is quoted whole. The published and landed texts keep their bytes. *The companion* is
`docs/properties/triage-agent-deployment.md` at commit `6619c4b34906` of the branch `tod/tod-1/shape-98`, the companion of
issue #533.

- The companion, section 2.11: "On a configured service the handler hands each body to `route` of #521 and appends the
  routed arrival under the route's source." On a root with projects the route still types the body, and the admitted path
  names a bundle's source and the label of a held key.
- The companion, section 2.11: "The loop raises alerts for `triage` alone: the held source's pending events stand by
  design, and its figures are no alarm. Where a sent bundle went is read from the two `accepted` figures; the figure of
  `triage` counts each appended job result as well." The loop raises alerts for each project's source too, and still none
  for `intake`. On a root with projects the `accepted` of `triage` counts what `triage` took ahead of the first gain and
  each job's result since. A bundle's place is read from two lines of `status`, which the label joins: `position` and
  `pending` in the line `source=<label>`, and `left` and `unread` in the line `spool source=<label> ... project=<name>`.
- The companion, section 2.11, two rows of the table of the two sources: "What the door appends under it", "a `dst`
  envelope that types as a bundle (with its finding as the one subject) or as an empty delivery; a job's result (section
  2.5)", "every other body the door accepts"; and "Who lists it", "the service's one worker", "no worker". On a root with
  projects a bundle or an empty delivery stands under its project's source, `triage` keeps the job's result, and that one
  worker lists each project's source as well.
- The companion, section 2.12: "The sum, 55,000 ms, stands 5,000 ms under the source's stale bound of 60,000 ms, which is
  left for the pass's own commits and appends." The 5,000 ms hold for a call behind a take-in of its own running pass, which
  commits each source's cursor. Behind a claiming pass that spared its commit by file 589, the stored check of `triage` or
  of a project's source can be 937 ms older than that pass, which leaves 4,063 ms. The running pass takes in again only
  1,000 ms behind the claiming one, so a call that is relayed ahead of that take-in can start 999 ms later, which leaves
  3,064 ms. The take-ins of the projects' sources stand inside this room. The figures are arithmetic and no reading. The
  room is claimed for two projects. A third to an eighth has no measurement. The assertion beside `END_BOUND_MS` in
  `crates/tod/src/serve/agent.rs` compares the 55,000 ms with the 60,000 ms and holds neither the 937 ms nor the 999 ms.
- `589-a-seeking-pass-spares-the-commit-of-a-fresh-good-check.md`: "The service keeps the rule: at 5,000 ms between two
  passes the sum is 16,000 ms plus its longest pass, and 60,000 ms less the bound of 937 ms leaves that pass up to 43,063
  ms." That covers a service with no agent configuration. The longest pass of a configured one is the 55,000 ms above, so
  it does not keep that rule, and its room is the one of the entry above.
- The companion, section 2.16: "| Tod's listener, its four endpoints and the managed front | `listener-private`,
  `gate-fail-closed`, `anonymous-refused`: unchanged by this increment | the deployment's exposure check, as #223 reads
  it; DH-1 |". The three rules stay. The endpoints are the three landed pairs of operator, health and reports and one
  intake path a project.
- `217-every-refusal-is-one-answer-and-the-gate-decides-before-a-bo.md`: "The gate decides on the request head before a
  handler runs or the listener consumes any body bytes from the TLS plaintext stream, in D5's order of issue #209: an
  unwired gate refuses; the connection is verified; the framing holds; the method and the target equal, byte for byte, one
  of `POST /v1/intake`, `GET /v1/health`, `GET /v1/reports`, `POST /v1/operator`; the principal holds; the declared length
  is within the action's bound." A gate with no project admits exactly those four pairs. A gate built with words compares
  the target with each project's path first, and `Action::select` gives the other three pairs. There `POST /v1/intake` is a
  pair only where one entry has no word. The order of the judgments and the one refusal stand.
- `217-the-seam-between-the-listener-and-the-package-tod.md`: "The listener's crate knows the four actions and no
  endpoint's behaviour; the endpoints' code stands in `tod`." The crate knows a fifth action, a project's intake, which
  carries the place of the admitted path.
- The same file: "A handler is called with the gate's `Admission`, which shows the action and the declared length, and
  with a reader of the body that yields at most that length, under the body's deadline: a body that ends short of the
  length reads `UnexpectedEof`, and a passed deadline reads `TimedOut` or `WouldBlock`, after which the connection closes
  with no HTTP byte whatever the handler answers." It holds. For a project's path the action that it shows is the fifth.
- `219-the-four-endpoints-what-each-answer-promises-and-the-sender.md`: "- `POST /v1/intake` takes one event in the
  sender's form `{"v":1,"feed","port","source","id","at","body"}`." Each project's path takes the same form, and the same
  three members are read.
- The same file: "The handler builds the arrival under the source `intake`, keyed by the decoded `id`, kinded
  `feed.<feed>`, with the body byte for byte as its payload and no subject, task or correlation id, calls the spool's
  `append` once on the producer handle, signals the loop's wake after the append returned, and answers 202 with `{"v":1}`."
  On a project's path the source and the key are those of the table under "The door", and a bundle's subject is the one that
  the route gives. The kind, the payload, the one append, the wake and the answer stand.
- The same file: "The key is one namespace across every feed of the source, and no fingerprint is kept, so the sender's
  `id` must cover every byte that matters to it." The key is one namespace across every feed of one project's source, and
  a held body's key is one across every feed of one project under `intake`.
- The same file: "Every other outcome (503, 403, an answer of the front's own, a timeout, a closed connection) leaves the
  event with the sender, which sends it again under the same `id` to the same deployment." The sender sends it again to
  the same path of the same deployment.
- `521-the-route-sends-each-accepted-body-to-the-triage-or-the-held.md`: "Equal bytes reach one source while `decode` is
  unchanged." On a root with projects this holds for one path. The same bundle on two paths reaches two sources.
- `552-the-runner-s-word-ends-the-loop-s-wait-and-the-loop-hands-ov.md`: "**L8.** A `dst` delivery under the 32 digits of a
  job's id, posted ahead of that job's result, makes the intake drop the result." On a root with projects it holds for the
  ids that `triage` took ahead of the first gain alone.
- `548-the-repository-builds-the-front-s-function.md`: "The form has one limit: a party that may call the function directly,
  or change it, can name any caller to the host." Such a party can name any project's path as well (SL4).
- `550-a-service-configured-for-the-agent-holds-two-sources-and-ano.md`: "A key is unique inside its source, and a held
  event gets no task." It holds as it stands, and the labelled key rests on it: one `id` on two paths is two deliveries.
- The same file: "On a judged service root whose store holds `triage`, `tod status` and the operator endpoint raise and
  print the stale and old-work alerts of `triage` alone." They raise and print those of each project's source as well.
- The same file: "`tod replace-spool` refuses while a `triage` delivery stands unacknowledged, and it finds nothing to
  replace only where both sources have their whole range left." It refuses over a project's delivery too, and a range that
  a project alone used is replaced.
- The same file, three rows of the table of the two modes, for a configured service: "The door", "asks
  `triage::route::route`: a bundle or an empty delivery of the feed `dst` goes under `triage`, every other accepted body
  under `intake`"; "The worker lists", "`triage`"; and "The loop raises alerts for", "`triage` alone". On a root with
  projects a bundle or an empty delivery goes under the source of the path's project, and the worker's list and the loop's
  alerts hold each project's source beside `triage`.
- The same file: "A failed append shows on the row of its own source.", and "The document shows each on its row, and the
  `spool` line prints those of `intake`." Both hold for `triage` and `intake`. The document has no row for a project's
  source, so a failed append under one shows in that project's `spool` line of the operator's `status`. A held body of a
  project's path is appended under `intake`, and its failure shows on the row of `intake`.
- The same file: "A configured service reads the cursor of `triage` for this, and a full page of `intake` skips the wait
  too." On a root with projects the loop reads the cursor of each project's source as well: an idle step that moved one,
  with deliveries left under it, takes no idle wait. The rule for a full page of `intake` stands.
- The same file: "The `spool` line of `tod status` is of `intake` alone." Each stored project has a `spool` line too.
- `551-a-triage-session-is-handed-the-prompt-and-three-typed-values.md`: "It goes on only where that scope publishes to the
  private sink's id alone and that id is not the owner's destination." It also asks that the scope read the task's own
  compartment alone.
- `491-tod-replace-spool-replaces-a-drained-spool-on-a-stopped-root.md`: "Narrowed: the word names the service's one source,
  `intake`, and reads no other." The word reads and names each stored project's source as well.
- The same file: "It asks the spool's library for a replacement of a drained, partly used spool, brings the replacement
  under the name `spool` by one exchange of two names, keeps the old spool beside it as `spool-retired-<ms>` and prints one
  line." It prints one further line for each stored project.
- `370-tod-status-judges-a-service-s-data-directory-as-a-start-does.md`: "`status` on a service's data directory, and the
  answer of the operator's endpoint to `status`, print two lines behind the fleet's lines and ahead of the `service` line:"
  One further `spool` line for each stored project stands between those two.

Four statements of file 605 end with this build: that the door and the worker send and receive bundles under `triage`; that
a third part of an entry is outside the form; that no worker reads
a project's source, so that `tod status` shows it stale 60 seconds behind the gain and "raises no alert for them", where
this build's word raises one for each stale source of a project; and that no start clears the refusal of
`tod replace-spool` over a project's delivery. A start of this build takes the delivery in, so that refusal's text now ends
as the one of `triage` does.

## Three texts of `605-a-project-is-a-scope-and-a-source-cursor-below-the-triage-ro.md` that leave the word

File 605 keeps its bytes. From this change on `tod replace-spool` no longer ends with these three texts of it:

- `the source cursors did not read: <error>`
- `the source index held another kind of record`
- the ending `keep this spool until the project's deliveries are acknowledged`

The first two leave because this ticket's read of the stored projects refuses ahead of them, with
`the stored projects did not read`. The third leaves because this ticket's worker takes a project's source in, so the text
over an unacknowledged delivery holds ` project=<name>` behind `last=<last>` and ends with `run the configured service to
acknowledge the deliveries, stop it, and retry replace-spool`.

## Limits

- **SL2.** The sessions of two projects run under one word list, one policy and one compiled goal. They differ by task and
  scope. A project's Scope row holds the root's `goal_version`, a counter, and no goal text.
- **SL3.** A finding holds no project. One finding has one `report` operation across both projects, and the later bundle
  ends as a `repeat` with no session. A sender of one project that posts another project's build, seed and invariant first
  turns that project's own bundle into a repeat.
- **SL4.** The front is the one place of truth for who posts for a project. The host cannot see a wide statement at the
  front, nor a direct call of the front's function, which can name any caller and any path. A caller so admitted on a
  project's path binds tasks under that project's share and can take that project's delivery ids first.
- **SL5.** A path word stands in no stored row. A changed word, or a change of which project has none, moves that path's
  later deliveries under another project's source and cap, and no start sees it.
  A delivery taken ahead of such a change and sent again to the same path is a second event under the project that the path
  now names, and reads the gate's refusal where it names none. Sent to its own project's new path it is a repeat, since a
  bundle's source and a held body's key rest on the project's name.
- **SL7.** A delivery that the root took ahead of the first gain and that its sender sends again behind it is a second
  event. A bundle gets a task under the project, which ends as a `repeat` with no session where the first one's report
  stands confirmed, and is judged in a session otherwise. A held body then stands twice, once under its bare key and once
  under its labelled key. An `id` sent ahead of the gain whose text equals a later labelled key makes the take-in drop
  that later held body as a repeat.
- **SL8.** The projects share one worker, which runs one session at a time, one spool with one size budget and one held
  source. A backlog of one project delays the other's sessions by the passes of its runs. A task whose calls are denied
  rests at the restart bound. Its session ends with no committed step, so a bundle of a project whose cap is spent takes up
  to 8 grants at the pace of the leases and then one behind each rest, by
  `337-claim-grants-a-task-at-the-restart-bound-behind-a-rest.md`, and each session it starts holds the one worker for its
  length. A spent cap reserves no time of the worker for the other project. A burst on one path can bring the other's posts
  to 503. The held source grows by one event for each held body of either project. The projects also share the units of each
  region's window (`TOD_REGION_UNITS`) and the listener's eight workers, so one project's sessions can make the other's
  calls read `Overloaded`, and a burst can hold the other's posts until the front's deadline.
  The worker times out a due wait that no completion matches, and cancels a gone call, only behind the unread deliveries of
  each source that it lists (files 480, 492 and 501), and its list now holds each project's source. A listed source that
  does not read holds a cancel and no timeout. The service's own producers append no completion under a project's source, so
  a backlog on one path also delays the timeouts and the cancels of the other project's tasks. The sources drain side by
  side, so the longest backlog of one source sets that delay. The positions read at a wait's first due sight hold its
  timeout, and no later delivery does. The waking pass reads the newest positions at each wake, so a steady feed on one
  path can hold a cancel at each wake.
- What waited under `triage` at the first gain ends under the triage root, with a report line of the landed bytes, and
  spends under that root's own cap (SL6 of file 605).
- **Two equal words.** `Gate::for_projects` takes the first of two equal words. A start refuses both forms of a repeated
  path ahead of it, with `two entries with no path word` and with `one path word twice`.

## The ruling

As built: the form in this pull request goes to the decision panel at the draft. It holds the path's rule with its
endpoint and the widened sentences above, the held body's key, the launch's check and the lines that show a project's
source.

Ruled on 29 December 2026. Two seats of the decision panel voted on the form at `582b894642ad`. One passed it as built,
at the lead's default on each of the ten named points. The other voted for one change: the six measures of base and head
stand in the pull request before it lands. They stand in its description, read on the bench host at `10f9c96b6b51` and
`582b894642ad`, each the same or better. The lead ruled the form admitted as built, with that change made.
