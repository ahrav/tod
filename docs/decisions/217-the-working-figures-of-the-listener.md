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
- The workers' pause, `PAUSE`: 100 ms. It is the receive timeout of the listening socket, so an idle accept
  ends after it with no connection and the worker reads the stop flag: an idle worker wakes at most 10 times a
  second, the eight at most 80 times. It is also the worker's wait after an accept that fails for another cause,
  so a lasting failure such as a full descriptor table leaves the eight workers idle between tries.

Each deadline is total: before each read, each write and each flush the listener reads its clock and, where the
deadline has passed, ends the connection; otherwise it bounds the one call by the time left. No read or write
extends a deadline. The kernel rounds the last call's socket timeout up to its timer's granularity, so a silent
peer holds a worker slightly past the deadline. The clock is a parameter of `Listener::connection`, so a case
injects it; `Bound::serve` gives the workers the system's monotonic clock, and `Bound::serve_on` a clock of its
caller. The listener joins the TLS library's queued records into one buffer and hands it to the socket in one
write, so the records of one flight leave in one call; the standard library's socket write on Linux sends with
`MSG_NOSIGNAL`, so a peer that has gone reads as an error and raises no `SIGPIPE`. The joined buffer holds the
records that the library queued at once, at most one part of the answer and its framing. A head that completes
at or past the head's deadline closes with no HTTP byte.

The stop. A dropped `Serving` sets one stop flag and joins the eight workers. An idle worker leaves when its
accept ends at the receive timeout, inside one `PAUSE`, the kernel's timer tick and the scheduler's delay, and a
worker in service leaves when its connection ends under its own deadlines; the listening socket then closes, so
the port is free when the drop returns. The stop makes no connection. Of the two forms that end an idle accept
by the standard library alone, the receive timeout stands. `Listener::bind` sets it through the library's safe
conversions between the listener, its owned descriptor and a stream, and on Linux `accept` then answers
`WouldBlock` at the timeout; the stop's two cases hold this in a child whose descriptor table is full, with each
idle worker seen in `accept` before the stop. Under it a connection that arrives is accepted at once, and a
worker that goes from one connection to the next makes no added wakeup. The other form, a nonblocking listener
whose workers sleep `PAUSE` between tries, makes the same idle wakeups for each worker, and a worker
that finds no connection behind the one it served sleeps one `PAUSE`, so a connection that arrives meanwhile
waits up to one `PAUSE` for its accept. An accepted socket inherits the receive timeout on Linux; the listener
sets a connection's timeouts before each read, write and flush, so the inherited value bounds no call. The start
and the stop are one mechanism: the flag stands behind a lock that the start holds while it spawns, so each
worker waits there before its first accept, and where the system refuses a worker the start sets the flag and
joins the started workers, which leave before any accept.

The limits that stand. Issue #209 states the first two in D7, its sender's rule states the reset of a refused
body, and the catalog's LS-6 states the handler's panic; this change records the others from its build and its
reviews:

- Peers that send nothing hold the eight workers for one head deadline each, 10 s, and while they do a verified
  peer's connection waits.
- A peer past the eight waits in the system's backlog, whose length is the standard library's and the host's and
  no figure of this file.
- A handler that panics ends its connection with no HTTP byte, and its worker goes on to its next accept; the
  case of that leg needs an admitted request and lands with the wired gate. The default panic hook writes the
  panic's location and message to standard error, so a handler's panic message must hold no request text.
- The standard library asks the system for a backlog of 128 on this toolchain, a reading of the library and no
  working figure, so at this head a peer at the tail of a backlog of silent peers waits about 16 head deadlines,
  near 160 s, where the host's queue takes the 128.
- The handler's own work holds no deadline: the body's reads and the answer's write do. An admitted connection
  holds its worker for up to 40 s and the handler's time, and a handler that returns past 40 s has its answer
  dropped after its effect committed, so its caller reads an unknown outcome.
- The listener holds the answer's bytes whole, and hands them to the TLS library in parts that its default
  buffer of 64 KiB takes, each written before the next: the answer and at most one buffer for each worker.
  `Answer::bytes` copies the handler's body behind the head, so the body stands twice in memory from that copy
  until the handler's answer drops, before the write starts. The handler alone bounds an answer's size.
- A refusal closes the connection without consuming any body bytes from the TLS plaintext stream. TLS decrypts
  whole records; when a record also holds body bytes, the head reader leaves those bytes in the TLS buffer.
  Where a peer sent body bytes that the kernel still holds, the close
  reads as a reset, and such a peer can miss the refusal; the deployment's probes carry
  no body. A refused POST with a large body, from the front once the gate is wired, can meet the same reset.
- A dropped `Serving` joins its eight workers, so its drop waits for each connection in service: up to the
  answer's deadline at this head, 40 s from the worker's accept, since a refusal's write runs under that
  deadline, and up to that deadline and the handler's time once a gate admits. A worker that finishes a
  connection reads the stop flag before it accepts again, and a connection that a worker accepts after the flag
  is set closes with no byte read.
- The stop rests on an `accept` that ends at the socket's receive timeout, which Linux gives. On a system
  whose `accept` ignores that timeout an idle worker stays in `accept` and the drop waits for it; the stop's
  cases run on Linux on aarch64 and x86-64.
- The workers keep no count of a failed accept or of a connection that closes before its head parses; the
  gate's two counts move only for a parsed request, so a listener whose workers silent peers hold and an idle
  listener read the same counts.
