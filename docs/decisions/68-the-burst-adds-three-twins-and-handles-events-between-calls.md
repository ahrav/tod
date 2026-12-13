# The burst adds three twins and handles events between calls
Area: Invariant tests

The probe of this ticket planted defects in the kernel, the spool and the stores, one at a time, and ran the
hand-over cases against each. Four defects inside the burst's records passed all 66 seeds: a lookup of a
delivery's stored event that ignores handled events, a lookup by key without the source, a later delivery
of a key that gives the payload, and a health answer with a position left at the start. Two more turned one
seed of 66 red: a read of repeats alone whose commit is left unacknowledged, and one that is acknowledged
with no commit.

The burst therefore adds three deliveries. Each is a twin: a bundle with the key of a first-source bundle of
the first call and other bytes. One stands inside its original's read, behind every delivery of its key
there. One is appended alone in the last wave, so one read holds a repeat and nothing else. One is appended
under the second source, where the same key names a delivery of its own and gets an event of its own. The
first two count as duplicates beside the 4 to 12 drawn repeats, which keep their originals' bytes as a
producer's retry does. The twins take their draws from a stream of their own, so the drawn plan of every
seed is as it was.

The case marks events handled at three points. After the first two calls it handles every stored event, so
each later repeat and both later twins meet a handled event. After the calls on the second wave it handles
every pending event but one of each source, so a probe reads `Busy` with a count of one on every seed. That
point stands ahead of the last wave because every snapshot behind the largest arrival decodes its 65,280
subjects: with the point at the end the binary took 3.73 s at seed 0 in a debug build, and 2.94 s to 2.96 s
with it here. At the end the case handles the rest, for `Quiet`. Each probe compares the answer's position
and failure with the stored cursor, and each call's returned ids must name the events of its new deliveries
in order.
