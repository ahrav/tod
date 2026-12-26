# The route sends each accepted body to the triage or the held source
Area: Triage

Decisions B4 and B26 of the specification in issue 517. `route(body: &[u8]) -> Option<Routed>` and
`sort(payload: &[u8]) -> Sorted` stand in `crates/tod/src/triage/route.rs`. Both are pure. `Routed` holds a `Source`,
`Triage` or `Held`, and an arrival built with the intake port's `Arrival::new`.

| The body | Source | Subjects |
|---|---|---|
| A `dst` envelope that types as a bundle | `Triage` | the bundle's finding, alone |
| A `dst` envelope whose body is `null` | `Triage` | none |
| A `dst` envelope with any other body, or with no `body` member | `Held` | none |
| An envelope of another feed, also where its body has a bundle's exact form | `Held` | none |
| A body that the service's door refuses, zero bytes among them | no route | |

In each routed row the key is the envelope's `id`, unescaped, the kind is `feed.<feed>`, and the payload is the body
byte for byte. The route sets no task and no correlation id. Two bundles of one finding under two ids are two arrivals
with one subject.

**Two sources.** A worker takes in and binds the events of the sources it lists. A triage worker lists the triage source
alone, so an event of the held source gets no task and no run while no worker of the store lists the held source. The
condition is on the whole store, since a worker claims every claimable task of its record store, whatever source bound it
(`216-the-limits-of-the-service-and-its-loop.md`). `bind` gives an event a task that serves its first subject as a
finding, or the goal where the event names no subject. So a bundle's task serves the bundle's finding, and an empty
delivery's task serves the goal.

**The door's rule, repeated.** `route` returns none exactly where the reading of a body in
`crates/tod/src/serve/endpoints/intake.rs` returns none. It repeats that function's reading of `v`, `feed` and `id`, with
the same checks in the same order. The two are separate copies, so a change of the door's rule changes `route` in the
same commit. A call of the door's private reading would need two visibility changes and would put the route behind the
service's feature gates. The route checks no length: the listener's gate bounds a body ahead of the door.

**`sort`** is `decode` and then `finding` over the bundle's three fields. It is public for a caller that holds a payload
and no envelope key. For zero bytes `sort` answers `Empty`, where `route` gives none.

**What a later ticket brings.** The ticket that wires a triage worker into `tod serve` has no number yet. Until it lands
the door does not call the route: a served root's record store holds one source cursor and an empty publish set, and a
start refuses another count. That ticket brings the door's call, the equality of the door's refused bodies with the
route's row by row, the second source and the second scope at a start, a worker that lists the triage source alone, the
caller that takes the held source in, and the count of held `dst` bodies in the health document.

`acceptance::p7::route::only_a_bundle_or_an_empty_delivery_reaches_a_run` is the first case under `acceptance::p7::`.
It pushes ten arrivals through the route and finds two tasks with a run each. In its control leg the same ten arrivals,
pushed to the worker's own source, each get a task and a run.
