# A twentieth port, Retrieval, with a scripted provider and its suite
Area: Ports

Ticket 403 is the second pull request of the first retrieval contract. It adds the port `Retrieval` in
`crates/tod-core/src/ports/retrieval.rs`, beside the nineteen ports of "Six ports are called at M0 and thirteen are
provisional", with its values, its in-memory adapter `InMemoryRetrieval` (the scripted provider), and its suite
`conformance(factory, set)`, which is also the consumer test that another repository runs against its own
provider. The port is provisional as the ten ports outside `Ports` are: no verb of a default build calls it, `Ports` holds no field
for it, and no binary wires it.

## The port's header, stated here

The port's file carries no module doc and no doc on the trait's methods: the worker's comment check refused three
wordings of each, and the lead ruled that they stay out. The header sentence that the ticket asks of the file stands
here word for word: "Provisional: no verb of a default build calls it and `Ports` holds no field for it." The rules
of `bind`, `find` and `read` stand in `fixtures/retrieval/v1/README.md` (the values, the reply's acceptance, the
sentences C1 to C24) and in the sections below.

## Why a port of its own

`Memory` and `Search` were weighed and keep every line. `Memory::recall` takes no binding, request id, deadline or
expected revision, and returns a subject's sealed claims whole or refused; `Search::query` returns keys of one
compartment and has no outcome but a `PortError`. A method added to either would change a port the sealed
contract lists, and an `impl Memory` over the scripted provider would put it under that port's suite and the
three-condition test of learned state, which stay owed before a real provider ships. No `impl` of `Memory` or
`Search` is written.

## Outcomes as values

`bind`, `find` and `read` return their own closed values, and no signature of the port holds a `PortError`. This is
the second exception, after `ModelAccess::call`, to "One port error, in its own module" and to "Port traits are
synchronous and object-safe", which say that every fallible port method but the commit returns `PortError`. The
other way was kinds added to the `PortErrorKind` that every port shares, where the answers of the contract (a part,
a denial, an ended binding, a changed revision) mean nothing to any other port; and a `PortError` carries a detail
for a person, which a provider could fill with a hidden key. The enums carry no `#[non_exhaustive]`, and the port's
file denies `clippy::wildcard_enum_match_arm`; the suite holds for each answer enum a match that names every value, so
a value added later fails the build there and takes a new contract version.

Each reply is a `Reply<T>` with private fields: the request id it answers and, for a Find and a Read, the binding id
and the version it was served under. `Reply::accept` gives the body or `Dropped` as `Mismatched`, `Version` or
`Late`, judged in that order. A provider's Bind answers `BindAnswer::Bound(Offer)`, and `BindRequest::take` is the
one way from an `Offer` to a `Binding`, the value that `accept` takes at a Find and a Read, whose requests name the
binding by its id: it keeps a binding made for
that request's id and identity at an offered version and within what was asked. A binding states the request id of
the Bind that asked for it. An independent consumer that took a binding without a request id that the binding names
ran 1,944 of 48,000 seeded steps under an earlier binding; the suite holds a case of a later Bind offered an earlier
Bind's reply.

## Where it departs from the provisional ports' rule

The provisional ports have one or two methods. `Retrieval` has three,
since the contract's three operations are one port, and its in-memory adapter carries controls, since the consumer
test needs a provider that can be put into each state a real provider can be in.

## The scripted provider

`InMemoryRetrieval` keys every entry by workspace first and judges its access rule by principal. It makes its own
revisions as a count for each key, so a revision of one key does not move with a write to another key; a provider
that numbered every write of a store from one count differed from a second world by a revision number alone in 10
of 12,000 steps of an outside measure, and 0 with a count for each key. A revision text names one content of a key
for the key's whole life, a delete included: `record` counts every revision the key ever held, so a key recorded
again behind its `delete` answers `Changed` to a Read that expects the revision from before the delete (the row
`read-missing-deleted` r5 of `cases/outcomes.json`). This is the reading of RC-12 row 1 that makes a Read under an
expected revision safe. It names binding ids from a count over its
life and ends bindings at `restart` alone. Each successful Bind sets its end to the later of the previous binding's
end and the new deadline plus `InMemoryRetrieval::BINDING_LENGTH_MS`. A shorter request deadline therefore cannot
move the end backward. Under the stated lag a source answers from its state before the last write that changes what the binding's
principal reads, and names the view from a count of those writes. The lag serves an earlier revision of a key the
principal still reads, marked behind, and never serves a key that the principal's current view hides: `State::visible`
also checks the readers of the key's newest record, so a key that a delete or a record the principal does not read
took from it gives no hit and reads `Missing` at once. The lead ruled so on finding C28 of review round 1: the
specification's C10 answers `Missing` for a key whose current revision is hidden, with no exception for a stated lag.
A write that changes nothing the principal
reads moves neither the answer nor the view, and a `hide` keeps the writes of the key it hides that came before it.

Its nine controls are six states (`record`, `delete`, `hide`, `take_source`, `set_available`, `restart`) and three
faults laid by `fault` (`Down`, `Part`, `Lag`), with `clear_faults`, which lifts the faults alone. A fault acts until
cleared. A hook (`on_call`) runs inside each call after the request is logged and with the lock released, and the
answer reads the state the hook left; the log (`requests`) keeps every request in call order. A reply held past its
deadline is a factory's use of the hook, which moves the reader's clock inside the call.

Its match rule is its own and makes its answers a function of the request: an item matches where its text holds
the query's bytes, more occurrences rank first, and ties break by the request's order (candidates as sent, then
sources as asked) and then by key bytes. Under `Part` a source searches the first half of its matching items,
rounded down, in key order for a memory source and in the order the candidates were sent for `tod`; a part's hits
are the plain Find's hits at the same limit, with the hits of the other half dropped.

Read still checks the current readers of the key. If a lagged view predates the expected revision and that revision
is current, Read serves the current content without labeling it as coming from the older view.

## The suite and its eight wrong adapters

The suite stands in the port's file so that another repository calls the same function. Each case of the set stands
in workspaces of its own, made from the fixture's ids and the case's place in the set, so one provider serves the
whole set and the factory seeds each case's records under that case's ids. A factory that cannot lay a fault returns
`Declined`, and the suite returns the declined step and that case's later steps in `Played::not_played`; the control
`suite_names_the_steps_behind_a_declined_fault_and_refuses_a_declined_state` of the controls file plays a declining
factory. When a decline skips the rest of a case, the factory restores shared availability, faults and held replies
so the next case starts with a working provider. The suite keeps the binding IDs it has seen across that boundary.

`crates/tod-core/tests/conformance_controls.rs` keeps the checks of the suite itself outside the public conformance
filter. That filter selects `in_memory`, `fixture_refuses_format`, and eight wrong adapters that each
break one rule of the scripted provider, each of the eight passing only where the suite panics with that rule's
sentence: a part handed on as the whole;
a hidden entry that is ranked and displaces a visible one; a hidden key answered `Denied`; the expected revision
served in place of `Changed`; an outage answered as an empty result; entries keyed without the workspace; a binding's
scope keyed by the workspace and the session name, so a second Bind replaces the scope that an earlier binding id
reaches; a Read served from the view before the last `record`. Each plays the records with the one case file, or the
one case, whose rule it breaks first, and each fails at the row of its own rule. Binding ids are judged distinct over
the whole play, so an id that a provider gives twice, also after a restart, fails under the sentence of C18.
