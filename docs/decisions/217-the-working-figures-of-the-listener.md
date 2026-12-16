# The working figures of the listener
Area: Listener and gate

Each figure below is a working figure (OQ18 of issue #209), which the first deployment's readings replace by a
later decision file.

- The workers, `WORKERS`: 8 threads that each accept on the one listening socket, so at most 8 connections are in
  service at once.
- The head's bounds, `HEAD_BYTES` and `HEADERS`: 16 KiB, the closing empty line included, and 64
  header lines. The reader takes at most 16 KiB from a stream whose head never ends, and a head over either
  bound, or one that does not parse, closes the connection with no HTTP byte.
- The deadline of the handshake and the head, `HEAD`: 10 s from the worker's accept.
- The deadline of the body, `BODY`: 30 s from the worker's accept.
- The deadline of the answer's write, `ANSWER`: 40 s from the worker's accept, 10 s past the body's deadline.
- The pause after an accept that fails, `PAUSE`: 100 ms, so a lasting failure such as a full descriptor table
  leaves the eight workers idle between tries.
- The wake of a dropped `Serving`: one connection a worker, each under a connect timeout of 1 s.

Each deadline is total: before each read and each write the listener reads its clock and, where the deadline has
passed, ends the connection; otherwise it bounds the one call by the time left. No read or write extends a
deadline. The clock is a parameter of `Listener::connection`, so a case injects it; the workers pass the system's
monotonic clock.

The limits that stand, each stated by issue #209:

- Peers that send nothing hold the eight workers for one head deadline each, 10 s, and while they do a verified
  peer's connection waits.
- A peer past the eight waits in the system's backlog, whose length is the standard library's and the host's and
  no figure of this file.
- A handler that panics ends its connection with no HTTP byte, and its worker goes on to its next accept; the
  case of that leg needs an admitted request and lands with the wired gate. The default panic hook writes the
  panic's location and message to standard error, so a handler's panic message must hold no request text.
- The standard library's backlog reads 128 on this toolchain, so at this head a peer at the tail of a backlog of
  silent peers waits about 16 head deadlines, near 160 s.
- The handler's own work holds no deadline: the body's reads and the answer's write do. An admitted connection
  holds its worker for up to 40 s and the handler's time, and a handler that returns past 40 s has its answer
  dropped after its effect committed, so its caller reads an unknown outcome.
- The listener holds the answer's bytes whole, and hands them to the TLS library in parts that its default
  buffer of 64 KiB takes, each written before the next: the answer and at most one buffer for each worker. The
  handler alone bounds an answer's size.
- A refusal closes the connection with the body's bytes unread. Where a peer sent body bytes that the kernel
  still holds, the close reads as a reset, and such a peer can miss the refusal; the deployment's probes carry
  no body. A refused POST with a large body, from the front once the gate is wired, can meet the same reset.
- A dropped `Serving` joins its workers once every wake connects, so its drop waits for each connection in
  service: up to the head deadline at this head, and up to the answer's deadline and the handler's time once a
  gate admits. Where a wake fails the drop takes up to 8 s, one connect timeout a worker, and joins none; the
  socket then stays open until each worker's next accept ends it.
