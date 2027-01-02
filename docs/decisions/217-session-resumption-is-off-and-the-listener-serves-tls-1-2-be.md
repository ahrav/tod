# Session resumption is off, and the listener serves TLS 1.2 beside TLS 1.3
Area: Listener and gate

The listener's TLS settings switch session resumption off in two lines: `session_storage` is
`NoServerSessionStorage`, so the listener stores no session for a stateful resumption, and `send_tls13_tickets`
is 0, so it sends no TLS 1.3 ticket; its ticketer is the library's default, which produces none. Every handshake
is then a full handshake. The reason is the gate's rule (LS-9 of the catalog of `tod serve`): a request is
admitted only where this handshake verified a chain, and a resumed session would carry a chain that an earlier
handshake verified. The cost is one full handshake for each connection, and each connection carries one request.

The listener serves TLS 1.2 beside TLS 1.3, the library's default versions under the feature `tls12`, since the
managed front speaks TLS 1.2 to a backend (D7 of issue #209). The deployment's probes complete a handshake and
read the refusal over each of the two versions.

An unwired listener asks no peer for a client certificate (SV-27), so a peer with one completes the handshake
without sending it; the wired gate's change asks for one and requires none.
