# The connector port answers a read with five ends as values
Area: Ports

Ticket 448 adds the port `Connector` in `crates/tod-core/src/ports/connector.rs`, with its values, its in-memory
adapter `InMemoryConnector` (the scripted connector) and its suite `conformance(connector, stage, run)`, and adds
`Content` in `crates/tod-core/src/retention.rs`. The port has one method, `read(&self, &Read) -> Answer`, which is
synchronous, takes no generic parameter and returns an `Answer` directly. The trait's `Send + Sync` bounds make
`Arc<dyn Connector>` both `Send` and `Sync`. The port
is provisional. The header sentence that the ticket asks of the port's file stands here word for word, since the
worker's comment check refused three wordings of it: "Provisional: `Ports` holds no field for it and no run reaches
it." Provisional means that the port changes no version of the frozen contract and that its sentences are ruled on
again before a real adapter lands.

"The companion" in this entry is the property catalog of specification #444,
`docs/properties/connector-read-retention-and-reuse.md` at commit `944d5a20` on the branch `tod/tod-1/shape-68`,
which the default branch does not hold. Its keys name its parts: rule numbers are those of its section 2.3, RA-1 to
RA-9 its obligations of section 4.1, L its limits of section 2.17, and S, W, M and K the rows of its section 2.4.
OQ1 and KTD are #444's own open question and key decisions.

## The answer and its five ends

An answer states the reference of the resource read (a `Locator`), the connector's observation time (a
`Timestamp`) and its cover. Under `Whole` and `Part` it also holds a content, and the window and the revision where
the source gives one. The cover is `Whole(Freshness)`, `Part(Freshness)`, `Denied` or `Unavailable`, and the
freshness `Behind` or `Unstated`: the words and meanings of #401, of which the third freshness word, `Current`, is
left out, with the view text that #401's `Current(view)` and `Behind(view)` carry; this port's `Behind` carries no
payload. The enum `Cover` holds the four covers, and `Answer` has six readings: `reference()` gives a `&Locator`,
`observed()` a `Timestamp`, `cover()` a `Cover`, `window()` an `Option<Window>`, `revision()` an
`Option<&Revision>` and `content()` an `Option<&Content>`.

| End | Value of the answer |
|---|---|
| complete with nothing | cover `Whole(Unstated)`, a content of no byte |
| partial | cover `Part(_)`; the window, where stated, lies inside the window asked |
| stale | freshness `Behind`, on a whole or a part |
| denied | cover `Denied`; no window, no revision, no content |
| unavailable | cover `Unavailable`; no window, no revision, no content |

A part that is also stale is `Part(Behind)`. A complete answer is one whose cover is `Whole(Unstated)`; a whole
answer that is behind is the stale end. The four constructors `whole`, `part`, `denied` and `unavailable` share one
private builder, and `denied` and `unavailable` take the reference and the observation time alone, so no answer
under those two covers holds a window, a revision or a content. The answer's fields are private. `whole` and `part`
take the freshness, so `Part(Behind)` is built by `part`. The enums are closed, and each function of the port's file
that matches one carries `deny(clippy::wildcard_enum_match_arm, clippy::match_wildcard_for_single_variants)`, in
the form of the kernel's entries module.

The cover and the freshness are one vocabulary with two types beside the port of #403 (OQ1): #403 holds three
operations with three answers, none of which holds an observation time or a window, and its port has not landed. A
later ticket weighs one Rust type for the cover and the freshness once both ports have landed.

## No error text in a signature

No signature of the port, and no field or reading of `Read` and `Answer`, holds a `PortError`, an error text or an
unbounded text. A `PortError` carries a detail of up to 1,024 bytes that a stored record can hold, which would let a
source's text reach a durable write with no declaration asked. The answer holds two texts. The reference is the
caller's own. The revision is an opaque token of a source, 1 to 256 bytes, which the host compares for equality,
stores in a kept answer or a notice and never interprets.

This entry adds to "Port traits are synchronous and object-safe"
(`6-port-traits-are-synchronous-and-object-safe.md`). Its sentence "A method returns its value or a `PortError`"
has `Clock::now` and `Entropy::next_u128` among the methods that return their value alone; `Connector::read` is
one more, since its five ends are values and a `PortError`'s free text could carry a source's text into a store.
Like those two, `read` is `#[must_use]`, since an answer dropped unread drops a denial or an outage; the attribute
carries that reason as its message.

## The request and the values

`Read` has two public fields: the resource, a `Locator` that the host does not parse, and an optional `Window`. It
holds no freshness need, no pinned revision, no deadline and no request id. The connection is no part of the
request, since one adapter value serves one connection. A read's gaps are stated by its cover and its window, and
no gap type stands at the port; an answer in part to a read with no window states no gap beyond its cover.

- `Window` is half-open, `[from, to)`. `Window::new(from, to)` returns `None` where `from >= to`, as `Batch::new` of
  the intake port refuses positions out of order, so the window adds no error type. It gives its bounds as
  `from()` and `to()`, and `holds(&self, other)` is `self.from <= other.from && other.to <= self.to`.
- `Revision` is a type of the port's own file, so no file under the core's records directory changes.
  `Revision::new` refuses with the core's `TextError`, `Empty` for no byte and `TooLong` above 256 bytes, as every
  bounded text of the core does. It derives equality and no order and no hash, so the core's bounded-text macro,
  which derives both, does not make it; `as_str` reads its text.
- `Content` stands outside the ports directory, in `retention.rs`, where the next ticket binds a declaration to it.
  It holds private bytes, is built by `Content::new(bytes)`, and gives `len()` and, since clippy asks for it beside
  a length, `is_empty()`. It derives `Clone`, `PartialEq` and `Eq` and nothing else, as `Secret` of the secrets port
  does, and its hand-written `Debug` shows the length alone. The constructor and `Clone` are public because an
  adapter outside the core builds a content, and a wrong adapter of the test crate rebuilds an inner answer under
  another cover through the public surface alone. No public reading gives its bytes; the review of the pull request
  reads that rule, since no case can.

## The rules of `read`, and three that stand here

The trait's doc holds the rules of the companion's section 2.3 that the comment check passed: one read for each
call, the reference and the observation time under every cover, the three ends of rule 3, the two covers that hold
nothing else, `Behind` where the connector knows its view was behind, and what the reference and the revision name.
The trait's items 1 to 6 are that section's rules 1, 2, 3, 4, 6 and 8, and every rule number in this entry and in
the suite's messages is the companion's. `Unavailable` stands for every outage: a source that the connector could
not reach, and a read that reached the source and ended with no usable answer; a refusal by the source is `Denied`.
The comment check refused three wordings of that sentence on the variant, whose doc keeps its first wording.
The check refused three wordings each of rules 5 and 7 and two of rule 9, whose second refusal asked for the
sentence's removal, so the three stand here, and three wordings of a module-doc sentence that points here:

- Rule 5. `Whole` over an asked window states that window. `Part` states the window read, which lies inside the
  window asked; the rest of the asked window is the gap. The content holds what the source held inside the stated
  window, which is half-open.
- Rule 7 (L5). A reference and a revision hold no content and no digest of content. This is a duty of every
  adapter that the host cannot check: a scan finds copies and exact digests and no encoding, and a provider's
  reference or revision that is itself a digest of content is not knowable to the host. The suite searches for its
  token alone, so a revision made of the content's hash in hex passes it. The scripted connector keeps the duty.
- Rule 9 (L17). A content has no size bound in this increment, and a kept content is read back whole. The bound
  binds the first real adapter, which brings a bound on `Content` with a refusal of its own, and the port's
  sentences are reviewed again before a real adapter lands.

The limits of one adapter: the scripted connector holds one fault at a time and no control lifts it, so a case
that needs the plain answer again builds another connector value; rules RA-5, RA-6 and RA-8 of the companion hold
for the scripted connector alone; and no case plays two reads at once on one value, since no criterion reads it and
`Send + Sync` is the port's whole claim on threads.

## The scripted connector

`InMemoryConnector::new(name)` takes a `ConnectorName`, a label of 1 to 64 bytes, and the type has no `Default`.
This departs from the rule of the provisional ports (#8) that an in-memory adapter derives `Default` and has no
`new`, in the way that "The model access port quotes and calls, with seven fault classes"
(`78-the-model-access-port-quotes-and-calls-with-seven-fault-clas.md`) states its own departure: the name is part
of every revision the connector states, so a case names each connector value it builds. The state stands behind
one `Mutex`, read through a poisoned lock, in a `BTreeMap` and `Vec`s, as every in-memory adapter keeps it.

For each resource the connector holds its points, in time order and then in `hold` order, each with its ordinal
among the resource's holds; one `hold` adds one point, so the count of `hold` calls for the resource is the
length of that list, 0 for a resource never held. A control that removes or replaces a point would keep a count of
its own. Its controls are `hold`, `set_clock`, `fail` and `reads`. A fault is `Fault::Denied`, `Down`, `InPart` or
`Lag`, and a later `fail` replaces the fault held; the plain state does not return for that connector value. The
choices that section 2.4 of the companion leaves to this ticket:

- The clock reads 0 milliseconds until `set_clock` sets another time.
- The revision's text is the connector's name, `@` and the count of `hold` calls for the resource in decimal, so a
  name of at most 64 bytes with a count of at most 20 digits fits the revision's 256 bytes. The count is 0 for a
  resource never held, and every `Whole` and `Part` answer states a revision.
- A plain read answers `Whole(Unstated)` with the asked window and, as its content, the bytes of the points inside
  that window one after another in time order, with no separator. A read with no window states no window and holds
  every point. A read consumes nothing, so an equal read with no control call between returns an equal answer.
- Under `Lag` the answer is `Whole(Behind)` over the state before the resource's last `hold`, with the revision of
  that state; for a resource with no hold the state is empty and the count is 0.
- Under `InPart` a read of a window states the first half of the window asked, the half rounded up to a whole
  millisecond, so a window of one millisecond is stated whole, and holds the points inside the stated window. A read
  with no window answers `Part(Unstated)`, states no window and holds every point of the resource.
- Under `Denied` and `Down` every read answers `Denied` and `Unavailable`, with the reference and the time.
- Every read enters the log in call order, with its resource and its window, under each fault too.

## The suite and its fourteen controls

`conformance(connector, stage, run)` stands in the port's file with no `cfg`. `stage` takes one `Stage`: a point (a
resource, a time and bytes), a clock time, or a fault. `run` varies the suite's resource texts and its token.
The suite starts on a connector that holds no fault and, where it returns, leaves `Fault::Down` held, so each call
takes a new connector value; points are staged under a held fault too, as S5 stages its points under `InPart`.
The suite appends its token to each content it stages, and S8 reads that no reference and no stated revision of the
answers of S1 to S5 holds it. The suite stages a clock time above 0 first and a later one ahead of S4, and every
answer it takes is read against the time staged before it: S1, S6 and S7 state the reference asked and the time in
their own assertions, and S8's pass reads the reference and the time of the answers of S1 to S5, as rule 2 asks of
every adapter under every cover. The rows run in the order S1, S3, S2, S4 to S8 over one connector value, since a
later fault replaces the one held, and S3 runs ahead of S2 so that the adapter that ignores the window meets its
own sentence first. S1 holds three points
whose hold order, reverse hold order and byte order each differ from their time order, so a connector that joins
points by any of those fails it; S3 stages its points out of time order; and S5's last hold is neither its earliest
nor its latest point, so a lag that drops the earliest or the latest point in time in place of the last hold fails
it. S5's two kept points stand in one order by hold and by time, so the lag's order rests on S1 and on the shared
filter of the scripted connector. S5 also holds a point outside its window ahead of the last hold, so a lag that
skips the window fails it, and S2 and S5 read the stated window beside the content. S4 reads the one cover
`Part(Unstated)`, since its source is in part alone; `Part(Behind)` is read by the constructor case K4. Each
assertion's rule is one constant sentence that stands whole in its message.
S3, S4 and S5 hold two assertions, and the wrong adapters for them meet the first; S4's second reads rule 5 for
every adapter: a part holds the points inside its stated window alone.

This entry adds to "A wrong adapter controls each of fourteen port suites"
(`117-a-wrong-adapter-controls-each-of-fourteen-port-suites.md`): fifteen port suites now hold a control. That entry
leaves a control for each further rule of a suite as later work, and this suite is the first to hold one for each
end. Fourteen wrong adapters stand in `crates/tod-core/tests/conformance_controls.rs` under
`conformance::connector::suite_refuses_`, each the scripted connector behind one wrapper whose `read` returns an
answer of the public constructors, or reads the inner connector with a request changed, and each a plain test
through `refuses`, named here with the assertion it fails first: a held resource read as empty (S1), an empty
result given as an outage (S2), an empty whole answer without its window (S2), the window ignored (S3, the stated
window), a read one millisecond past the window asked (S3's second assertion), a part given as whole (S4, the
cover), a part that states a window outside the one asked (S4, the stated window), a part that holds points outside
its window (S4's second assertion, through the inner connector's content for the whole resource), a lag left
unstated (S5), a lag that ignores the window (S5's second assertion), a denial given as empty (S6), an outage given
as empty (S7), a part stated at time 0 (S8's first assertion) and a revision that holds the suite's token (S8's
second). The part that holds points outside its window stands by the lead's ruling on S4's second
assertion, which this suite adds beyond the ticket: the ruling admitted that assertion on the condition that a
wrong adapter fails it. Each of the 13 listed assertions of S1 to S8, with the cover and the stated window of S4's
first sentence listed apart, has a wrong adapter that fails it first.

## The count of ports

This entry adds to "Six ports are called at M0 and thirteen are provisional"
(`6-six-ports-are-called-at-m0-and-thirteen-are-provisional.md`), in the form of the entries 78, 80 and 81 that
add to it. On the default branch the core holds nineteen ports, nine of them fields of `Ports` and ten provisional;
with `Connector` it holds twenty, eleven of them provisional. Where the port of #403 lands first, the total and the
provisional count are each one higher. "Nineteen at M0" stays true, since `Connector` is no port of the first
milestone. `Ports` keeps its nine fields.

## Deferred

Each waits for the evidence named with it: one Rust type for the cover and the freshness shared with #403, once
#403's port has landed; a freshness bound and a pinned revision on a request, with the `Changed` end and the word
`Current`, at the first question that states a freshness bound; a sixth end for a missing resource, a gap list, a
deadline and a request id, and a bound of its own for a revision, at the first adapter over a real protocol; and a
control that lifts a fault of the scripted connector, at the first case that needs the plain answer again on one
connector value.
