# The bounds of the front's function
Area: Listener and gate

Each bound of the crate `tod-front` stands below with its ground, and a working figure with what replaces it. The two
bounds on an answer hold for the host's answers and for those of the platform's two programs on loopback, the runtime
interface and the parameter reader, since one function, `exchange`, reads all three.

- **An answer's head, `HEAD_BYTES`: 16 KiB, its closing empty line included, and 64 header lines.** An answer whose
  head is not complete within that many bytes is refused ahead of any further read. `exchange` gives each read of the
  head the room that is left under the bound, so a head never fills more. The ground is the listener's own two bounds
  on a request's head, `HEAD_BYTES` and `HEADERS` of `crates/tod-listener-https/src/http.rs`.
- **An answer's body, `ANSWER_BYTES`: 4 MiB.** An answer whose stated length is above it is refused ahead of any
  further read. An answer that states no length is refused once one byte more has arrived. This is the measured
  source's figure and a working figure: the first measured answer of a deployment above 1 MiB replaces it.
- **The roots, `ROOTS`: one certificate in the value of `TOD_FRONT_ROOT`, or two while a root is replaced.** A value
  of none, and one of three or more, reads the fault of that value. The function trusts each root of the value for the
  host's name, so each further root is a further party that can stand in for the host. A replacement needs the old
  root and the new one at once and no third.
- **The connect, 5 seconds,** the measured source's figure and a working figure. It stands well under the gateway's
  29 seconds, so that a caller of a host that takes no connection reads the 502 early. The first deployment's
  readings of the connect replace it.
- **Each read and each write toward the host, `WAIT`: 28 seconds,** one second under the gateway's own limit of 29
  seconds, so that a caller whose host falls silent as the event arrives reads this function's 502. It bounds one wait
  and not their sum. Where the host falls silent after a connect of more than a second, where it stalls after its first
  bytes of the handshake, or where it sends a byte within each 28 seconds, the gateway's limit can come first, and the
  caller then reads the gateway's own answer. A change of the gateway's limit replaces it.

What the bounds leave as it was. An event of the runtime interface above `ANSWER_BYTES` is an answer past the bound.
`exchange` refuses it ahead of the read of its id, so no `front:` line names it: the process ends with the fault on
standard error and the platform starts another. An admitted caller can send one, and so can a party that may call the
function directly. The host takes at most 1 MiB for an intake
(`218-the-declared-length-and-a-request-with-no-content-length.md`).
