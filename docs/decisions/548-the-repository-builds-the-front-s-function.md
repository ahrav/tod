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
the bounds and the rule on an answer's end in `548-the-bounds-of-the-front-s-function.md`, its own decoder of an encoded
body, the refusals and fault texts below, and the life of the process: an event over the bound ended the measured source
and gives a 502 here, and the status of an answer's post, which that source did not read, is judged here. The workspace's
checks now read it at every head.

The form has one limit: a party that may call the function directly, or change it, can name any caller to the host.
Who may do either is the deployment's to grant.

**What the function sends.** The principal is `requestContext.identity.userArn` of the gateway's event, the path
`requestContext.resourcePath` and the method `httpMethod`, each a non-empty string of visible ASCII, 0x21 to 0x7E, or
the event is refused. A value with a line end could write a second `x-tod-principal` line, and that rule stops it
ahead of the connection. Of what the caller sent, the body alone goes on. The function reads no header of the caller,
so a caller's own `x-tod-principal` reaches no host.

The body is the event's member `body`. An absent or null member is an empty body, and a string goes on as its bytes, or
decoded where `isBase64Encoded` is true. A body of another type, or a flag that is neither a boolean nor null, is
refused ahead of the connection.

The host's gate asks more of a request. It also refuses a principal that holds a comma or is longer than 2,048 bytes
(`218-the-principal-is-one-header-read-on-a-verified-connection-al.md`), and a method and path outside its own table.
The function sends such a request on. Where the gate's 403 reaches the function, the caller reads that 403 and the log
holds no line, since only a fault writes one.

**What the function reads of its environment.** The deployment sets five variables. `TOD_FRONT_ROOT`, `TOD_FRONT_CERT`
and `TOD_FRONT_KEY` each hold the name of a parameter, whose value is the PEM text. `TOD_FRONT_HOST` holds the host's
address with its port, and `TOD_FRONT_HOST_NAME` the name that the host's certificate is verified for. The platform
sets `AWS_LAMBDA_RUNTIME_API`, the address of its runtime interface, and `AWS_SESSION_TOKEN`, the token for its
parameter reader. The reader's own address comes from no variable: it is `localhost` at port 2773, the reader's default,
so a deployment that moves the reader to another port gives every caller a 502. The function connects to the loopback
addresses of that name alone, and a name that gives none is a fault of the variable ahead of any byte sent.

The host has a variable `TOD_FRONT_CERT` of its own, and the two values have different forms. The host's value is a set
of pinned leaves in any order. The function's value is one ordered chain: its first certificate belongs to the key of
`TOD_FRONT_KEY` and equals a leaf of the host's set, and any further certificate is an intermediate. One parameter can
serve both while it holds one leaf alone.

The parameter of `TOD_FRONT_KEY` has the type `SecureString`. A key whose answer states another type, or none, reads the
fault `TOD_FRONT_KEY is no sealed parameter`, as the host's own reader refuses the host's key. The key alone takes this
rule, because it alone of the three is a secret: whoever holds it can present the certificate under which the host takes
any caller's name. A root and a certificate chain are public, so each is read under any type, as the host reads its own
chain and anchor. The rule reads the type that the store reports at the time of the read. It does not show that the key
was never held in clear. The host's reader is the stricter one on the form of an answer: it refuses one that repeats
`Parameter`, `Type` or `Value`, or that states no `Type`. The function takes the last of a repeated member, and asks for a
`Type` of the key alone.

**What a deployment checks before this crate takes the measured source's place.** That source went on in each case below,
and the function refuses it. The first three give every caller a 502 until the value is corrected.

- The parameter of `TOD_FRONT_KEY` under another type than `SecureString`. Read its type from the store's metadata, which
  shows no byte of the key, and create it again as a `SecureString` where it has another.
- A value of `TOD_FRONT_ROOT` with one certificate twice, with three or more, or with a block of another label.
- A value of `TOD_FRONT_ROOT` or `TOD_FRONT_CERT` with a damaged certificate beside a whole one, or with a block that
  opens inside another.
- A parameter reader that is silent for longer than 5 seconds. The event reads a 502, and the next one asks again.
- An event whose body is no text, or whose flag `isBase64Encoded` is neither a boolean nor null.

**What the function trusts.** The TLS client's root store starts empty and takes the certificates of the value that
`TOD_FRONT_ROOT` names. The host's certificate has to verify under them for the name in `TOD_FRONT_HOST_NAME`.
Session resumption is off, so each connection runs each of these checks. The values come from the platform's
parameter reader on loopback, which takes the function's own session token in a header. The token goes to the program that
answers at that loopback address and to no other host, and the function does not verify which program that is. The
function reads the three values until they make a client and then keeps that client, so a replaced root,
certificate or key takes effect only where a new copy of the function starts. To end the trust in a root, the
deployment also ends each running copy. The function's copies of the key's text are released unzeroed, since the client
that it keeps holds the signing key for as long as the process runs.

A replacement therefore has an order:

- A root. Write the old root and the new one to the value, and end each running copy. Then let the host present a
  certificate under the new root. Then write the new root alone, and end each running copy again. A copy that holds the
  old root alone gives 502 to every caller once the host presents a certificate under the new one.
- The certificate with its key. The function and the host need separate parameters for this time. Add the new leaf to
  the host's set beside the old leaf and start the host again, since the host reads its set at a start alone. Then write
  the function's new chain and its new key under new parameter names, the key as a `SecureString`, and change
  `TOD_FRONT_CERT` and `TOD_FRONT_KEY` to those names in one change of the function's configuration. End each running
  copy. Then take the old leaf out of the host's set and start the host again. The old leaf stays in the set, and inside
  its validity, and the old parameters stay in the store, until each copy that holds or names them has ended.
- A first value that has the right form and is the wrong value. The function keeps the client of such a value too, so
  correct the value and end each running copy. Correct a chain and its key by new names, as above.

The chain and the key are two parameters, and the function reads them by two requests. Where both are written in place, a
copy that starts between the two writes reads a key and a chain that do not belong together. It answers 502 with the fault
`TOD_FRONT_KEY holds no value of its form`, though the key itself is well formed. It keeps no client of such a pair, and a
later event reads the values again. The reader can answer that event from its own cache.

The values of the root and of the certificate pass the listener's rule on PEM text ahead of the TLS library's reader: a
text in which a `-----BEGIN ` line stands inside an open block is refused with the fault of its variable. From such a
text that reader can return a certificate that no block encodes, as
`218-the-listener-s-seam-gains-the-trust-anchor-and-the-principal.md` states. The rule, `nested`, stands in this crate
as a copy, since the crate depends on no crate of the workspace.

The reader passes over text outside a block, and a damaged block can be such text, so the function also counts marks. The
count reads a mark wherever it stands in the text, so a line of a note that holds no mark is taken. Two rules follow:

- Each of the two values. The marks `-----BEGIN CERTIFICATE-----` and `-----END CERTIFICATE-----` each stand as often as
  the reader gives a certificate, or the value is refused with the fault of its variable. This refuses a certificate that
  lost its first line, two that are joined with no line end between them, and one whose two mark lines are indented.
- The roots alone. The value holds a block of no other label, and no certificate twice by its decoded bytes. A deployment
  that replaces a root writes two for a time, and a value that loads as one root would show only when the host changes its
  certificate. The chain of `TOD_FRONT_CERT` takes neither rule: a key's block or a note beside its certificates is
  carried and not judged.

This is stricter than the listener's rule. The listener counts no marks, and it takes a closed block of another label in
its own values.

What the count does not see: a certificate that lost both of its marks, or holds both damaged, is dropped with no fault,
from the roots and from the chain. So is one of the chain that stands under another label. None of these adds a root. A
root that was never written reads as a value of one root, and the function cannot tell that a root is the one the
deployment meant. A value left with no certificate is refused. The listener also refuses a chain whose later certificate
does not parse. The function parses its first certificate alone, and the host's verifier judges the rest.

**What a fault says.** A fault behind the read of an event's id gives the caller status 502 with no body and the log
one line, `front: <id>: <fault>`. An event whose body is over its bound is such a fault, and so is a connection to the
runtime interface that breaks off inside that body. A fault of the runtime interface itself ends the process, with the
fault on standard error: a poll that gives no event with an id, a connection to that interface that breaks off ahead of
an event's whole head or at an answer's post, or a status of 500 or above for an answer's post. Any other status for that
post but 202 gives the log the line `front: <id>: the runtime interface answers <status>`, and the function goes on to the
next event. Where the platform's own time limit ends a copy ahead of its answer, the function writes neither the 502 nor
the line.

A 502 of the function leaves open whether the host ran the request. The caller reads the same empty 502 for a fault ahead
of the send, such as a host that cannot be reached or proven, and for one behind it: an answer that is late, cut, over
`ANSWER_BYTES`, in a framing that is not read, or no UTF-8 text. Behind the second kind an append or a command can already
stand. The log line tells the two apart where its fault belongs to one kind alone. The text of a passed limit belongs to
both, since a handshake that stalls and an answer that is late read alike, so the host may have run such a request too.
The sender's rule of
`219-the-four-endpoints-what-each-answer-promises-and-the-sender.md` holds for both: the event stays with its sender,
which sends it again under the same `id` to the same deployment. The caller of a command reads the present state with the
operator's `status`. That is no receipt for the command, and through the front its answer can pass `ANSWER_BYTES` too.

A refusal of the host's gate, for any of its causes, can read as this 502 where the function is still writing the body:
the host closes with the body unread, and the write then meets the reset that
`217-the-working-figures-of-the-listener.md` records.

No fault's text holds a byte of a key, a certificate, the session token or a body. Six texts follow from that rule, or
from the operator who reads them:

- A host's certificate that the TLS library refuses is logged by the kind of the refusal alone, such as
  `NotValidForNameContext` or `UnknownIssuer`. The library's own text for a wrong name lists the names of the
  presented certificate.
- An encoded body that does not decode reads `the body is no base64 text`, with no byte of the body and no place in
  it.
- A value that the parameter reader answers with a status other than 200 is named by its variable, as in
  `TOD_FRONT_KEY does not read: 400`. The variable's own text stays out, since a deployment that sets the key itself
  there, in the place of its name, would else find the key in the log. A connection to that reader that fails or passes
  its limit is named in the same way, and an answer of status 200 with no value reads `TOD_FRONT_KEY reads as no value`.
  Neither that text nor `TOD_FRONT_KEY is no sealed parameter` holds a byte of the answer.
- A value of `TOD_FRONT_CERT` whose first `CERTIFICATE` section holds no certificate is named by that variable. A key
  that belongs to another certificate reads as the fault of `TOD_FRONT_KEY`.
- A read or a write that passes its limit reads `a read or a write passed its limit of 28 seconds`, or of 5 seconds
  behind the variable's name where it went to the parameter reader. It says neither which step waited nor how long the
  event took. The same text on standard error, where the process ends, is that of an answer's post.
- A value of `TOD_FRONT_HOST_NAME` that is no name, and one of `TOD_FRONT_HOST` that gives no address, are named by
  their variables. The second also gives the system's reason.

**The provider.** This entry also amends two entries on the TLS provider. The first sentence of
`217-ring-is-the-tls-provider-and-nothing-else.md` gives `ring` the listener's TLS and no other role: `ring` is from
now on the provider of the listener's TLS and of the front's client, and holds no third role. The sentence of
`218-the-listener-s-seam-gains-the-trust-anchor-and-the-principal.md`, "a change of provider names it at both calls",
now reads three calls: the third is `ClientConfig::builder()` of `tod-front`, under a recorded expectation of the same
deprecation warning.
