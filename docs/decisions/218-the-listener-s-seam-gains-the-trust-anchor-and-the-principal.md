# The listener's seam gains the trust anchor and the principal
Area: Listener and gate

This entry supersedes the following statement in `217-the-seam-between-the-listener-and-the-package-tod.md`:
"The seam below is the one the wired gate's and the endpoints' changes build on, and neither changes it:"
The wired gate adds an anchor error to listener construction and a principal to each admission. The clauses
quoted below give the rest of the changes to that interface.

"`Listener::new(key, chain, gate)` ... answers `ListenerError::Chain` where ..., and `ListenerError::Key` for every
other refusal": from this change it answers `ListenerError::Anchor` where the TLS library builds no client
verifier over a wired gate's trust anchor or that verifier rules out every certificate of the anchor as a
client's leaf, `ListenerError::Chain` also for a chain that the two checks below refuse, and `ListenerError::Key`
for every other refusal. `Gate::anchored` answers `ListenerError::Anchor` where the bundle is longer than
`ANCHOR_BYTES`, the PEM parser refuses the bundle, the bundle holds no certificate, or the TLS library refuses one
of its certificates as a trust anchor.

The start asks the verifier about each certificate of the anchor with no intermediate, and the verifier rules a
certificate out as a client's leaf where its answer rests on the certificate's own fields: an authority's
certificate presented as an end entity (the library's `CaUsedAsEndEntity`, which it wraps in
`CertificateError::Other` and which the gate reads by that name), an extended key usage that holds no client
authentication (`InvalidPurpose`, `InvalidPurposeContext`), or a validity period that the start's clock reading
stands outside (`Expired`, `ExpiredContext`, `NotValidYet`, `NotValidYetContext`). `Listener::new` answers
`ListenerError::Anchor` where every certificate of the anchor is ruled out so. Every other answer of the library
admits the start, an unknown issuer, a bad signature, a name constraint and the other answers of the path's
building among them, since an intermediate that a client sends can give the certificate another path: a pinned
leaf outside the name constraint of its issuer in the bundle is admitted with that issuer's certificate under a
second root of the bundle. The handshake's verifier is unchanged and judges each chain that a client presents. A
bundle whose every leaf is not yet valid, or a clock set wrong, keeps a start down until a valid leaf stands.

A wired start reads its clock once and judges every certificate of the anchor at that reading; an unwired start
reads no clock. `Listener::new` reads the system's clock, and `Listener::new_on(key, chain, gate, clock)` reads a
clock that its caller passes, as `Bound::serve_on` does for the workers. A reading before 1970 answers
`ListenerError::Anchor`: the library takes its time as a count of seconds from 1970, and the start converts the
reading with that refusal in the place of the panic of the library's own clock call.

The library is `rustls` 0.23.49 over `rustls-webpki` 0.103.17. It folds `CaUsedAsEndEntity` into
`CertificateError::Other` beside the path's `NameConstraintViolation` and exports no name for the wrapped
value's type, so the gate reads that answer by its text. The two authority rows of the listener's case
`a_bundle_with_no_certificate_that_can_be_a_clients_leaf_wires_no_listener` are the guard: a change of the
library's text turns them red. Two more values fold an answer of the certificate's own fields with an answer of
the path, and each admits the start: `CertificateError::BadEncoding`, which holds a DER fault of the
certificate's validity, basic constraints or extended key usage beside a DER fault of an anchor's name
constraints, and `Other` with any other text, which holds an empty extended key usage extension and the
parser's refusals of the certificate beside the faults of a name constraint. The handshake's verifier refuses
such a certificate at each handshake as before.

The TLS library's PEM reader replaces the label of an open block at a second `-----BEGIN ` line and keeps the
base64 text it has collected, so it can return a certificate that no block of the text encodes. One check of the
listener's crate, `nested`, reads the text ahead of that reader: the bundle in `Gate::anchored`, where it answers
`ListenerError::Anchor`, and the chain in `Listener::new`, where it answers `ListenerError::Chain`. It refuses a
text in which a `-----BEGIN ` line stands inside an open block. It ends lines at `\n` and at `\r` and takes a
block's label and its `-----END ` line as that reader does, so text outside blocks and a closed block of another
label pass as before. The key's text stays with the reader alone: the TLS library takes a key only where it and
the leaf's public key are one key pair.

`Listener::new` answers `ListenerError::Chain` ahead of any parse where the chain's text is longer than
`CHAIN_BYTES`, 16 KiB. The service's entry reads the chain through the reader of referenced values, whose bound
is the same 16 KiB, so a direct caller of the listener has the bound that the entry has. The figure is a working
figure of the listener, as `ANCHOR_BYTES` is.

A `Serving` is not `Send`. A private marker field keeps the handle that joins the workers on the thread that
made it: a handler is `Send` and `Sync`, so it can hold no `Serving`, and no worker joins itself by dropping one.
The entry keeps the value on its own thread and joins every worker at shutdown, as before.

"A handler is called with the gate's `Admission`, which shows the action and the declared length": from this
change the admission also shows the principal's one value, `Admission::principal`, which no handler reads in this
increment.

The gate's causes of refusal gain `Cause::Direct`, `Cause::Principal` and `Cause::Bound`, and `refusal` stays total
with no wildcard arm, so every cause gives the same bytes on both kinds of connection.

A handler reads its body through a reader that answers `TimedOut` once the worker's clock has reached the body's
deadline, before a read and after the TLS library's fill and ahead of any copy, whether the fill gave bytes, an
end or an error; a fill that the transport's own timeout ends keeps its kind. So plaintext that the TLS library
already holds, or that a fill brings at the deadline, reaches no handler past that deadline. A worker drops a
caught panic's payload where it is text, a `String` or a `&'static str`, and leaks a payload of any other type
without running its destructor, so an unwinding handler's panic that a worker catches ends no worker; a direct
call of `Listener::connection` passes the handler's unwind to its caller.

This entry ends, on the point it names, a sentence of the same file's list: "`Bound::serve(handler)` starts the
eight workers in a second and answers a `Serving`, so the entry settles its start between the two". From this
change the entry settles its start behind `Bound::serve` and the start of the writer of the start line.

This entry also ends, on the point it names, a sentence of the same file: "the entry settles the health file,
starts the workers with one handler that answers 503 with 0 bytes, and prints
`tod serve: started on <address>:<port>`". From this change the entry starts the workers and the writer of that
line, then settles the health file, then releases the writer, as
`218-a-start-reads-its-three-references-between-the-open-of-data.md` states.

The entry's one handler reads the admitted request's declared body to a sink, through the reader it is given and
so inside the declared length and the body's deadline, and then answers 503 with 0 bytes. An upload left unread at
the close can end the connection in a reset that hides the answer from the client; with the body read, a client
that sends an upload of the admitted size reads the 503. A body that passes its deadline closes the connection
with no answer, as for every handler.

It ends two sentences of `217-ring-is-the-tls-provider-and-nothing-else.md`, and the rest of that file stands.
"The listener's call holds the one recorded expectation of that warning, an `#[expect(deprecated, reason = ...)]`
on the statement that calls `ServerConfig::builder`": from this change the wired listener's call of
`WebPkiClientVerifier::builder`, which takes the process-default provider as well, holds a second expectation of
the same form. "The change then names the provider at the one call, through `builder_with_provider`": a change of
provider names it at both calls, through `ServerConfig::builder_with_provider` and
`WebPkiClientVerifier::builder_with_provider`.
