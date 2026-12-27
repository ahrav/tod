# A service configured for the agent holds two sources and another keeps one
Area: Service

Ticket 550. `tod serve` reads nine names of its environment. With none of them set the service is unconfigured and keeps
every landed behaviour. With any of them set each needed one stands in its form, or the start ends at status 1 with one
line that names its key, ahead of any path. `550-the-agent-s-names-the-construction-site-and-its-working-figu.md` holds
the names and the figures.

## The two modes

| | Unconfigured | Configured |
|---|---|---|
| The door | appends each accepted body under `intake` | asks `triage::route::route`: a bundle or an empty delivery of the feed `dst` goes under `triage`, every other accepted body under `intake` |
| The worker lists | `intake` | `triage` |
| Who takes `intake` in | the worker | `Stepper::step`, through `Kernel::intake` with a page of 64, once a pass. It binds no task |
| The runner | the in-memory runner with the fixed peer | the child-process runner |
| The policy, the model port | none, the stand-in | `Worker::with_provider`, `ModelCli` over the platform's client |
| The loop raises alerts for | `intake` | `triage` alone |
| `sources` of the health document | `intake` | `triage`, then `intake` |

The health document tells the two apart, so a deployment that lost its names reads `intake` alone there. A failed append
shows on the row of its own source.

**The scopes.** The `triage` scope is a root of its own. It reads its own compartment, publishes to the id `private`
alone and is capped at `TOD_SPEND_CAP`. The `intake` scope stays as it was: it publishes to nothing and its cap is 0.
The id is the word that `--destination` takes, and no landed text gave the sink an id.

**The root.** A first configured start registers both pairs in the staged store, ahead of the stop point `Registered` and
of the rename, so a fresh root holds both pairs from its rename on. A later configured start writes no row of the
registration. A configured start on a root that holds `intake` alone ends at status 1, `unhealthy` with `stores` and the
line `the root holds intake alone, and a configured service needs a fresh root`. The refusal changes no stored row of a
scope, a cursor, an event or a task, no position of the spool, no byte of the spool's file and no payload. The engine's
index and its empty log beside the spool's file come from the open of the spool, which stands ahead of the refusal. The
refusal also stands behind the reads of the keys, the bind and the runner's descriptor check, so a fault of one of them
is named first.

**The two connections ahead of a refusal.** On every start `wire::open` stores each of the two admitted connections
whose row is absent, with its manifest in the compartment of `intake`. That write stands ahead of each refusal behind
the open, the listener's and the descriptor check's among them. So on a root of `intake` alone that holds no
`Connection` row, the refused start has first stored those two rows. Such a root is one that a build ahead of the landed
change "every start stores the two admitted connections" served last, or a root as its rename left it. An unconfigured
start stores the same two rows, and the root serves as before. Where both rows stand, the start writes neither, and the
refusal leaves every stored row and every byte of a compartment's file as they stood.

**The check.** `registered_in` admits two sets of source cursors: `intake` alone, and `intake` with `triage`. Any other
set is refused in the landed words. On a two-source root each scope reads only its own compartment. `intake` publishes
nowhere and `triage` publishes only to `private`. On a one-source root `intake` must read its own compartment and match
the expected publish set; additional read grants are accepted. The start compares the stored cap with the configured one
after the bind and the descriptor check. A different cap, or an unconfigured start on a root with a `triage` scope, ends
`unhealthy` with `stores` and the line
`TOD_SPEND_CAP is unset or differs from the stored triage cap, <cap>`. The value is the stored cap in billionths of a
dollar, or `unread`.

**The words over a stopped root.** `wire::judged` admits both registrations and compares no cap. On a judged service
root whose store holds `triage`, `tod status` and the operator endpoint raise and print the stale and old-work alerts of
`triage` alone. `Beside::spooled` tells a judged service root: those two callers set it there, and every other caller
leaves it empty. Every other store keeps the rule of decision 71, one that holds a source named `triage` too: the alerts
of each source are raised and printed.
`tod replace-spool` refuses while a `triage` delivery stands unacknowledged, and it finds nothing to replace only where
both sources have their whole range left.

## A root is configured or it is not, from its first start on

No word of the binary adds the `triage` pair to a standing root or takes it out, and none changes a cap. A configured
start refuses a root that holds `intake` alone. A start with no configuration, and an earlier build, refuse a root that
holds `triage`. So a way from one mode to the other needs a fresh root, in both directions, and a root keeps the cap of
its first configured start. The store's pause and a stop of the service are what stop sessions on a configured root.

A deployment that turns configured drains its standing root with the unconfigured build and keeps it aside. With its
senders stopped, the drain has ended where the health document reads `unread` 0 and `pending` 0 for `intake`. The root
aside stands outside `var/tod`: beside an absent `data` a start refuses an entry there that no start makes. The first
configured start then makes a fresh root. An unconfigured start still serves the root kept aside.

An earlier form of this change extended a standing root at its first configured start, and two defects had that one
cause. A configured service binds no task to an event of `intake`. So a delivery accepted and not yet bound stood unbound
behind the extension with no alert, and a delivery handled under `intake` and sent again was a second event under
`triage`, with a second task.

## The sentences this narrows

Each holds from here on for an unconfigured service alone, unless its row says otherwise. The landed files keep their
bytes.

- Requirement R12 of issue #209: "Under `--mode shadow` the wiring constructs a closed, listed set whose members write
  under `var/tod` alone; the reader of referenced values is the one member that reaches outward, at start alone." On a
  configured service the model access adapter reaches outward too, once for each provider call.
- `216-one-source-intake-and-the-event-s-envelope-stored-whole.md`: "In the service's first form every feed's events
  stand under the one source `intake`, in one scope and one compartment". On a configured service a bundle and an empty
  delivery stand under `triage`, in a scope and a compartment of their own.
- The same file: "The service's worker takes in the source `intake`
  alone." and "in a record store of its own while the service's start requires `intake` to be its store's one registered
  source". A configured service's worker takes in `triage` alone, in the same record store.
- `216-the-service-s-entry-is-library-code-of-the-package-tod.md`: "The entry takes no runner and no peer: it builds the
  core's in-memory runner with the host's fixed peer itself, and a case of `tests/serve.rs` pins its function type." The
  entry still takes neither. For a configured service it builds the child-process runner. Its type gains the nine values,
  and `Host` gains `on_launch`.
- The same file: "the cursor of the source `intake` is the record store's one source cursor", and "The loop calls
  `raise_alerts` for the source `intake` at its first step". A configured service has two cursors, and its loop calls
  `raise_alerts` for `triage`.
- `216-the-limits-of-the-service-and-its-loop.md`: "a root whose record store holds a second source cursor ends the start
  `unhealthy` with the reason `stores`, before the worker is built". A configured start admits the cursor of `triage`.
- `521-the-route-sends-each-accepted-body-to-the-triage-or-the-held.md`: "Until it lands the door does not call the
  route: a served root's record store holds one source cursor and an empty publish set, and a start refuses another
  count." This is the ticket it names. It builds no count of held `dst` bodies, by the ruling on issue #533.
- `219-the-four-endpoints-what-each-answer-promises-and-the-sender.md`: "The handler builds the arrival under the source
  `intake`, keyed by the decoded `id`, kinded `feed.<feed>`, with the body byte for byte as its payload and no subject,
  task or correlation id", and "the store holds one event and one task for the key". On a configured service the route
  names the source, and a bundle's arrival carries its finding as its one subject. A key is unique inside its source, and
  a held event gets no task.
- `513-the-word-peer-stands-behind-the-feature-runner-child-in-one.md`: "No command of any build calls
  `descriptors::child_runner` or builds a `ChildRunner`". In a build with the feature `agent` the word `serve` does, in
  `src/serve/agent.rs`, the third file that names the runner.
- `544-a-model-call-starts-the-platform-s-client-as-one-child.md`: "Nothing constructs this adapter at this head." The
  service's construction site does.
- `71-status-records-what-began-before-it-prints-what-holds.md`: "`tod status` reads the fleet's value for its list of
  sources, calls `raise_alerts` for each source, where a failed call stops no other, reads the value again, and prints
  that second value". On a judged service root whose store holds `triage` it calls `raise_alerts` for `triage` alone, and
  prints the stale-intake and old-work alerts of `triage` alone. The sentence holds for every other store, one that is
  no service root and holds a source named `triage` among them.
- `491-tod-replace-spool-replaces-a-drained-spool-on-a-stopped-root.md`: "Narrowed: the word names the service's one
  source, `intake`, and reads no other." and "It refuses where the whole range is left, so a second word directly behind
  a first replaces nothing." On every root, an unconfigured one too, the word reads the positions of `triage` behind the
  drain of `intake`, and step 4 refuses where both sources have their whole range left. Its table gains two texts, each
  ended by ` found=<list>`: `the positions of triage did not read: <error>`, and `deliveries of the spool's source triage
  are not acknowledged (acknowledged=<acked> last=<last>); run the configured service to acknowledge the deliveries,
  stop it, and retry replace-spool`.
- `219-the-health-document-is-built-by-the-loop-from-its-last-pass.md`: "`sources`: one object for the source `intake`".
  A configured service lists two, `triage` and then `intake`.
- `570-the-source-of-the-health-document-states-the-bound-on-pendin.md`: "The one object of `sources` in the answer of
  `GET /v1/health` gains two members", and "`pending_after_ms`: the `pending_after_ms` of the source cursor of `intake`,
  as the pass read it." On a configured service each of the two objects holds both members. Each object's bound comes from
  the cursor of its own source, and its `old_work` from that bound and that source's pending events.
- `219-health-reports-producer-failures.md`: "The service holds one flag for the intake route of its own process,
  `append_failed`.", and `370-tod-status-judges-a-service-s-data-directory-as-a-start-does.md`: "The endpoint's `status`
  prints the same two values as the last two fields of the `spool` line". The service holds a kind and a time for each
  source. The document shows each on its row, and the `spool` line prints those of `intake`.
- `220-the-sentences-of-decision-71-that-the-command-load-ends.md`: "the step function's reader kernel holds the same
  fixed id value that `operator::run` mints and, inside `Stepper::step`, reads the store's scope row alone." On a
  configured service it also takes `intake` in, one page a pass. It claims nothing.
- `418-a-seeking-pass-claims-behind-each-chunk-of-its-take-in.md`: "The service holds one source." A configured service
  holds two, and its worker lists one.
- `216-the-service-s-entry-is-library-code-of-the-package-tod.md`: "Where the store is paused, it calls the take-in alone
  and answers `Paused`; where the read fails, it calls neither and answers `Unread`; otherwise it calls one pass. While
  the worker holds a run it reads no row and makes one pass". On a configured service each of these steps first takes a
  page of `intake` in.
- `216-the-model-and-sandbox-adapters-of-72-move-to-the-triage-agen.md`: "The fields of `Ports` for them stay filled with
  the in-memory stand-ins until then." On a configured service the model's field holds the adapter. The sandbox and
  compute keep their stand-ins.
- `216-shadow-start-checks-producer-access-and-publish-grants.md`: "Shadow/private setup creates a scope with an empty
  publish set." The `triage` scope publishes to `private`. A start still refuses a grant beyond that one.
- `218-a-start-reads-its-three-references-between-the-open-of-data.md`: "The order of a start: `starting`; the set-up and
  the open of `data`; the client's home; the three reads, the key, the chain and the trust anchor in that order; the bind;
  `healthy`." Each start reads the registration's cap between the bind and `healthy`, and a configured start makes the
  descriptor check ahead of that read.
- `219-the-loop-takes-no-idle-wait-behind-a-page-of-repeats.md`: "From this change it steps again at once behind an idle
  step that moved the stored cursor of the source `intake` while the cursor still stands below the spool's last
  position". A configured service reads the cursor of `triage` for this, and a full page of `intake` skips the wait too.
- `521-the-route-sends-each-accepted-body-to-the-triage-or-the-held.md`: "Equal bytes reach one source while `decode` is
  unchanged." This holds on one root, which keeps its mode. The same bundle stands under `intake` on a root of an
  unconfigured service and under `triage` on a root of a configured one.
- `223-the-binary-takes-the-word-serve.md`: "`main` hands the words, the root and the three values to `serve::start` and
  ends with its status." It hands the nine values too, on every build.
- `367-a-refused-start-and-a-loop-s-fault-print-one-line-that-names.md`: "`<word>` is the word of the reason that the
  health file takes for the refusal, or `root` for the four places ahead of the first health file and for the two ends of
  the entry that write or watch `var/tod` and standard output." A refusal of the nine names has the word `agent`.
- `513-the-word-peer-stands-behind-the-feature-runner-child-in-one.md`: "The gate's command keeps its words", and
  `220-load-concurrent-is-the-binary-s-first-command-that-steps-a-w.md`: "runs under the local gate's command `cargo
  nextest run -p tod --features runner-child --test start`". The target `start` requires the feature `agent`, and the
  guide's command names it.

### The sentences of the specification

Each names the extension of a standing root, which the ruling below takes out. The published texts keep their bytes. The
companion is `docs/properties/triage-agent-deployment.md` at commit `6619c4b34906` of the branch `tod/tod-1/shape-98`.

- Issue #533, DD12: "A first start registers both pairs; a start on a standing root adds the triage pair and changes no
  row." A first start still registers both. A configured start on a standing root of `intake` alone is refused, and it
  changes no row of a scope, a cursor, an event or a task.
- Issue #533, the sentence on compatibility (L19): "A configured start extends a root one way: an earlier build and a
  start with no agent configuration then refuse it (L19)." No start extends a root. Those two refuse a root that a first
  configured start made.
- Issue #533, DV14: "A service with no agent configuration, on a root that no configured start extended, behaves as the
  commit read does, also in a build that holds the feature `agent`." The clause "on a root that no configured start
  extended" now reads as a root that no configured start made.
- Issue #533, the acceptance line on the door and the sources: "A configured door refuses exactly the bodies the door
  refuses today and appends each other body under the route's source; of ten deliveries, the two of the triage source get
  a task and a run and the eight others stand `Pending` with no task; a configured start registers, adds or refuses as
  section 2.11 states, and the health document lists both sources on a configured service and one on the other (cases 9.1
  to 9.4)." A configured start registers or refuses. The rest stands.
- The companion, section 2.11: "**On a root that an earlier start built** with the one source, the first configured start
  adds the triage scope and its cursor in one commit, each expected absent, ahead of the registration's check. It changes
  no stored row of the root, so a later form of the root's making finds the same rows. A commit that is refused or fails
  ends the start `unhealthy` with `stores`, and the next start reads the root again: both rows stand or neither." The
  configured start makes no such commit and ends `unhealthy` with `stores`.
- The companion, section 2.16, the order: "Lines DH-2 to DH-7 are read on a scratch root of the deployment's host, before
  any session of the placed program runs and before the first configured start on the deployment's own root." and "A root
  that a configured start extended is served by a configured build alone (L19), so a control that fails is found before
  the deployment's root is extended." The order stands. The first configured start makes a fresh root for the deployment,
  so a control that fails is found before the standing root is drained and kept aside.
- The companion, section 2.20, row 1 of the candidates: "U10 adds rows to a standing root and changes none, so the later
  form finds the same root". U10 adds no row to a standing root.
- The companion, section 4.5, the middle clause of case 9.3: "a configured start on a root that an unconfigured start
  built adds the triage scope and its cursor and leaves every stored row of the root byte-equal, and a post held ahead of
  that start's settled write reads 503 while the store already holds the triage cursor". That start is refused and leaves
  every stored row of a scope, a cursor, an event or a task equal. The post that reads 503 is asked of a first configured
  start.
- The companion, section 4.5, SW-5: "A configured start on a standing root adds the triage scope and its cursor and
  changes no stored row", with the wrong builds "the `intake` scope rewritten; the pair written at every start". That
  start adds neither and changes no stored row of a scope, a cursor, an event or a task. The first wrong build is now
  asked of the refusal, the second of a later configured start on a root that is configured.
- Issue #550, Scope item 9: "the two modes with the one-way extension of a root, which quotes #209's sentence that the
  reader of referenced values is the one member that reaches outward". This file holds the two modes, a root that keeps
  its mode, and that quote.
- Issue #550, acceptance box 3: "for case 9.3's post that reads 503, the pair added behind the settled write". No start
  adds the pair, so this wrong build has no place. The post's wrong build is a door that opens ahead of that write.

The other places of those texts that name the extension follow these rows: in issue #533 the milestone B-PR9b, the
acceptance line on the ruling as built and the paragraph "Rulings as built"; in issue #550 the decision on the ruling as
built; in the companion row 5 of section 1.2, the row B-PR9b of section 2.18, and the rows of case 9.3 in sections 3 and
5.

## The landed cases that change

None stands under a judged prefix.

| Case or form | Change |
|---|---|
| `the_sources_read_the_environment_by_the_closed_list_alone`, in `serve.rs` and in `serve_parts.rs` | the closed list gains the nine names, and the planted count its nine zeros |
| `no_command_names_an_item_of_the_child_process_runner` | the list gains `serve/agent.rs` |
| `the_entry_takes_no_runner_and_no_peer` | the entry's type gains the nine values, `Host` its member `on_launch` |
| each whole listing of `Wired`: four in `serve.rs`, one in `shadow.rs`, and the literal in `endpoints.rs` | the member `agent` |
| each call of `tod::serve::entry` and of `tod::serve::start`, and `start_under` in the case on core dumps | the added argument, nine unset values |
| the `Host` literal of `tests/service/support.rs` | `on_launch`, the identity |

## Until the launch lands

The construction site hands the runner a launch that `tod-runner-child` refuses ahead of any process. So a configured
service starts no session and makes no provider call. Each wake ends as not started, the restart bound paces the grants
under its `restarts` alert, and the event stays pending. A case hands a child of its own through `Host::on_launch`, which
`Host::system` sets to the identity.

## Limits

- The held source grows by one stored event for each accepted body of another feed, and nothing drains it.
- On a configured service the row `intake` of the health document reads `old_work` `true` from the time a held event is
  older than that cursor's bound, and keeps it, since the event stays pending. No old-work alert is raised for `intake`
  there. A reader judges a configured service's old work on the row `triage`.
- A `dst` body that types as neither a bundle nor an empty delivery is held and gets no line.
- On a root of `intake` alone that holds no `Connection` row, a refused configured start has first stored the two
  admitted connections with their manifests, as every start does. A judge of the root ahead of that write is a row of the
  ticket on a root's way from one mode to the other.
- A fresh root knows no delivery of the root kept aside. A `dst` delivery that the standing root handled, and that its
  sender sends again to the fresh root, is an event there with a task of its own.
- The `spool` line of `tod status` is of `intake` alone. What stands unread under `triage` is read from `unread` in the
  health document of a running service. A stored cursor can cover a delivery before the spool acknowledges it, so
  `unread: 0` does not establish that replacement can proceed.
- The words `spool-check-<n>-of-10` count one walk. A second source's walk behind a finished first one adds no step.

## The ruling

The decision panel ruled on 27 December 2026, 2 of 2 seats: the extension of a standing root leaves this pull request and
becomes a ticket of its own. The acceptance of that ticket holds two conditions, a drain of the standing root and a
delivery identity that is kept across the extension. Two limits left this file with the extension: the task that `intake`
left unfinished and that the first configured service over its root claimed, and the file of a compartment that no row
named where an extension ended between the put of its blob and its commit.

The panel's read of the form as built follows. The pull request stays a draft until that read stands.
