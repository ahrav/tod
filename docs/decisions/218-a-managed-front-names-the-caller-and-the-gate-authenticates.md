# A managed front names the caller and the gate authenticates the front
Area: Listener and gate

The mechanism is D3 of issue #209 in its words: a managed front names the caller, and the host's gate
authenticates the front. The front is a private API of the platform's API gateway with IAM authorization, which
the deployment's stack builds and the repository builds none of. It verifies each caller's SigV4 signature over
the request, IAM authorizes each method there, and it forwards an admitted request to the host over TLS with a
client certificate.

The security policy asks that every endpoint of Tod authenticates its caller, with SigV4 and IAM between services
and the platform's APIs, and that Tod's code implements no authentication protocol of its own and mints no
secret. Verifying a SigV4 signature needs the signer's secret key, which the platform and the caller alone hold,
so the host cannot verify one. The platform's front verifies it, and the host authenticates the front through the
TLS library: the authentication of each endpoint's caller is the front's SigV4 check joined to the host's check
of the front's certificate, and neither part is a protocol of Tod's own.

A wired listener asks each peer for a client certificate and requires none. `Gate::anchored` parses the trust
anchor, a bundle of one or more certificates in PEM text that `TOD_FRONT_CERT` names, and `Listener::new` builds
the TLS library's own client verifier over it, `WebPkiClientVerifier` with `allow_unauthenticated`. Tod's code
checks no signature, chain or date itself. A certificate that the library does not verify ends the handshake
with a TLS alert and no HTTP byte. A connection is verified where the handshake's verified chain begins with a
certificate whose bytes equal, byte for byte, a certificate of the bundle; every other connection is direct. A
certificate that verifies under the bundle and equals none of its certificates, such as a second leaf of an
authority in the bundle, counts as a direct connection, so a bundle admits a leaf only where it holds that leaf
itself. A certificate of the bundle that is an authority admits no connection of its own, since the TLS library
refuses an authority's certificate as a client's end entity. The gate takes the connection's kind from the
handshake before it reads any header, and a direct connection on a wired gate reads the one refusal.
`Gate::anchored` takes at most `ANCHOR_BYTES`, 16 KiB, of PEM text, a conservative input limit that keeps the
names of the bundle's certificates well inside the 16-bit length of the certificate request that carries them.

A start refuses a bundle that holds no certificate a client can present. `Listener::new` gives the TLS library's
client verifier each certificate of the bundle as a client's end entity, with no intermediates and at one reading
of the start's clock, and answers `ListenerError::Anchor` ahead of the bind where the verifier rules out every
one, so the start settles `unhealthy` with the reason `gate`. The verifier rules a certificate out where its
answer rests on the certificate's own fields: an authority's certificate, a certificate whose extended key usage
leaves out client authentication, and a certificate outside its validity period at that reading. Every other
answer counts the certificate as a possible leaf, since intermediates from a client can give it another path: a
bundle whose leaf needs an intermediate that the bundle leaves out starts, and so does one whose leaf stands
outside the name constraint of its issuer in the bundle.
`218-the-listener-s-seam-gains-the-trust-anchor-and-the-principal.md` names the library's answers. The source
calls the verifier that `WebPkiClientVerifier`
builds and names no item of the library's `danger` module, and Tod's code still checks no signature, chain or
date itself.

Session resumption stays off, as `217-session-resumption-is-off-and-the-listener-serves-tls-1-2-be.md` states, so
a verified connection always means that this handshake verified a chain against this start's anchor. An expired
certificate and one for server authentication alone are the TLS library's to refuse.
