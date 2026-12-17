# The seam between the listener and the package tod
Area: Listener and gate

The listener's crate knows the four actions and no endpoint's behaviour; the endpoints' code stands in `tod`.
The seam below is the one the wired gate's and the endpoints' changes build on, and neither changes it:

- `Listener::new(key, chain, gate)` takes the listener's key and its certificate chain as PEM text and a `Gate`.
  It answers `ListenerError::Chain` where the PEM parser refuses the chain, finds no certificate in it, or an
  entry after the leaf fails to parse as an X.509 certificate by the TLS library's parser, which also refuses a
  version 1 certificate and an unknown critical extension, and `ListenerError::Key` for every other refusal: a
  key that the parser or the TLS library refuses, a leaf that the library cannot parse, and a key that differs
  from the leaf's. The last two rest on `ring`'s keys, which give the TLS library their public key to parse the
  leaf and compare.
- `Listener::bind(address, port)` binds in one call and answers a `Bound`; `Bound::serve(handler)` starts the
  eight workers in a second and answers a `Serving`, so the entry settles its start between the two. Where the
  system refuses a thread, `serve` sets the workers' stop flag, behind whose lock each worker waits before its
  first accept, joins the workers already started and answers `ListenerError::Spawn`.
  `Bound::serve_on(handler, clock)` starts them on a clock that its caller passes, from which each worker reads
  its accept time and its deadlines, so a case drives the workers' clock; `serve` passes the system's monotonic
  clock. A step of that clock takes effect at the worker's next read, write or flush: a socket call already in
  progress runs to the time left that the call took. `Serving` is `must_use`. A dropped `Serving` sets its
  workers' stop flag and joins the eight workers: an idle worker leaves when its accept ends at the listening
  socket's receive timeout of `PAUSE`, a worker in service when its connection ends, and the port is free when
  the drop returns.
- The bind site admits `127/8`, `10/8`, `172.16/12` and `192.168/16` alone and answers
  `ListenerError::Address` for every other address, `0.0.0.0`, every IPv6 address and a public one among them.
  Where the gate is unwired it binds `127.0.0.1` at the given port whatever the address (R16), and a port of 0
  binds a port the system picks. It is the one bind call of the workspace's sources.
- The gate is asked with the parsed head. A handler is called with the gate's `Admission`, which shows the
  action and the declared length, and with a reader of the body that yields at most that length, under the
  body's deadline: a body that ends short of the length reads `UnexpectedEof`, and a passed deadline reads
  `TimedOut` or `WouldBlock`, after which the connection closes with no HTTP byte whatever the handler answers.
  The reader takes the bytes that the head's last read carried past its end first.
- A handler answers an `Answer`: a `Code` of 200, 202, 400 or 503 and the body's bytes. The listener writes the
  status line, `Content-Length`, `Content-Type: application/json` exactly where the body holds a byte, and
  `Connection: close`.
- The caller reads the gate's two counts through a `Refusals` handle, which `Bound::refusals` gives before the
  workers start, so a handler can hold one; `Bound::wired` says whether the gate holds a trust anchor.
- `Listener::connection` serves one request over a `Transport`, whose `limit` takes the time left before each
  read, each write and each flush, on a clock that the caller passes, so a case drives a stream of its own under
  an injected clock, and the workers drive the accepted socket on the clock that `serve` or `serve_on` gives
  them. A transport whose flush can block finishes it within the limit it was last given. A head that completes
  at or past the head's deadline closes with no HTTP byte and moves no count. `Outcome::Closed` after the
  answer's first write has started reports a local write or flush that failed, and the peer may hold part or
  all of the answer; `Outcome::Refused` and `Outcome::Answered` report the answer's local write, and the close
  alert behind it is best effort.

At this change's head `tod::serve::entry` takes the key and the chain from its caller as PEM text in
`tod::serve::Tls`, the form that the three references of the wired gate's change hold, and no trust anchor. The
wiring builds the listener with an unwired gate after `data` is open and binds it there; the entry settles the
health file, starts the workers with one handler that answers 503 with 0 bytes, and prints
`tod serve: started on <address>:<port>`, which a case reads after it passes `--port 0`; a worker that the
system refuses ends the start `unhealthy` with `listener` at status 1. No request reaches the
handler at this head. The wired value holds the bound listener as the field `listener`, which the shadow case
destructures.

On a host whose kernel refuses the `getrandom` system call, the TLS provider reads the random device through a
descriptor of its own, which SV-14's count does not hold; the first deployment's hosts serve the system call,
and the shadow case of acceptance line A7 holds on them.
