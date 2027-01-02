# No adapter crate of the failure bundle port is built
Area: Triage

Ticket 550. The build plan of the triage agent names a crate that implements the core's port for failure bundles over the
stored events: it would read an envelope by its delivery key. The configured service is built with no such crate.

**The reason.** No caller reads a bundle through the port's trait. The door types a body by `triage::route::route`, which
calls `triage::envelope::decode` on the bytes it was sent. The launch's ticket decodes the stored payload of the event
row that its task holds, by the same function. A crate with no caller would add a dependency edge, a conformance target
and a second reader of the envelope.

**What this leaves as it was.** The port, its in-memory adapter and its conformance suite stay in the core. No sentence
of a landed entry says that the service holds an adapter of that port, so none ends here.

**What brings the crate back:** a second road by which bundles reach the service, or a caller that reads a bundle through
the trait.
