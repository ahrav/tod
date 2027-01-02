# One sealed file tests against the contract alone
Area: Invariant tests

`crates/tod-core/tests/invariants.rs` holds every invariant case, each named under `invariant::i1::` to
`invariant::i6::`, and it is the one file of the workspace that matches `crates/*/tests/invariants*.rs` or
`tests/invariants*.rs`. The campaign seals its digest, and the next milestone needs it to pass as sealed, so it
states the contract and nothing beyond it. It names a closed list: `InMemoryPorts` and its controls, `Kernel` and
its verbs, the record store's `Key`, `Record`, `RecordKind`, `Transaction` and `Expect`, the constructors of the
records that no verb creates (scopes, source cursors, subjects, claims, notes, delegated tasks and arrivals, as
decision 3 lists them), the `Authority` builders, the request and outcome types, the four bound constants and six
refusals of `KernelError`. It builds no event, wait or operation; the cases of I1, I2 and I6 take their tasks from
`intake` and `bind`. It writes no struct literal of a workspace type, reads no `.0`,
matches no `#[non_exhaustive]` enum and reads the other enums by `==`, `matches!` or a partial match, so a field,
a variant or a port method added later leaves it compiling.

Every assertion on stored state reads through an observer store handle that the run leaves alive, the
destination's `writes`, `sends` and `lookup`, the intake's `acked` and `delivered_through`, and the blob store's
`get`; expected values are written in the file. Each verb result is asserted where the call is made, through one
helper, `Call`, whose message names the case, the seed, the run and the call, and a refusal is asserted by its
exact variant, so `NotBuilt` meets no assertion and every case fails at its first verb call at M0. Two results
stand unasserted: those of the killable worker in a kill run, which stops at its first error, and that of the
dispatch that first meets an unknown outcome, whose stored `Unknown` the observer asserts instead, since decision
8 leaves that call's return value to the reference kernel. The calls of `intake` in the I1 cursor case, the
killable worker's outside a kill run and the successor's, are each judged against what the call consumed from the
stored position, read through `delivered_through`: one stored event for each delivery key the call consumed that
no event held at the call, and every other delivery it consumed counted as a duplicate, a repeat inside the same
chunk included, as the entry on the verbs' types defines `duplicates`. The fixture's other `intake` calls are
asserted to succeed and to end by the loop rule.

`tod-core` takes `tod-kernel` as a dev-dependency, a dev-dependency cycle that cargo permits, and only files
under `crates/tod-core/tests/` name `tod_kernel`.
