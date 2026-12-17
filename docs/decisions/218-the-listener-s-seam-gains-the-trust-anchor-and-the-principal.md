# The listener's seam gains the trust anchor and the principal
Area: Listener and gate

This entry ends two sentences of `217-the-seam-between-the-listener-and-the-package-tod.md` on the point each
names, and the rest of that file stands.

"`Listener::new(key, chain, gate)` ... answers `ListenerError::Chain` where ..., and `ListenerError::Key` for every
other refusal": from this change it answers `ListenerError::Anchor` where the TLS library builds no client
verifier over a wired gate's trust anchor, and `ListenerError::Key` for every other refusal. `Gate::anchored`
answers `ListenerError::Anchor` where the PEM parser refuses the bundle, the bundle holds no certificate, or the
TLS library refuses one of its certificates as a trust anchor.

"A handler is called with the gate's `Admission`, which shows the action and the declared length": from this
change the admission also shows the principal's one value, `Admission::principal`, which no handler reads in this
increment.

The gate's causes of refusal gain `Cause::Direct`, `Cause::Principal` and `Cause::Bound`, and `refusal` stays total
with no wildcard arm, so every cause gives the same bytes on both kinds of connection.
