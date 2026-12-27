# The unit's network namespace authenticates the caller of the link's listener
Area: Sessions

**The ruling.** The decision panel ruled on 27 December 2026, at its second asking, on the unit as built at
`03ff1e1e3c7a`: the form is admitted, two of three seats. In a live launch the network namespace of the session's unit
is the caller's authentication of the link's listener, with the four open points and the limits that this file states.

- *The vote that held.* One seat held, at both askings. It asked that a live start wait until the listener verifies a
  client certificate of the session's own by mutual TLS, with the key in a signer on the host. That change is not
  built. A signer on the host cannot tell the launched program from another process of the service user in the unit,
  so the change names no caller that the namespace admits and the certificate refuses. A credential that the link
  makes is a secret of Tod's own under the policy's sentence quoted below.
- *What brings the hold back.* A reading on a host in which a caller outside the unit reaches the listener, or a
  mechanism of the platform that gives one process of a unit a credential that no other process of the unit's user can
  read.
- *What binds from here.* A commit of this pull request after `bf73eeae` that changes a production line returns to the
  decision panel. No session of a real program runs on a deployment before that deployment's host-run lines of #533
  are read, the anonymous client's line DH-3 among them.
- *Between the panel's reading and this record.* The branch took the default branch in `99cfffbf`, and one production
  statement followed it in `f87ca18a`: a refused start of a session's unit passes `Cause::Unit` to the landed `close`,
  which changes no part of the form the panel read. A reader that built no line of that merge read its joined lines at
  `bf73eeae` and planted nine wrong builds, each of which turned a case red; it found that no turn runs ahead of the
  compare of the names and that the port word and the limit word both reach the link's one bind.
  Behind this record the branch took the default branch again (`fb6339e4`) and issue 522's branch (`8c135d86`), the second by hand at four places of the peer's
  module, with no production statement that neither parent held. One conduct differs from this record's head: the loop's own close ends a session refused at its
  names and waits for the child, as before, and the course then hears one failed turn with no document. The plain and the triage course both exit on it, so the
  run ends as before: no result, `Cause::Unit`, the line of the word `unit`, no step. A later course finds such a session among its failed turns, where the event
  does not tell it from a cut link; the cause stands in the run's ending alone. The decision panel read the joined head on 27 December 2026 and admitted it, two of
  two seats. A reader that built none of the join planted ten wrong builds there; two passed every standing case, and `0682d5fe` adds the case that turns both red.
  Behind the join with issue 522's branch the branch took issue 523's branch (`1736f40c`), by hand at one place of the peer's module. `Shell::start` builds the session with its course's
  cap of calls, in the words of issue 523, and then makes this ticket's choice between `AwaitNames` and `Serving`. The merge holds one production line that neither parent held. A session
  in a unit runs under its course's cap. The exchange of the names sends the host nothing and counts against no cap. `Session::call` alone tests and lowers the cap, so no session reaches
  it ahead of the compare of its names, and a session refused at its names is still one failed turn. At this head the shipped path runs the plain course, whose cap is none, and test code
  alone makes the triage course, so no shipped run joins a unit with a cap yet. A first `Busy` repeat takes a second call off the cap, in a unit as outside one. A reader that built none
  of this join planted seven wrong joins there. Three passed every standing case of the targets it ran, each on the way of a session that opens with its names under a cap, and `d5adc8f6`
  adds the case that all three turn red. The decision panel read this join at `86bc67d7` on 27 December 2026 and admitted it, two of two seats: a session in a unit runs under its
  course's cap of calls, and the exchange of its names counts against no cap. The admission stands for as long as `crates/tod/src/peer/mod.rs` keeps the bytes it has at that head, and
  a later commit that changes a production line by hand returns to the panel. The panel built nothing and ran nothing: the planted joins and the runs at that head are the work of the
  steps of this pull request, and the gate at the landing runs the cases again.

**The question.** #509 left it open as OQ-C5: "whether the namespace is the caller's authentication in the policy's
sense is a decision of its own, recorded before any code path starts a session outside a test". The project's security
policy says "Every endpoint of Tod authenticates its caller.", and the link's listener reads no credential.

**The decision.** In a live launch the network namespace of the session's unit is the caller's authentication of the
link's listener, in the sense of the policy's rules `anonymous-refused` and `gate-fail-closed`.

- *What it verifies.* The listener binds `127.0.0.1` inside the unit's own network namespace. A connection to a loopback
  address stays in the namespace of its socket, so the caller's socket was made in that namespace. The unit's processes
  are the wrapper, the link, the program and what the program starts: the callers the listener is for.
- *Whose mechanism it is.* The kernel's, asked of the manager by `PrivateNetwork=yes` with `PrivateUsers=yes`. The policy
  asks for "the platform's mechanisms", and Tod mints no secret here. A secret handed to the program would name the same
  processes, since each of them can read it.
- *What fails closed.* The manager's word is not enough: it can accept a property that has no effect. So a live link
  binds nothing until the peer has read the link's four namespace names, compared each with its own and answered. An
  equal name, a name out of its form on either side, a failed read or a unit that did not start ends the link with no
  listener bound. Any other first frame ends the link with no step. A call or an end as the first frame is what a link
  under the test variable writes, and that link's listener and program already stood. The peer stands outside the unit,
  and a live link's program starts behind the compare, so no byte of the program reaches it.

**Where the two rules ask for more than a namespace gives.** The panel rules with these four points open.

- `gate-fail-closed` says "A gate verifies a credential." No credential is verified here. What is verified is the place
  a caller's socket was made in, by the kernel.
- `anonymous-refused` says that "an anonymous client fetches it and gets the gate's own denial". A client outside the
  unit gets no answer of this listener: its connection goes to its own loopback, where this listener does not stand.
  DH-3 of #533 reads that on a host.
- The check rests on a wrapper that runs the words it is handed. The unit clears the environment again directly ahead of
  the link's image, so a variable that such a wrapper sets does not reach the link, and the peer refuses a wrapper word
  that holds the test variable's name. A wrapper that does not run those words could itself start the link with that
  variable set, which would switch the check off inside the unit. The peer cannot judge what a wrapper program does, so
  such a wrapper is as trusted as the rest of the deployment's configuration.
- The link trusts the process that holds its input. A direct start of `tod link` whose parent writes an empty answer runs
  with no unit and no caller check on its listener. `tod peer` is the one caller in the package that writes that answer,
  and it writes it behind the compare alone.

**What it does not verify.** The compare shows that the link's network namespace is not the peer's. It does not show
that no third process stands in it. A process with authority over the user's processes can enter a namespace, and it can
also read and signal the link and the peer themselves. A program inside can hand a socket of its own to a process
outside over a socket file that it can reach, or pass bytes on for it; that lends the program's own access and no
other. The compare rests on the service's process standing in the four namespaces of the user's manager, which only a
host shows (DH-6 of #533).

**Under the test variable** nothing changes. No unit stands, the listener has no caller check, and the test bypass of
`512-the-link-s-listener-has-one-path-three-statuses-and-no-calle.md` is its one ground. No production path sets the
variable.

**The sentences this decision narrows.** Each published text and each file keeps its bytes.

- #509, KTD14: "The listener has no caller check of its own and stands under the test bypass (KTD13); the check that is
  owed is the session unit's network namespace." In a live launch the check stands.
- `512-the-link-s-listener-has-one-path-three-statuses-and-no-calle.md`, its title: "The link's listener has one path,
  three statuses and no caller check", and its heading "**No caller check, under the test bypass alone.**" In a live
  launch the unit's network namespace is that check, and the listener stands outside the bypass.
- The same file: "By the third the listener stands only where `TOD_SESSION_TEST_NO_UNIT` holds `1`." It also stands in a
  unit whose four names the peer admitted.
- The same file: "The check that is owed is the network namespace of the session's sandbox unit, a mechanism of the
  platform as the last asks, which a later increment builds." It is built here.

**What was weighed.** A token in the program's words or pairs would stand on a command line or in a file, which the
policy keeps secrets out of, and it would admit no fewer processes. A listener on a socket file needs a program that
takes one, and the placed program takes an address. A check of the peer's credentials on a TCP socket does not exist.

The policy says:
"Tod's code mints no secret of its own and implements no authentication protocol of its own: it uses the platform's mechanisms and open-source libraries that implement them."
A credential handed to the program refuses no caller that the namespace admits, since each process that can send a
request as the program can also read a value that the program holds.
