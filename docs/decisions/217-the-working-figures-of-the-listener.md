# The working figures of the listener
Area: Listener and gate

Each figure below is a working figure (OQ18 of issue #209), which the first deployment's readings replace by a
later decision file.

- The workers, `WORKERS`: 8 threads that each accept on the one listening socket, so at most 8 connections are in
  service at once.
- The head's bounds, `http::HEAD_BYTES` and `http::HEADERS`: 16 KiB, the closing empty line included, and 64
  header lines. The reader takes at most 16 KiB from a stream whose head never ends, and a head over either
  bound, or one that does not parse, closes the connection with no HTTP byte.
- The deadline of the handshake and the head, `HEAD`: 10 s from the worker's accept.
- The deadline of the body, `BODY`: 30 s from the worker's accept.
- The deadline of the answer's write, `ANSWER`: 40 s from the worker's accept, 10 s past the body's deadline.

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
  case of that leg needs an admitted request and lands with the wired gate.
