# The declared length and a request with no Content-Length
Area: Listener and gate

Behind the principal the gate holds the declared length to the action's bound, `Action::bound`: 1,048,576 bytes
for `POST /v1/intake`, 4,096 for `POST /v1/operator`, and 0 for `GET /v1/health` and `GET /v1/reports`. A
length past the bound reads the one refusal, counted as a refusal on a verified connection, before a byte of the
body is read (R15). The body is read only after admission, by the handler, through a reader that yields at most
the declared length.

Issue #209 bounds the declared length and is silent on an absent one. For the two reads an absent
`Content-Length` and `Content-Length: 0` are both admitted, since whether the front sends the header on a `GET` is
unconfirmed until the host-run lines of PR8 read it. For the two posts an absent `Content-Length` reads the
refusal, since the length of its body would be unknown, and `Content-Length: 0` is admitted and is the handler's
to answer.

No endpoint exists at this change's head. The one handler that the entry gives the listener answers every
admitted request with status 503 and 0 bytes, one of the host's five answers, and PR5 puts the four handlers in
its place.
