# The verbs' types are plain values in `tod_core::verbs`
Area: Kernel verbs

The request and outcome types stand in `crates/tod-core/src/verbs.rs`, declared in the crate root, since the
kernel and every later crate build them and the sealed file reads them. Each is a plain struct or enum with
public fields, as the records are; each struct has `new`, `Lease` included, so the sealed file builds a value
without a struct literal, and a field added later gets a default that `new` assigns. `new` takes every field in
field order, except `IntakeHealth::new`, which takes `state`, `position` and `pending` and starts
`checked_at`, `last_failure` and `oldest_pending_at` empty, as a record's constructor starts an `Option` field,
so the producer sets those three by name and no two `Option<Timestamp>` arguments stand side by side. The
constructors are plain functions, not `const fn`, as the records' are, so a later default may be a value that
only a runtime call builds. All derive `Debug`, `Clone`, `PartialEq` and `Eq`. `HealthState` and `SettleOutcome`
carry `#[non_exhaustive]`; the others stay exhaustive. The types carry no `schema_version`: `SchemaVersion`
versions a stored record's form, and these values are call arguments and results that no store holds, as an
`Arrival` is.

| Type | Fields or variants |
|---|---|
| `Lease` | `task: TaskId`, `token: FencingToken`, `expires_at: Timestamp` |
| `Step` | `handled: Vec<EventId>`, `waits: Vec<WaitRequest>`, `effects: Vec<EffectRequest>`, `then: StepEnd` |
| `StepEnd` | `Continue`, `Park` (into `Waiting`), `Finish` (as `Done`) |
| `WaitRequest` | `correlation_id`, `trigger`, `deadline: Timestamp`, `cancel_rule`: the `Wait` fields the run supplies, without `task`, `state` and the common fields |
| `Settlement` | `Completion(EventId)`, `Timeout` |
| `SettleOutcome` | `Settled`, `AlreadySettled(WaitState)` with the stored state, never `Open`, `NotRegistered` |
| `ToolRequest` | `input: Vec<u8>` |
| `EffectRequest` | `kind: EffectKind`, `destination: DestinationId`, `payload: Vec<u8>` |
| `Question` | `text: Statement` |
| `IntakeHealth` | `state: HealthState`, `position`, `checked_at`, `last_failure`, `pending: usize`, `oldest_pending_at` |
| `HealthState` | `Stale`, `Unreadable`, `Busy`, `Quiet` |
| `IntakeOutcome` | `stored: Vec<EventId>`, `duplicates: usize`, `position: Position` |

`IntakeHealth` carries the five values of evidence of decision 8: the stored position, the store time of the last
good check, the last failed read, the count of the source's pending events and the oldest stored `created_at`
among them. Its state is judged in this order: `Stale` when the store's clock is more than the cursor's
`stale_after_ms` past the last good check, or past the cursor's `created_at` before any check; else `Unreadable`
when a failure is stored; else `Busy` with pending events; else `Quiet`. Whether a failed attempt also counts as a
sign of life, so a long outage reads `Unreadable`, is package 8's to fix. A `WaitRequest`'s `deadline` is a time
of the store's clock, which judges the timeout; no time of a worker's `Clock` is stored.
`IntakeOutcome` lists the events one call stored, counts in `duplicates` every delivery the call skipped as a
repeat of an earlier delivery, in the same chunk or already committed, and gives the position its last commit
stored. The two counts are `usize`, as `max`, the length of `stored` and the two count bounds are,
so a case compares them with no conversion. `commit_step` returns `()`, as decision 8's table gives it: the ids of
the waits and operations a step creates are read through the store, scanned by task. `Settlement` is the second
input of `settle_wait`, a completion event or the deadline; the timeout is judged by the store's clock, so it
carries no time. A `ToolRequest` carries the tool call as opaque bytes, as an arrival carries its payload; the
package that builds `run_tool` and the `Runner` port fixes their encoding. A `Question` carries its text as a
`Statement`, the core's bounded text of 4,096 bytes; both verbs stay
`NotBuilt` through the reference kernel, and a later package that builds them adds the fields it needs with
defaults.

The module also holds two of the four bounds of decision 6, each a public constant the sealed file reads:
`LEASE_TERM_MS` (30,000, the lease term in milliseconds of the store's clock) and `NOTE_CHAIN_DEPTH` (8, the most
citations a read follows along any one chain from the note it reads; the read checks every source it reaches and
denies a read that meets a longer chain). A unit test pins both values. The other two stand with their ports,
`TRANSACTION_BOUND` in
the record store's file and `COMMIT_BOUND` in the intake's. The lease term is a count of milliseconds, as
`SourceCursor.stale_after_ms` is, because every stored time is a `Timestamp` in milliseconds.
