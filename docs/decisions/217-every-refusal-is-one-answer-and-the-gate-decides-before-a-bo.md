# Every refusal is one answer, and the gate decides before a read past the head
Area: Listener and gate

The gate of the listener decides on a request's head before a handler runs and before the listener makes a read
past the one that completed the head, in D5's order of issue #209: an unwired gate refuses; the connection is verified; the framing holds;
the method and the target equal, byte for byte, one of `POST /v1/intake`, `GET /v1/health`, `GET /v1/reports`,
`POST /v1/operator`; the principal holds; the declared length is within the action's bound. This change builds
the first, the third and the fourth step, with the refusal, the two counts and the admission value; the wired
gate's change builds the second, the fifth and the sixth. A gate is unwired while its trust anchor is empty, and
at this change's head every gate is unwired, so every request reads the refusal at the first step, and the pure
functions `framing` and `Action::select` hold the third and the fourth step by their own tables.

The framing holds where the target opens with `/`, which tells the origin form from the asterisk, absolute and
authority forms; a fragment or a malformed escape behind the slash passes the framing and fails the pair step.
The head holds no `Transfer-Encoding`, and
it holds at most one `Content-Length`, whose value is the ASCII digits of a `u64`; a head with none declares 0.
The gate decodes, folds and cleans nothing. A head over a bound, or one that does not parse, is no request: the
connection closes with no HTTP byte.

Every refusal is the same bytes for every cause, built by one total function, `refusal`, with no wildcard arm:

    HTTP/1.1 403 Forbidden
    Content-Length: 0
    Connection: close

and the empty line, each line ended by CR LF. No header names a reason, and the refusal carries no body and no
`Date`. RFC 9110, section 6.6.1, asks an origin server with a clock to send `Date` in each 4xx answer; the
refusal leaves it out, so its bytes are equal for every cause at every time and tell a caller nothing of the
host's clock. The listener writes no `Date` in any answer.

The cause moves one of two counts, refusals on a direct and on a verified connection, before the refusal's bytes
are written, and no log line. A connection that sends no request moves neither. The caller reads both through
a `Refusals` handle; at this head every connection is direct, since no client certificate is asked for.

A handler runs only with an `Admission`, whose fields are private to the gate's module, so the gate's judgement of
a head is its one constructor. A `compile_fail` doc test builds the value outside the crate, beside a doc test
that differs from it in that one expression and compiles. The workspace implements no certificate-verifier trait
of the TLS library and names no item of its `danger` modules, and the listener's crate reads no environment value
and branches on no feature and on no test build: no setting makes the gate admit.
