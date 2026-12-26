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
case and no review of the repository read it. The crate starts from that measured source and keeps its behavior,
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
alone.

**What a fault says.** A fault gives the caller status 502 with no body and the log one line. No fault's text holds a
byte of a key, a certificate, the session token or a body, and two texts differ from the measured source for that
rule and for the operator who reads the log:

- The TLS library's text for a host whose certificate holds another name lists the names of the presented
  certificate. The function logs the kind of the refusal alone, such as `NotValidForNameContext` or `UnknownIssuer`.
- A value of `TOD_FRONT_CERT` that is framed as PEM and holds no certificate reads `TOD_FRONT_CERT holds no value of
  its form`. The measured source named `TOD_FRONT_KEY` there. A key that belongs to another certificate still reads
  as the fault of `TOD_FRONT_KEY`.

**The provider.** This entry also amends the first sentence of `217-ring-is-the-tls-provider-and-nothing-else.md`:
`ring` is from now on the provider of the listener's TLS and of the front's client, and holds no third role. The
function takes the process-default provider through `ClientConfig::builder()`, as the listener does through
`ServerConfig::builder()`, under a recorded expectation of the same deprecation warning at that one call. A build that
enables a second provider feature of `rustls` panics there, and the crate's cases that build a client turn red.
