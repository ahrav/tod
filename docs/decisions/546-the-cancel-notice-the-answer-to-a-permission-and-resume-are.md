# The cancel notice, the answer to a permission and resume are stated and not built
Area: Sessions

The build plan's B-PR7 row, quoted in section 1.1 of #533's companion (`docs/properties/triage-agent-deployment.md`
at `6619c4b3`), reads: "The link and the peer for a placed program: the body's shaping, the stream from a whole answer,
the cancel notice, the peer's answer to a permission, resume, what a session with no result leaves, the measurement of
consecutive bodies". #546 builds the shaping, the stream, the diagnostic line and the measurement.

#509, Out of Scope: "The sandbox adapter with the controls of W8; the link and the peer for a placed program (the body's
shaping, the stream, the cancel notice, the peer's answer to a permission, resume); the service's wiring; the deployment
ticket: the deployment's increment." Its companion (`docs/properties/wrapped-program-child-path.md` at `6e92a8f0`),
section 2.14, assigns: "The body's shaping, the maker of an event stream from a whole answer, the cancel notice, the
peer's answer to a permission, resume." The last three wait under #533, Out of Scope: "Stated and not built for a
placed program (section 2.20): the protocol's cancel notice, the peer's answer to a permission request, resume, an
update read by its kind, a stream passed through piece by piece, and an error document for a host refusal." The rows
below keep section 2.20's conditions for reopening the three parts (OQ5, OQ11 and OQ-B8).

| Part | What holds until then | What brings it back |
|---|---|---|
| The protocol's cancel notice, with a bounded wait | The peer ends a session by ending its child, and the link then ends the program. Each provider call is the host's, settled or charged whatever the program does | a ruled place for a program's session store that outlives a unit, or a deployment that reads a process, a file or a call left behind an ended session |
| The peer's answer to a permission request | The link rejects each request from its options, as `512-the-front-speaks-the-agent-client-protocol-in-shapes-of-the.md` states, and the peer sees none | a session of the placed program on a deployment that cannot finish under rejection. The answer is then built as a unit of its own with its cases |
| Resume of a program's session | Every session is fresh and finishes its task from the record and the prompt. The front sends `session/new` whatever a program advertises | a ruled place for a session store |

**What is unproven.** Whether a session of the placed program finishes when each permission is rejected: no run has
answered a prompt with a tool call. The deployment's ticket reads it on a host.

**Why none is built now.** No criterion of the increment observes one of the three, and each would need a frame kind or
a store that nothing else uses. Session updates stay dropped, so of the protocol's four things that the plan names the
path exercises two: updates and permission requests.
