# The route sends each accepted body to the triage or the held source
Area: Triage

Decisions B4 and B26 of the specification in issue 517. `route(body: &[u8]) -> Option<Routed>` and
`sort(payload: &[u8]) -> Sorted` stand in `crates/tod/src/triage/route.rs`. Both are pure. `Routed` holds a `Source`,
`Triage` or `Held`, and an arrival built with the intake port's `Arrival::new`.

| The body | Source | Subjects |
|---|---|---|
| A `dst` envelope that types as a bundle | `Triage` | the bundle's finding, alone |
| A `dst` envelope whose body is `null` | `Triage` | none |
| A `dst` envelope with any other body, with no `body` member, or with `body` twice | `Held` | none |
| An envelope of another feed, also where its body has a bundle's exact form | `Held` | none |
| A body that the service's door refuses, zero bytes among them | no route | |

In each routed row the key is the envelope's `id`, unescaped, the kind is `feed.<feed>`, and the payload is the body
byte for byte. The route sets no task and no correlation id. Two bundles of one finding under two ids are two arrivals
with one subject.

**A key is unique inside its source.** Intake drops a repeat by the pair of source and key, and the route picks the
source from the body. So one `id` under two bodies that route to different sources can stand once in each: a `dst` body
that was held, sent again under its `id` as a bundle, is a second event. A bundle and an empty delivery share the triage
source, so the second of those under one `id` is dropped. Equal bytes reach one source while `decode` is unchanged.
`219-the-four-endpoints-what-each-answer-promises-and-the-sender.md` says of a repeat that "the store holds one event and
one task for the key". That holds while the door calls no route, and the ticket that wires the route narrows it.

**Two sources.** A worker takes in and binds the events of the sources it lists. A triage worker lists the triage source
alone, so an event of the held source gets no task and no run while no worker of the store lists the held source. The
condition is on the whole store, since a worker claims every claimable task of its record store, whatever source bound it
(`216-the-limits-of-the-service-and-its-loop.md`). `bind` gives an event a task that serves its first subject as a
finding, or the goal where the event names no subject. So a bundle's task serves the bundle's finding, and an empty
delivery's task serves the goal. `66-a-failure-bundle-s-form-1-its-error-and-its-arrival.md` says that `bind` gives a
bundle's event "a new task that serves the scope's goal", which stands for the arrivals of `FailureBundle::arrival`: they
name no subject.

**The door's rule, repeated.** `route` returns none exactly where the reading of a body in
`crates/tod/src/serve/endpoints/intake.rs` returns none. It repeats that function's reading of `v`, `feed` and `id`, with
the same checks in the same order. The two are separate copies, so a change of the door's rule changes `route` in the
same commit. The function `object` of `triage/envelope.rs` and the door's private `object` in
`crates/tod/src/serve/endpoints/mod.rs` are copies under the same rule. A call of the door's private reading would need
two visibility changes and would put the route behind the service's feature gates. The route checks no length: the
listener's gate bounds a body ahead of the door.

**`sort`** is `decode` and then `finding` over the bundle's three fields. It is public for a caller that holds a payload
and no envelope key. For zero bytes `sort` answers `Empty`, where `route` gives none. `decode` gives a bundle only where
both texts stand inside the bounds that `finding` checks, so `finding` refuses none of its bundles. The `Held` that
`sort` answers for such a refusal is no routing rule: it keeps a sender's bytes from a panic, should the two bounds ever
differ.

**What a later ticket brings.** The ticket that wires a triage worker into `tod serve` has no number yet. Until it lands
the door does not call the route: a served root's record store holds one source cursor and an empty publish set, and a
start refuses another count. That ticket brings the door's call, the equality of the door's refused bodies with the
route's row by row, the second source and the second scope at a start, a worker that lists the triage source alone, the
caller that takes the held source in, the count of held `dst` bodies in the health document, and the row that a body over
the listener's bound reaches no route.

**No measure reads the route's work.** `route` reads a body twice, once for its own members and once in `decode`, and
copies it once. The door's reading reads it once and keeps the caller's bytes. The clock of `burst_intake` starts behind
the appends, and `tod load concurrent` appends to the spool with no door, so equal figures of the six measures say
nothing of the route. A reading takes a clock around the route's conversion and the door's, over equal bodies that each
is handed in the same way. The route's time then holds the finding of a bundle too, so it does not tell the second read
from the copy. The ticket that wires the route has the first caller to read, and this text states no figure.

**The held source's limit.** Nothing of this change takes a held event further. Once a caller takes the source in, each
new delivery key adds one event that stands `Pending` and its stored bytes, with no bound and no retirement. A cursor
from `SourceCursor::new` holds old work once the oldest pending event is more than 60,000 ms old on the store's clock,
and `Kernel::status` judges every cursor of the store. So the held source would show old work for as long as it holds an
older event. The ticket that wires the worker decides that source's bound, what retires a held event, and its old-work
rule, for the status paths and the service's loop.

`acceptance::p7::route::only_a_bundle_or_an_empty_delivery_reaches_a_run` is the first case under `acceptance::p7::`.
It pushes ten arrivals through the route and finds two tasks with a run each. In its control leg the same ten arrivals,
pushed to the worker's own source, each get a task and a run.
