# The service's entry takes the listener's key and settles on the gate while unwired
Area: Service

This entry ends ten sentences of three files of the area, each on the point it names; every other line of those
files stands.

`216-the-service-s-entry-is-library-code-of-the-package-tod.md` reads "Its entry and its wiring,
`tod::serve::entry`, `tod::serve::Host` and `tod::serve::wire`, stand behind the feature `host-os` beside them".
From this change `tod::serve::entry`, `tod::serve::Tls`, `tod::serve::wire::Wired` and `tod::serve::wire::wire`
stand behind both `host-os` and the new default feature `listener-https`. `tod::serve::Host`,
`tod::serve::wire::Fixed` and `tod::serve::wire::service_ports` stand behind `host-os` alone, and the command
`load` builds its ports from the last two in a build that holds the binary's required features alone.

The same file reads "The one entry, `tod::serve::entry`, takes the words behind `serve`, the root and the host's
values" and answers "1 for a start that ends `unhealthy` or a write of the health file that fails; otherwise the
status of the loop". From this change the entry also takes the listener's key and its certificate chain as PEM
text, `tod::serve::Tls`, from its caller. A key that the TLS library refuses and a bind that fails end the start
`unhealthy` with the reason `listener` at status 1. A start whose gate holds no trust anchor settles the file as
`unhealthy` with the reason `gate`, binds `127.0.0.1`, refuses every request, and stays up with its loop
stepping, so it answers the status of the loop as a `healthy` start does; every other start that ends `unhealthy`
answers 1.

The same file reads "Behind the write of `healthy` the entry hands the one start line, `tod serve: started`, to a
thread of its own". From this change the thread takes the line behind the settled write and the start of the
listener's workers, and the line reads `tod serve: started on <address>:<port>`, the listener's bound address.
If the system refuses the announcement thread, the entry records `unhealthy` with reason `listener`, joins
the workers, and returns status 1 without entering the service loop.

`216-a-clean-service-exit-confirms-the-start-line.md` reads "The service starts the output thread before publishing
`healthy`", "A thread creation error therefore cannot leave a healthy service with no writer" and "Only a successful
health-file write releases the output thread". From this change the entry spawns that thread behind the settled write
and the start of the listener's workers, and a refused thread ends the start `unhealthy` with the reason `listener` at
status 1 before the loop runs, so the loop runs only beside a writer thread that the system started. A wired start
publishes `healthy` ahead of the spawn, and a refused spawn then replaces it with `unhealthy` and `listener`; no head
builds a wired gate before PR4. The file's exit rule holds for every start that reaches the loop, the `gate` start
among them: when the loop returns 0, the entry waits up to 100 milliseconds for the writer's flush receipt and
returns 1 if the receipt is absent.

`216-the-limits-of-the-service-and-its-loop.md` reads "a failed spool handle after the start leaves the file
`healthy` until a restart", "so the file stays `healthy` while nothing commits" and "the loop commits nothing and
the file stays `healthy` until the read answers again or the process restarts". At this change's head the start
settles on `unhealthy` with the reason `gate`, so in the three limits the file keeps that settled state; the wired
gate's change returns the settled state to `healthy`, and the three sentences read as written again from it.
