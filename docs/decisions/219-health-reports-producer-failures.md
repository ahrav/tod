# Health reports producer failures
Area: Service

The service holds one flag for the intake route of its own process, `append_failed`. A listener worker stores
it behind each `append` on the producer handle: set where the append returned an error, clear where it
succeeded. The worker holds a lock of the service from its `append` through that store, so the stores follow
the order in which the appends end, and it releases the lock ahead of the wake and of its answer.

`Board::new` builds the first health document ahead of the listener's workers and reads no flag. `Board::post`
builds each later document: it collects the figures of its pass and then reads the flag once, and where the
flag is set the source's `state` in that document reads `unreadable`. A failure that a worker stores behind
that read shows in the document of the next post, and the document being built keeps the state its figures
gave. The worker signals the loop's wake behind its store, and the loop posts behind each step. The flag clears
with the next append that succeeds, in the order of the lock, and a new process starts with it clear.

The flag is an observation of this process's intake route alone. `tod status` and the health file do not read
it: the operator's `status` command prints the kernel's verdict, so it can print `quiet` for a source whose
`state` the document reads as `unreadable`. The document gains no member, and its `status`, its `reason` and
the source's `accepted` keep their meanings.

The reason: a spool can refuse appends while its reads succeed, as a source at its last position does. The
intake then answers 503 while `Kernel::intake_health` reads `quiet`, and the flag shows that state to a reader
of `GET /v1/health` with no store read by the handler.

## The sink that the reports read

The set-up opens the sink for reading, with the flags that make an open of a named pipe return at once and
refuse a link as the last component, and admits the opened file where it is regular, has one link and is
private to the run's user. It opens the file destination through that descriptor's entry under `/proc/self/fd`
and records the device, the inode and the owner of the opened file as `Opened::sink_identity`, which
`Sink::new` takes. `GET /v1/reports` looks the sink's path up at each request, as before, and reads the file
where the path and the descriptor it opens both name that recorded file. On a target whose flag values the
package does not know, a start that reaches the sink's open ends ahead of the listener with `unhealthy` and the
reason `sink`, and so does a start that cannot open the pinned descriptor again through `/proc/self/fd`.

## The texts this narrows

Each quoted text keeps its bytes where it stands.

- `219-the-health-document-is-built-by-the-loop-from-its-last-pass.md`: "`state` is the verdict of
  `Kernel::intake_health` at its own readings of the store's clock, each taken after the reading that gives
  `at_ms`, so a source can read `stale` in a document whose `at_ms` lies on the fresh side of the stale bound."
  From this change that holds for a document whose post read the flag clear. Where the post read the flag set,
  `state` reads `unreadable` whatever the verdict, and every figure keeps the value its read gave.
- `219-the-four-endpoints-what-each-answer-promises-and-the-sender.md`: "A sink that does not read so, a target
  whose flag values the package does not know, or a sink whose bytes or answer cannot be reserved answers 503
  with 0 bytes." From this change a start on a target whose flag values the package does not know ends ahead of
  the listener, with the reason `sink` where it reaches the sink's open, so no request reaches the handler
  there. The sentence holds for a sink that does not read so and for a sink whose bytes or answer cannot be
  reserved.
