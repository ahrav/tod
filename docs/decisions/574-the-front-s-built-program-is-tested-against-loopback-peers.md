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

This entry also replaces the last clause of one sentence of `548-tod-front-joins-the-workspace-fifteen-crates.md`,
quoted whole: "It depends on no crate of the workspace, no crate depends on it, and nothing in the repository starts it."
In place of that clause: no production code of the repository starts the program, and this target alone starts it,
against peers of its own. The rest of that entry stands.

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
stated parts, and a failure names the scene, the first row that differs and the rows from there on. The expected
runtime `Host` contains the bound listener's address. Within a header line the peer escapes backslashes and vertical
bars, so a literal vertical bar in a value remains distinct from the separator between lines.

The target is compiled on Linux alone, since the runtime interface's peer counts the entries of `/proc/<pid>/fd` for
FW-6. On another system the test binary holds no such case, so a run on Linux gives the verdict on FW-1 to FW-6. The
target keeps the lock of the rows from the program's start until it has stored the process id of that path, so the first
count reads the program's own directory.

The runtime interface's peer closes the first ask behind the last event unanswered, and the program ends on that. It
holds each later ask open. A build that passes over the fault and asks again therefore adds one row and ends at the
bound below, and does not add a row for each ask of a loop.

A second listener in the reader's form stands beside the first. The scenes set its address in `TOD_FRONT_READER`, a
variable that the program does not read. A build that takes its reader's address from there asks this listener, and its
row shows that.

| Obligation | What the rows state | Scenes |
|---|---|---|
| FW-1, the loop | one ask for each event, one answer under that event's id ahead of the next ask, and the end with exit status 1 where the runtime interface closes an ask or has no address | all five |
| FW-2, the request as sent | the method, the path, the host's name, one principal line, the length and the body, with nothing else of the caller's | the served events, the faults |
| FW-3, the answer's form | the host's status, content type and body; for a fault the empty 502 and one log line with no byte of an event or of the host's body | the served events and the faults for the host's answer; the faults, the second root and the unset token for the empty 502 and its log line |
| FW-4, the trust | a full handshake for each request, with the client certificate and the host's name, no request to a host under another root, and no request to a host under another name | the served events and the faults for the handshake; the second root for no request, by the root at its first event and by the name at its second |
| FW-5, the parameter read | the root, the key and the certificate read once, with the session token; where the first event's read of the key gives a plain `String`, the root and the key read at that event and all three at the next, so the root and the key twice and the certificate once; and no ask where the token is not set | the served events and the second root for the one read; the faults for the reads around a plain key; the unset token for no ask |
| FW-6, no open descriptor | at each answer the count of the program's open descriptors equals the count at its first request | each scene with an answer |

**The bound of 30 seconds.** The program's exit and the end of its two streams share one deadline. A program that is still running
after 30 seconds is ended by the target, and the case fails under the scene's name. No passing run reaches that bound.
Each read of a peer's socket has the same bound, which starts again at each read, so one silent connection from another
process ends as a row. Behind the program's end the target opens one connection to each peer and waits at most 60
seconds for its close, so that each earlier connection has its row. A peer that another process keeps busy past that
wait, by single bytes or by several silent connections, fails the case under the names of the scene and the peer. That
limit is a failure's path alone as well.

**What is kept.** The target limits a request's head and body to 64 KiB each, measured in wire bytes before it
formats the row. Bytes read ahead past `Content-Length` count toward the body limit. For a runtime POST, the peer
sends its answer and closes its write half. It adds later bytes to the same post's row up to the body limit. One
extra byte detects an overrun. An overrun or a read error, including a timeout, fails the scene. In a completed scene
the target reads the program's two streams side by side to EOF. It keeps the first 64 KiB of each and reports the count of omitted bytes
on a further line.

**The port.** The function asks its parameter reader at port 2773 on the loopback addresses of `localhost` and nowhere
else, so the case binds that port on `127.0.0.1`, which `localhost` has to give. The port has to be free on each other
loopback address that `localhost` gives, since the function can ask there first. Two runs of the target on one host can
meet on the port. A refused bind fails the case, unless `TOD_SERVE_WAIVED_ARMS` lists the key `reader-port`: the case
then asserts nothing, starts no program and writes one line that opens with `passed over: `. The function that decides
this is a copy of `waived` in `crates/tod/tests/service/support.rs`. While the case holds the port it runs its own test
binary three times and states the exit status and the line of each run: with no key, with two keys that only contain
`reader-port`, and with the key in a list.

**What the target leaves out.**

- Five further scenes: a reader that answers the key with an error status, a reader's answer with no value, a post that
  is answered 400 and 500, a post that is cut, and a host's name that is not set. In a sketch with ten scenes these five
  alone caught six wrong builds, and one of the 31 cases fails on each of the six. The scene of faults between served
  events holds a first read of the key that ends in a fault by its kind, with status 200.
- Four limits of a wait: the host's socket, the post's dial and the reader's dial with no limit, and the wait for an
  event under the post's limit. A build with one of these faults passes the 31 cases and this target. A case would show
  it by a peer that holds a request for longer than 28 or 5 seconds, and would last that long.
- A connect to the host with no limit. A loopback connect is answered or refused at once, so no row differs.
- A build that gives the host the reader's limit of 5 seconds, for the reason of the four limits above.
- A build that ends the process where the host refuses the connect, or where each loopback address of `localhost` refuses
  the reader's. Every scene's peers accept on `127.0.0.1`. A build that ends at one refused dial of the reader can fail
  the target only on a host where `localhost` gives an address with no listener ahead of `127.0.0.1`.
- The time at which a log line is written: a build that writes it behind the answer's post, or holds it back until the
  program ends. The target reads the log at the program's end.
- Bytes that a build sends to the host behind a whole request, where they arrive after the host has read that request.
- Whether the service's own listener admits the request. The host is a peer of this target: it records the request, answers
  by the scene's list and applies no rule of the gate in `crates/tod-listener-https`. That gate admits
  `POST /v1/operator` and refuses the scene's `PUT /v1/operator`, so the scene's 200 shows what the program forwards and
  not what the listener admits. The listener's own cases send each admitted pair with `Host`, one principal and
  `Content-Length: 0`. None of them sends the program's exact head, with its `Connection: close` line.
- What a deployment alone reads: the gateway's event form, the names that resolve in a function's sandbox, the
  platform's bound on a posted document, and its capture of the two streams.
