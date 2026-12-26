# The repository builds the front's function
Area: Listener and gate

This entry amends `218-a-managed-front-names-the-caller-and-the-gate-authenticates.md` in one sentence, quoted
whole: "The front is a private API of the platform's API gateway with IAM authorization, which the deployment's
stack builds and the repository builds none of." In that sentence's place: the gateway and the stack stay the
deployment's, and the function between the gateway and the host is the crate `tod-front` of this repository, which
opens the TLS session to the host and presents the front's client certificate. Every other sentence of that entry
stands.

The reason. The gateway hands each admitted request to a function, so the function stands on the path of every
caller, and it writes the line by which the host knows the caller. Its source stood outside the repository, where no
case and no review of the repository read it. The crate starts from that measured source and keeps its behavior but for
the bounds of `548-the-bounds-of-the-front-s-function.md`, its own decoder of an encoded body and the fault texts below,
and the workspace's checks now read it at every head.

The form has one limit: a party that may call the function directly, or change it, can name any caller to the host.
Who may do either is the deployment's to grant.

**What the function sends.** The principal is `requestContext.identity.userArn` of the gateway's event, the path
`requestContext.resourcePath` and the method `httpMethod`, each a non-empty string of visible ASCII, 0x21 to 0x7E, or
the event is refused. A value with a line end could write a second `x-tod-principal` line, and that rule stops it
ahead of the connection. Of what the caller sent, the body alone goes on. The function reads no header of the caller,
so a caller's own `x-tod-principal` reaches no host.

**What the function trusts.** The TLS client's root store starts empty and takes the certificates of the value that
`TOD_FRONT_ROOT` names. The host's certificate has to verify under them for the name in `TOD_FRONT_HOST_NAME`.
Session resumption is off, so each connection runs each of these checks. The values come from the platform's
parameter reader on loopback, which takes the function's own session token in a header. The token goes to that reader
alone. The function reads the three values until they make a client and then keeps that client, so a replaced root,
certificate or key takes effect only where a new copy of the function starts. To end the trust in a root, the
deployment also ends each running copy.

**What a fault says.** A fault behind the read of an event's id gives the caller status 502 with no body and the log
one line, `front: <id>: <fault>`. A fault of the runtime interface itself ends the process, with the fault on standard
error. No fault's text holds a byte of a key, a certificate, the session token or a body. Four texts follow from that
rule, or from the operator who reads them:

- A host's certificate that the TLS library refuses is logged by the kind of the refusal alone, such as
  `NotValidForNameContext` or `UnknownIssuer`. The library's own text for a wrong name lists the names of the
  presented certificate.
- An encoded body that does not decode reads `the body is no base64 text`, with no byte of the body and no place in
  it.
- A value that the parameter reader answers with a status other than 200 is named by its variable, as in
  `TOD_FRONT_KEY does not read: 400`. The variable's own text stays out, since a deployment that sets the key itself
  there, in the place of its name, would else find the key in the log.
- A value of `TOD_FRONT_CERT` whose first `CERTIFICATE` section holds no certificate is named by that variable. A key
  that belongs to another certificate reads as the fault of `TOD_FRONT_KEY`.

**The provider.** This entry also amends two entries on the TLS provider. The first sentence of
`217-ring-is-the-tls-provider-and-nothing-else.md` gives `ring` the listener's TLS and no other role: `ring` is from
now on the provider of the listener's TLS and of the front's client, and holds no third role. The sentence of
`218-the-listener-s-seam-gains-the-trust-anchor-and-the-principal.md`, "a change of provider names it at both calls",
now reads three calls: the third is `ClientConfig::builder()` of `tod-front`, under a recorded expectation of the same
deprecation warning.
