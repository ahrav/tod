# The burst adds three twins and handles events between calls
Area: Invariant tests

The probe of this ticket planted defects in the kernel, the spool and the stores, one at a time, and ran the
hand-over cases against each. Four defects inside the burst's records passed all 66 seeds: a lookup of a
delivery's stored event that ignores handled events, a lookup by key without the source, a later delivery
of a key that gives the payload, and a health answer with a position left at the start. Two more turned one
seed of 66 red: a read of repeats alone whose commit is left unacknowledged, and one that is acknowledged
with no commit.

The burst therefore adds three twins. A twin is a bundle with the key of a first-source bundle of the first
call and other bytes. One stands inside its original's read, behind every delivery of its key there. One
opens the last wave of the first source. One opens the second source's second wave, where the same key names
a delivery of its own and gets an event of its own.

Two retries with their originals' bytes stand beside the twins. Three further defects were red at a part of
the 66 seeds, and two of them were green at seed 0, the seed a plain run takes: a lookup left out for the
first or for the last delivery of a read, and a repeat inside one read found only where it follows its
original directly. The last wave of the first source therefore ends with a retry of a bundle that a later
call stored, so one read holds two repeats of two keys and nothing else, and its first and its last delivery
each meet a stored event. The third twin comes a second time two places behind itself, so one read holds a
new key, another delivery and then that key's repeat. The first two twins and the two retries count as
duplicates beside the 4 to 12 drawn repeats, which keep their originals' bytes as a producer's retry does.
The added deliveries take their draws from a stream of their own, so the drawn plan of every seed is as it
was.

The case marks events handled at three points. After the first two calls it handles every stored event, so
each later repeat and both later twins meet a handled event. After the calls on the second wave it handles
every pending event but one of each source, so a probe reads `Busy` with a count of one on every seed. That
point stands ahead of the last wave because every snapshot behind the largest arrival decodes its 65,280
subjects: with the point at the end the binary took 3.73 s at seed 0 in a debug build, and 2.94 s to 2.96 s
with it here. At the end the case handles the rest, for `Quiet`. Each probe compares the answer's position
and failure with the stored cursor, and each call's returned ids must name the events of its new deliveries
in order.
