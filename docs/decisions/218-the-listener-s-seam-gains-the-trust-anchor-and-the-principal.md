# The listener's seam gains the trust anchor and the principal
Area: Listener and gate

This entry ends two sentences of `217-the-seam-between-the-listener-and-the-package-tod.md` on the point each
names, and the rest of that file stands.

"`Listener::new(key, chain, gate)` ... answers `ListenerError::Chain` where ..., and `ListenerError::Key` for every
other refusal": from this change it answers `ListenerError::Anchor` where the TLS library builds no client
verifier over a wired gate's trust anchor, and `ListenerError::Key` for every other refusal. `Gate::anchored`
answers `ListenerError::Anchor` where the bundle is longer than `ANCHOR_BYTES`, the PEM parser refuses the bundle,
the bundle holds no certificate, or the TLS library refuses one of its certificates as a trust anchor.

"A handler is called with the gate's `Admission`, which shows the action and the declared length": from this
change the admission also shows the principal's one value, `Admission::principal`, which no handler reads in this
increment.

The gate's causes of refusal gain `Cause::Direct`, `Cause::Principal` and `Cause::Bound`, and `refusal` stays total
with no wildcard arm, so every cause gives the same bytes on both kinds of connection.

A handler reads its body through a reader that answers `TimedOut` once the worker's clock has reached the body's
deadline, before a read and after one, so plaintext that the TLS library already holds reaches no handler past
that deadline. A worker drops a caught panic's payload inside a second catch and leaks a payload that the drop
raises, so a handler's panic ends no worker whatever its payload.

This entry also ends, on the point it names, a sentence of the same file: "the entry settles the health file,
starts the workers with one handler that answers 503 with 0 bytes, and prints
`tod serve: started on <address>:<port>`". From this change the entry starts the workers and the writer of that
line, then settles the health file, then releases the writer, as
`218-a-start-reads-its-three-references-between-the-open-of-data.md` states.

It ends two sentences of `217-ring-is-the-tls-provider-and-nothing-else.md`, and the rest of that file stands.
"The listener's call holds the one recorded expectation of that warning, an `#[expect(deprecated, reason = ...)]`
on the statement that calls `ServerConfig::builder`": from this change the wired listener's call of
`WebPkiClientVerifier::builder`, which takes the process-default provider as well, holds a second expectation of
the same form. "The change then names the provider at the one call, through `builder_with_provider`": a change of
provider names it at both calls, through `ServerConfig::builder_with_provider` and
`WebPkiClientVerifier::builder_with_provider`.
