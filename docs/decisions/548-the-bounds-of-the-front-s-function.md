# The bounds of the front's function
Area: Listener and gate

Each bound of the crate `tod-front` stands below with its ground, and a working figure with what replaces it. The two
bounds on an answer hold for the host's answers and for those of the platform's two programs on loopback, the runtime
interface and the parameter reader, since the same two functions read all three: `opened` the head and `whole` the body.
Of the reply to an answer's post the function reads the head alone.

- **An answer's head, `HEAD_BYTES`: 16 KiB, its closing empty line included, and `HEADERS`: 64 header lines.** An answer
  whose head is not complete within that many bytes is refused ahead of any further read. `opened` gives each read of the
  head the room that is left under the bound, so a head never fills more. The ground is the listener's own two bounds
  on a request's head, `HEAD_BYTES` and `HEADERS` of `crates/tod-listener-https/src/http.rs`.
- **An answer's body, `ANSWER_BYTES`: 4 MiB.** An answer whose stated length is above it is refused ahead of any
  further read. An answer that states no length is refused once one byte more has arrived. This is the measured
  source's figure and a working figure: the first measured answer of a deployment above 1 MiB replaces it. It bounds the
  body as the host sends it. The JSON document that carries the body back is longer by its escapes, and no bound of the
  function holds it. The platform takes a document of at most 6 MB, counted with its escapes, and that is the ceiling for
  this figure and for each one that replaces it. A quote, a backslash or a line end doubles in the document and another
  control byte takes six, so a body within 4 MiB can pass that ceiling too. The function posts such a document as it is,
  and its caller can then read the gateway's own answer in place of a 502 of the function.
- **The roots, `ROOTS`: one certificate in the value that `TOD_FRONT_ROOT` names, or two while a root is replaced.** A
  value of none, and one of three or more, reads the fault of that variable, and so does one certificate written twice.
  The function trusts each root of the value for the host's name, so each further root is a further party that can stand
  in for the host. A replacement needs the old root and the new one at once and no third, in the order that
  `548-the-repository-builds-the-front-s-function.md` gives. The three PEM texts have no bound of their own, where the
  listener holds a chain or an anchor to 16 KiB: they arrive in an answer of the parameter reader, so `ANSWER_BYTES`
  bounds each.
- **The connect, `CONNECT`: 5 seconds,** the measured source's figure and a working figure. It stands well under the
  gateway's 29 seconds, so that a caller of a host that takes no connection reads the 502 early. The first deployment's
  readings of the connect replace it. It bounds one attempt at the first address that `TOD_FRONT_HOST` gives. The value
  is meant as a literal address with its port. A name there puts the system's lookup ahead of the connect, and that
  lookup has no limit of the function's own.
- **Each read and each write toward the parameter reader at `localhost:2773`, `READER`: 5 seconds,** a working figure
  that the first deployment's readings of that reader replace. The port is the reader's default, and the function takes
  the loopback addresses of the name alone. The three values are read one after another, so three reads that each wait
  once and nearly as long as that stay near 15 seconds, under the gateway's 29. The limit starts again at each read, so a
  reader that sends a few bytes within each 5 seconds takes longer. A value that does not arrive leaves no client, and
  the next event reads the values again. The connect to the reader, on loopback, has no limit of its own.
- **Each read and each write toward the host and of an answer's post, `WAIT`: 28 seconds,** one second under the
  gateway's own limit of 29 seconds, so that a caller whose host falls silent as the event arrives reads this function's
  502. It bounds one wait and not their sum, and such a 502 leaves open whether the host ran the request, as
  `548-the-repository-builds-the-front-s-function.md` states. The reads of the three values, which come at each event
  until they make a client, the lookup of a name and the connect all come ahead of it. Where those took more than a
  second, where the host stalls after its first bytes of the handshake, or where it sends a byte within each 28 seconds,
  the gateway's limit can come first, and the caller then reads the gateway's own answer. A change of the gateway's limit
  replaces it. The poll for the next event has no limit, since it lasts for as long as no event comes.

What a passed limit does. A socket reports a passed `READER` or `WAIT` as `WouldBlock`, which the TLS library's stream can
take as a wait and not as a failure, so that one stall would cost several waits. `Limited` stands between the two: after
the first such report it gives each later read and write the fault `a read or a write passed its limit of <n> seconds`
and calls the socket no more. A handshake that stalls therefore ends behind one wait. An upload that stalls can take two,
since the system can report the bytes that it took within the first one as a success.

What ends an event. No figure of the function bounds an event's whole time, so a copy can work on after the gateway has
answered its caller. The platform's time limit on an invocation ends it. The deployment sets that limit, and the function
neither reads nor checks it. Where it passes ahead of the function's own answer, the caller reads the gateway's answer and
the log holds no line of the function.

How an answer's end is found. An answer is taken where its status is 200 or above, it names no transfer encoding, and it
states one length in digits or none. Every other framing is refused ahead of any further read, as the listener refuses
it of a request. An answer that states no length ends with its connection, and only toward the host does TLS tell that
end from a cut. Bytes past a stated length are a fault where they arrived with the head. The function reads no byte past
that length otherwise, so a later surplus is neither seen nor handed on. The poll for an event and the read of a value go
as HTTP/1.0, which asks the platform's two programs for an answer without a transfer encoding. One that names an encoding
all the same is refused.

An event over the bound. The 4 MiB are the measured source's, and what follows from them is new: that source ended the
process here. An event of the runtime interface is read as an answer is, so one whose body is above `ANSWER_BYTES` is
refused. Its id stands in the head, which is read first, so its caller reads the 502, the log reads one line and the
function goes on to the next event. The platform admits an event of up to 6 MB, so an admitted caller can send such an
event, and so can a party that may call the function directly. The host takes at most 1 MiB for an intake
(`218-the-declared-length-and-a-request-with-no-content-length.md`).

Two answers of the host grow with what it stores. `GET /v1/reports` gives every complete line of the sink
(`219-the-four-endpoints-what-each-answer-promises-and-the-sender.md`), and nothing bounds the sink. Once that body is
above `ANSWER_BYTES`, each call through the front reads 502 and the log `the answer states <n> bytes`. The reports stay
in the sink on the host. A larger `ANSWER_BYTES` delays that, up to the platform's 6 MB on the document, and does not end
it: the cursor and the size bound that issue #209 leaves to later work do. The operator command `status` lists one line
for each task at the restart bound, so its answer can pass the bound too, until enough of those tasks leave the list. The
host has run the command by then. A deployment reads the 1 MiB of the figure above on the length of these two bodies.
