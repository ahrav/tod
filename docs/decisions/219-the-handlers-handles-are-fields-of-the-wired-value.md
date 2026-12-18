# The handlers' handles are fields of the wired value
Area: Service

Each adapter handle that a handler uses is a field of the wired value or one of the loop's own, and no handler
makes a handle of its own, so R12's closed set stays what the shadow case holds. The wired value gains one field,
`producer`: a second handle of the spool under `var/tod/data/spool`, which the intake's handler appends through
and which the listener's eight workers share, since calls on one handle run one at a time. The operator's runner
runs on the loop's own record store and blob store handles, so the wired value gains no store handle. The shadow
case's pattern, with no rest pattern, names `producer`, and every descriptor that the handle opens stands under
`var/tod`.

The start opens the producer handle after `data` opens and ahead of the registration's check, in the place of the
shared lock that it took and released on the spool's directory, and a handle that does not open ends the start
`unhealthy` with the reason `spool`, as that lock's refusal did.

The loop's fault check, `Faults::any`, reads `IntakeSpool::is_dead` of the producer handle beside the reader
handle's, behind each step and behind each wait, and a dead producer handle ends the host with `unhealthy` and
the reason `stores` and status 1, as a dead reader handle does. The read takes the handle's lock, so on the
shared handle it waits behind an append in flight on a listener's worker, for at most that append's busy timeout
and commit; a case of the spool's unit tests holds that wait with no clock, ordered by a commit hook and by the
reading thread's state.

The handlers' stop point between the append's return and the answer, `Stop::Appended`, enters as the entry's
other stop points do, through the host's stop callback.

## The texts this ends

Each quoted text keeps its bytes where it stands.

- `306-a-dead-spool-handle-ends-the-host-as-a-store-s-fault-does.md`: "Until ticket 219 gives that handle to the
  loop's read, a dead producer handle leaves the intake at 503 and the file keeping the state that the start
  wrote, `healthy` once the gate is wired, until a restart." From this change a dead producer handle ends the
  host as a dead reader handle does.
- `216-shadow-start-checks-producer-access-and-publish-grants.md`: "The service checks once at startup and
  reports `unhealthy/spool` if it cannot obtain that lock." From this change the start opens the producer
  handle itself and reports `unhealthy/spool` where that open fails.
- `216-the-limits-of-the-service-and-its-loop.md` repeats issue #209's limit "a failed producer handle leaves
  the intake at 503 and the file `healthy` until a restart". It ends for the producer handle as for the reader
  handle.
