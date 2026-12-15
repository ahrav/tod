//! A recorded case holds the payloads of one finished task's `Handled` events under the addresses the events
//! record. `docs/decisions/228-a-recorded-case-is-one-json-file-at-v-1.md` states the recorder's limits.
//!
//! - `record` selects the task's `Handled` events at scan time.
//! - A later scan includes events that match the task and have reached `Handled` by that scan.
//! - For events with equal `created_at`, `payload_hash` determines the input order.
//! - Matching events with the same `payload_hash` produce separate inputs at the same address.
//! - Changes between the task lookup, the event scan and the blob lookups can affect the resulting case.
//! - `record` sets the case verdict to `None`.
