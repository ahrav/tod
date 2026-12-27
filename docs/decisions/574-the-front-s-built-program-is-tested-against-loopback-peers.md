# The front's built program is tested against loopback peers
Area: Listener and gate

This entry replaces two rules of issue #548 for one test target, `crates/tod-front/tests/wiring.rs`. One is the
sentence of its Acceptance 10, quoted whole: "No case sleeps, asserts a wall-clock bound, opens a socket or calls a
platform." The other is its resolved item "no case opens a TLS session". In their place: the cases of this target open
loopback sockets and one TLS session for each event that reaches the host, against peers of its own, and no case
sleeps, asserts a wall-clock bound or calls a platform. The 31 cases in the crate's source keep both rules.

The approval of #548 set the return of such a case: "A loopback case with a second root returns with the ruling on the
built form or with the first change of the function's TLS client." The scene of a host under the second root is that
case.

The reason. The 31 cases open no socket, so none reaches `main`, the socket of `parameter`, or the connect and the TLS
session of `forward`. A session that built none of the crate planted 61 wrong builds in its source, and 29 of them pass
all 31 cases. Among those 29 are builds that send each header of the caller to the host, that send the request with no
TLS session, and that answer every event under the first event's id. Loopback peers in a rig outside the repository tell
27 of the 29 apart. This target tells 24 of them apart, and the other five stand in the list of what it leaves out.

**What the target does.** One case starts the built program once for each of five scenes, with a cleared environment.
Its threads stand on `127.0.0.1` as the platform's runtime interface, the platform's parameter reader and the host,
which is a TLS listener with keys made at each run. Each peer writes a row for a request ahead of its answer, and the
program takes one step at a time, so the rows of a scene stand in one list in the program's order. Three kinds of row
follow them: one for each connection that gave a peer no whole request, one for each line of the program's log, and the
program's end. A connection of the first kind has no place in the program's order, since the program goes on before the
host reads the end of a handshake that the program refused. The case states each row as text or builds it from its
stated parts, and a failure names the scene, the first row that differs and the rows from there on.

A second listener in the reader's form stands beside the first. The scenes set its address in `TOD_FRONT_READER`, a
variable that the program does not read. A build that takes its reader's address from there asks this listener, and its
row shows that.

| Obligation | What the rows state | Scenes |
|---|---|---|
| FW-1, the loop | one ask for each event, one answer under that event's id ahead of the next ask, and the end with exit status 1 where the runtime interface closes an ask or has no address | all five |
| FW-2, the request as sent | the method, the path, the host's name, one principal line, the length and the body, with nothing else of the caller's | the served events, the faults |
| FW-3, the answer's form | the host's status, content type and body; for a fault the empty 502 and one log line with no byte of an event or of the host's body | the served events, the faults |
| FW-4, the trust | a full handshake for each request, with the client certificate and the host's name, and no request to a host under another root | the served events, the second root |
| FW-5, the parameter read | the root, the key and the certificate read once, with the session token, and no ask where the token is not set | the served events, the unset token |
| FW-6, no open descriptor | at each answer the count of the program's open descriptors equals the count at its first request | each scene with an answer |

**The bound of 30 seconds.** The target waits for the end of the program's two streams. A program that is still running
after 30 seconds is ended by the target, and the case fails under the scene's name. No passing run reaches that bound.
Each read of a peer's socket has the same bound, so a silent connection from another process ends as a row and does not
hold the case.

**The port.** The function asks its parameter reader at port 2773 on the loopback addresses of `localhost` and nowhere
else, so the case binds that port on `127.0.0.1`. The port has to be free on each other loopback address that
`localhost` gives, since the function can ask there first. Two runs of the target on one host can meet on the port. A
refused bind fails the case, unless `TOD_SERVE_WAIVED_ARMS` lists the key `reader-port`: the case then asserts nothing,
starts no program and writes one line that opens with `passed over: `.

**What the target leaves out.**

- Five further scenes: a reader that fails the key once, a reader's answer with no value, a post that is answered 400
  and 500, a post that is cut, and a host's name that is not set. In a sketch with ten scenes these five alone caught
  six wrong builds, and one of the 31 cases fails on each of the six.
- Four limits of a wait: the host's socket, the post's dial and the reader's dial with no limit, and the wait for an
  event under the post's limit. A build with one of these faults passes the 31 cases and this target. A case would show
  it by a peer that holds a request for longer than 28 or 5 seconds, and would last that long.
- A connect to the host with no limit. A loopback connect is answered or refused at once, so no row differs.
- A build that gives the host the reader's limit of 5 seconds, for the reason of the four limits above.
- A build that ends the process where the host or the reader refuses the connect. Every scene's peers accept.
- A build whose `parameter` hands `held` another name than the key's variable, so that the check for a sealed parameter
  passes over the key. The scripted key is always a `SecureString`, and the 31 cases call `held` alone.
- The time at which a log line is written: a build that writes it behind the answer's post, or holds it back until the
  program ends. The target reads the log at the program's end.
- A TLS client whose verifier takes a certificate for any name. The host's two certificates hold the right name. Such a
  verifier needs the TLS library's `danger` module, which the source does not name.
- Bytes that a build sends to the host behind a whole request, where they arrive after the host has read that request.
- What a deployment alone reads: the gateway's event form, the names that resolve in a function's sandbox, the
  platform's bound on a posted document, and its capture of the two streams.
