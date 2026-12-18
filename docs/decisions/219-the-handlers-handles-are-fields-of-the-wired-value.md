# The handlers' handles are fields of the wired value
Area: Service

Each adapter handle that a handler uses is a field of the wired value or one of the loop's own, and no handler
opens a handle of its own, so R12's closed set stays what the shadow case holds. The wired value gains one
field, `producer`: a second handle of the spool under `var/tod/data/spool`, which the intake's handler appends
through and which the listener's eight workers share, since calls on one handle run one at a time. The
operator's runner runs on the service's own ports, the clone that the loop's stepper takes, so the wired value
gains no store handle and the operator holds no adapter outside the shadow case's closed set. The shadow case's pattern, with no rest pattern, names `producer`, and every
descriptor that the handle opens stands under `var/tod`.

The start takes and releases a shared lock on the spool's directory after `data` opens, as
`216-shadow-start-checks-producer-access-and-publish-grants.md` states, and a refused lock ends the start
`unhealthy` with the reason `spool` at once. It then opens the producer handle ahead of the registration's
check, and a handle that does not open ends the start `unhealthy` with `spool` too. The service is the caller that
`67-positions-start-from-a-base.md` names for a stored cursor above its spool's `last`, and its start refuses
this state: the registration's check reads the source's last position on the reader handle and ends the start
`unhealthy` with the reason `spool`, ahead of the reads of the references and the listener's bind, where the
stored cursor stands above that position or the read fails.

The loop's fault check, `Faults::any`, reads `IntakeSpool::is_dead` of the producer handle beside the reader
handle's, behind each step and behind each wait, and a dead producer handle ends the host with `unhealthy` and
the reason `stores` and status 1, as a dead reader handle does. The read takes the handle's lock, so on the
shared handle it waits until it holds that lock: behind the call in flight on a listener's worker, with its busy
timeout, its commit and the checkpoints that follow the commit, and behind every call that takes the lock ahead
of it. No deadline bounds that wait, and the lock keeps no order among its waiters. A case of the spool's unit
tests holds the wait behind one call with no clock, ordered by a commit hook and by the reading thread's state.

The handlers' stop point between the append's return and the answer, `Stop::Appended`, enters as the entry's
other stop points do, through the host's stop callback. The host's `wake` and `wait` form one pair: a wait
returns `Woke::Again` behind a wake that came before it or during it, so the loop steps again after each append
that returned.

## The texts this ends

Each quoted text keeps its bytes where it stands.

- `306-a-dead-spool-handle-ends-the-host-as-a-store-s-fault-does.md`: "Until ticket 219 gives that handle to the
  loop's read, a dead producer handle leaves the intake at 503 and the file keeping the state that the start
  wrote, `healthy` once the gate is wired, until a restart." From this change a dead producer handle ends the
  host as a dead reader handle does.
- `67-append-read-and-ack.md`, for the service's intake: "so each producer thread takes a handle of its own."
  From this change the listener's eight workers share the one producer handle, and each worker's append waits
  behind the handle's lock for the calls ahead of it, beyond the busy timeout.
- `306-a-dead-spool-handle-ends-the-host-as-a-store-s-fault-does.md`, for its timing: "A handle that fails on
  another thread is found behind the loop's wait, at most one idle period of 5,000 ms later where the host's
  wait keeps the period it is asked for." From this change the idle period bounds the wait ahead of the loop's
  check alone: the check then takes the locks of the producer handle and of the record and blob store handles,
  which listener workers' calls hold or take first, with no deadline and no order among the waiters.
- `216-the-limits-of-the-service-and-its-loop.md` repeats issue #209's limit "a failed producer handle leaves
  the intake at 503 and the file `healthy` until a restart". It ends for the producer handle as for the reader
  handle.
