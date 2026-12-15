# What the level 2 fields of Event and TraceEntry mean
Area: Records

This entry corrects one sentence of "What a record's constructor takes" (`4-what-a-record-s-constructor-takes.md`),
that each `new` "sets `schema_version` to `SchemaVersion::INITIAL` itself", and one of "The nine records keep one
plain form, frozen at the seal" (`4-the-nine-records-keep-one-plain-form-frozen-at-the-seal.md`), that in each struct
"the four common fields" come last. Each `new` now sets `schema_version` to its kind's level, `RecordKind::level`: 2
for `Event` and `TraceEntry`, 1 for the others. The four common fields end each record's level 1 fields; `Event` and
`TraceEntry` hold their level 2 fields behind `schema_version`, and `records::nine_records_keep_the_plain_form` reads
them from a second list, `LATER_FIELDS`. The rest of both entries stands.

## The fields

`Event` holds `delivered_by: DeliveredBy` behind `schema_version`. `TraceEntry` holds seven fields behind it, in this
order: `trace: Option<TraceId>`, `cause: Cause`, `inputs: Vec<Key>`, `started_at: Option<Timestamp>`,
`ended_at: Option<Timestamp>`, `component: Option<Component>` and `outcome: Option<Outcome>`. The value types stand in
`crates/tod-core/src/records/causal.rs`, and four labels of 1 to 64 bytes of the label alphabet join the label types:
`ComponentName`, `ComponentVersion`, `FaultCode` and `ConnectionId`. Each enum is closed and numbers its variants from
0 in this order: `Cause` holds `Legacy`, `Unrecorded` and `By(Key)`; `DeliveredBy` holds `Unrecorded`, `Internal` and
`Connection(ConnectionId)`; `Outcome` holds `Completed` and `Failed { class, code }`, which `Outcome::failed` builds;
`FaultClass` holds the ten classes `InvalidInput`, `Unauthorized`, `DeniedByPolicy`, `NotFound`, `Conflict`,
`RateLimited`, `Timeout`, `Unavailable`, `UnknownOutcome` and `InternalFault`. `Component` holds a name label and a
version label behind `Component::new`. Every type of a new field derives `Debug`, `Clone`, `PartialEq` and `Eq`.

## What each field and each absent value means

- `delivered_by` records the event's delivery origin. `DeliveredBy::Unrecorded` says that no connection was
  recorded; it does not say that no connection delivered the event. `DeliveredBy::Internal` is a positive statement
  that no source delivered the event, and it is never a default: no constructor and no level 1 fill supplies it, and
  a level 2 read returns the variant its body holds. `DeliveredBy::Connection` names the connection that delivered it.
- `trace` is the id of the first entry of the logical trace this step belongs to; the entry's own `id` stays its
  identity.
- `cause` is the step's primary cause. `Cause::Legacy` is assigned where a level 1 body is read, and a level 2 read
  returns the variant its body holds, so an entry filled from level 1 and put again keeps `Cause::Legacy`.
  `Cause::Unrecorded` marks a level 2 entry whose writer named no cause. `Cause::By` holds the key of the trace entry
  that caused this one, or of the stored record the entry's path starts at.
- `inputs` holds each further record the step joined or acted on: an operation, a wait and its completion event,
  another entry.
- `started_at` and `ended_at` are when the step began and when it ended, in milliseconds; their clock is fixed before
  the first writer sets one.
- `component` is the component that took the step, by its name and version labels.
- `outcome` is how the step ended: `Completed`, or `Failed` with one of the ten classes and a stable code label.
- A `None` in `trace`, `started_at`, `ended_at`, `component` or `outcome`, and an empty `inputs`, each say that this
  entry records no such value. No reader takes an absent value to mean that a step is still running, was left open,
  succeeded, or joined nothing.

The meaning stands in the rustdoc of `Event` and `TraceEntry` as well, except four sentences that the builders'
comment check refused in every wording tried: that `DeliveredBy::Internal` is never a default; that `component` is the
component that took the step and `outcome` is how it ended; that `started_at` and `ended_at` are when the step began
and ended (the rustdoc states their unit); and that the clock of the two times is fixed before the first writer sets
one. Those four stand here alone. The rustdoc of `DeliveredBy` held "`DeliveredBy` represents the connection that
delivered an [`Event`]. Variant order defines the stored representation", and the module doc of `causal.rs` said that
`deliverer` identifies "the connection that delivered an event"; two of the three variants name no connection, so the
first is deleted and the second now says "an event's delivery origin". This entry's first bullet holds the meaning.

## The fill and the constructor

The two sets of values differ in `cause` alone. The reader of a level 1 body fills an event with
`DeliveredBy::Unrecorded` and a trace entry with `Cause::Legacy`, `inputs` empty and every other later field `None`.
`Event::new` keeps its seven parameters and `TraceEntry::new` its nine; `Event::new` sets `DeliveredBy::Unrecorded`,
and `TraceEntry::new` sets `Cause::Unrecorded`, `inputs` empty and every other later field `None`. So a trace entry
filled from level 1 differs from `TraceEntry::new` of the same values in `cause` alone, and the stored mark tells an old
entry from a new entry with no cause. No verb writes a new field in this change.

## The conventions the writers of the causal path honor

The kernel's verbs store each trace entry with its level 2 fields as `TraceEntry::new` sets them, `Cause::Unrecorded`,
empty `inputs` and no `outcome` among them; the trace writer copies `model_version` and `instruction_version` from the
trace context. W1 to W7 bind the writers that record the causal path, from the next increment on; record-store
admission checks none of them, and both adapters admit an entry with any of the three causes.

- W1. A verb never writes `Cause::Legacy`. Only the reader of a level 1 body assigns it.
- W2. Every entry a verb writes names its primary cause in `cause`: the key of an earlier trace entry, or the key of
  the stored record the path starts at.
- W3. Every key in `cause` and `inputs` names a record that is stored when the entry commits, and following causes
  never returns to an entry already passed.
- W4. In this increment a path starts at a stored `Event`. A timed-out wait and a source's cursor join the root kinds
  with the first writer that cites one.

- W5. For each receipt stored on an operation, an entry has the kind label `receipt` and no failed outcome, names
  that operation in `inputs`, and has the operation's task as its `task`.
- W6. For each operation that enters `Failed` or `Unknown`, and for each operation that a call left `Dispatched` and a
  later call settles, an entry has an `outcome` of `Failed`, names that operation in `inputs`, and has the
  operation's task as its `task`. The call that stores the outcome writes it; for an attempt left open, the call
  that settles it does.
- W7. Following `cause` from an entry that stands for a receipt or an error ends at the stored event that started the
  operation's task: the event from which `bind` made the task, compared by its id. An event bound to that task later,
  such as a wait's completion, never ends such a path.

The rustdoc of `TraceEntry` holds W1 to W7 in the builders' comment check's words, under "A writer that records the
causal path follows these rules", with parts here alone: W1 there reads "`Cause::Legacy` belongs to the level 1
fill", the fourth wording tried, after the check refused "A verb never writes `Cause::Legacy`" and two others; a put
of an entry filled from level 1 keeps the mark at level 2. W4's words "In this increment" and its sentence on the
later root kinds, and W7's last sentence, which the check refused in each wording tried, stand here alone. W5's "no
failed outcome" reads "an `outcome` of `None` or `Some(Outcome::Completed)`".

## The delivery origin of an event

`deliverer(event, cursor, intake)` is one pure, total function that answers an event's delivery origin. `cursor` is the
stored cursor the caller read for the source of the event's delivery id, or none where the store holds none; a
stored cursor is what registers a source, and the function cannot tell a cursor built by hand from one read. A
stored value wins whatever cursor is handed in: `DeliveredBy::Connection(id)` answers `Deliverer::Recorded(id)` and
`DeliveredBy::Internal` answers `Deliverer::Internal`. For an event with `DeliveredBy::Unrecorded`, it answers
`Deliverer::Inferred(intake)` where a cursor was handed in whose `source` equals the source of the event's delivery id,
and `Deliverer::Uncertain` otherwise. The result type has four values, so an inferred answer stays apart from a
recorded connection that equals the intake's id. The answer is an inference for events stored before intake records
connections, and it holds while every registered source is the intake connection's; the builders' comment check
refused that sentence in five wordings, so the rustdoc states the second half alone and the first stands here. No
production code calls the function yet.
