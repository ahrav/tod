# The link's listener has one path, three statuses and no caller check
Area: Sessions

`tod link` serves its program one loopback address, which the program takes for its model provider. Each admitted
request becomes one call frame to the parent, and the parent's answer frame becomes the program's answer (KTD14 of
#509).

**The bind.** One call of `TcpListener::bind` on `Ipv4Addr::LOCALHOST` at port 0, in `crates/tod/src/link/http.rs`. The
system chooses the port, and no setting widens the bind. The function `link_listener` holds the call, and the word's run
calls it on one line behind the test variable; the case `one_bind_call_stands_in_the_workspaces_sources` pins that line.

**The reader is the listener crate's.** `tod_listener_https::read_head` reads the head under its two bounds,
`HEAD_BYTES` and `HEADERS`, and `framing` judges the target and the length. It is public, its cases are landed, and it
adds no line to a manifest. So the listener, the word's run and the result file's read compile under the binary's four
features. The link keeps the method, the target and the length, compares them and drops every header, so a key that a
program sends is never framed, stored or logged.

| The request, in the order of the checks | Status | Frame |
|---|---|---|
| a head that the reader refuses; another method or target than `POST` and `/messages`, compared as exact bytes; a target, coding or length that `framing` refuses; a length absent or 0 | 400 | none |
| a stated length over `BODY_MAX`, compared as 64 bits ahead of any buffer | 413 | none |
| every other, once its whole body has arrived | 200, once the answer frame arrives | one call frame that equals the body |

A request of the last row whose body ends early, by a close, a reset or any other failed read, gets no status and no
call frame. The link then ends the session as a failed turn, as the decision on the peer and the program states. A
body that is still arriving ends nothing: it holds the listener, as "One at a time" says. Behind a 400 or a 413 a body
cut short is dropped, and the listener goes on.

**The answer.** `HTTP/1.1 200 OK`, `HTTP/1.1 400 Bad Request` or `HTTP/1.1 413 Content Too Large`, then
`Content-Length`, `Content-Type: application/json` and `Connection: close`, in the order and letter case of the
listener crate's own answer and on every answer, one of 0 bytes included. A 200 carries the answer frame's bytes
whole. A 400 and a 413 each carry one constant document in the provider's error form, which holds no byte of the
request.

**An answer with a body unread.** Behind a 400 or a 413 the link closes its write side, reads and drops what the
program still sends, up to the stated length or the program's close, and then closes. A program whose body is dropped
so reads the status and no reset (RFC 9112, section 9.6). An absent length reads as 0 and drops nothing. A head that
the reader refuses, and a target, coding or length that `framing` refuses, state no usable length, and there the drop
ends at the program's close alone. The drop keeps no byte.

**One at a time.** One connection is served at a time, with one request each, and the next waits in the system's
accept queue. The link owns no timer: a held connection holds the listener until the session ends, which costs the
program's own session alone. A client that closes ahead of its answer loses it, and the late answer is written to no
later connection, as long as the parent writes one answer for each call frame. The link does not check that: the
decision on the peer and the program states what its mark does not see.

**What a client that left still costs.** Its exchange holds the listener until its answer frame arrives. A queued
request whose head and body had arrived whole is still read and framed behind it, although its client has closed by
then. So a program that gives up an attempt and sends it again puts one more call frame at the parent, and its next
answer waits behind the earlier ones. What a frame costs there is the parent's to decide. A queued client that closed
with a part of its body unsent ends the session as a failed turn, as above. The link does not take the end of a
client's bytes as its leave: a client that closed its write side alone still waits for its answer.

**No caller check, under the test bypass alone.** The project's security policy says:

- "A listener binds to 127.0.0.1, or to the private network of the deployment where other hosts of the deployment reach
  it."
- "Every endpoint of Tod authenticates its caller."
- "A gate verifies a credential. A gate whose verifier is unwired rejects every request, and a test bypass stays off
  unless a variable named for its purpose, such as `TOD_AUTH_TEST_BYPASS`, turns it on in a test (`gate-fail-closed`)."
- "A fail-closed gate binds to 127.0.0.1 until its verifier is wired."
- "Tod's code mints no secret of its own and implements no authentication protocol of its own: it uses the platform's
  mechanisms and open-source libraries that implement them."

The first is the ground of the loopback bind. By the third the listener stands only where `TOD_SESSION_TEST_NO_UNIT`
holds `1`. The check that is owed is the network namespace of the session's sandbox unit, a mechanism of the platform
as the last asks, which a later increment builds. Whether that namespace is the caller's authentication in the
policy's sense is a decision of its own, recorded before any code path starts a session outside a test.

**What the bypass costs while it is on.** A process on the same host that learns the port can post a body, which becomes
one call frame to the link's parent. Once `tod peer`, a later ticket's word, is that parent, the frame becomes one
provider call of the task against the in-memory model stand-in: a red case, with no credential, no provider and no
spend. That holds while no code path joins a child-process runner to a real provider, which the landed source check on
the runner's names and the in-memory stand-ins of the service's ports hold today. The same process can also hold the
listener, or end the running test session as a failed turn with a body that it cuts short.

**The landed sentences this decision narrows.** Each landed file keeps its bytes.

- `217-the-seam-between-the-listener-and-the-package-tod.md`: "It is the one bind call of the workspace's sources."
- `217-the-repository-holds-a-listener.md`: "From this change the repository holds one listener, in
  `crates/tod-listener-https`: one TLS socket bound to loopback or a private IPv4 address, `127.0.0.1` while its gate
  holds no trust anchor, which the service's entry starts."
- The same file: "The security policy's listener search now finds the one bind call, `TcpListener::bind` in
  `crates/tod-listener-https/src/server.rs`, which binds a loopback or private address alone, and the search of #84's
  closing acceptance line for `std::net`, `std::os::unix::net` and `listen(` under every crate's `src/` finds the
  listener's crate."
- `71-the-binary-wires-four-in-memory-ports-beside-the-two-stores.md`: the clause "the binary opens no listener".
- Three later places keep that clause. `217-the-repository-holds-a-listener.md`: "The binary holds no word that starts
  the entry, so the sentence of `71-the-binary-wires-four-in-memory-ports-beside-the-two-stores.md` that the binary
  opens no listener stands until the change that gives the binary the word `serve`."
  `220-the-sentences-of-decision-71-that-the-command-load-ends.md`, twice: "whose clause "the binary opens no
  listener" still holds" and "and the binary opens no listener".

Narrowed: the workspace's sources hold two bind calls, the listener crate's and the link's. The binary opens the link's
listener for the word `link` alone, on `127.0.0.1` alone, at a port the system chooses, under the test variable alone.
