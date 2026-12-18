# A dead spool handle ends the host as a store's fault does
Area: Service

The spool's handle gains `IntakeSpool::is_dead`, which answers `true` once the handle has closed its
connection. It reads the connection slot that the handle already keeps, under the handle's own lock, and changes
nothing. A busy answer, a refusal, and a full-log or full-file answer whose transaction ended leave the slot
filled and read `false`. A dead handle stays dead, and its caller opens a new handle. The type's documentation
lists every cause that closes the connection, with the two it lacked: a commit whose threshold checkpoint fails
to read or restore the busy timeout, and an answer whose rollback leaves the transaction open. The read is a
method of the concrete adapter, as `fault()` of the two stores is, so no port and no port's answer changes.

The loop's one read of the faults, `Faults::any`, which it calls behind each step and behind each wait, reads
the spool handle that the loop is given as its intake beside `fault()` of the record store and of the blob
store. Where any of the three names a failure, the loop writes `unhealthy` with the reason `stores` and the
entry answers status 1. The reason stays `stores` for the spool, by the lead's ruling: at a start the reason
`spool` names a spool that does not open, and in the loop one word names the one remedy, a new process. An
intake that answers `Unavailable` and is no dead spool handle keeps the loop stepping: a busy spool, a full spool
and an intake of another kind. The loop reads the handles' own state and judges no answer of a port.

## The texts this ends or narrows

Each quoted text keeps its bytes where it stands.

- Issue #209's limit of the loop, which `216-the-limits-of-the-service-and-its-loop.md` repeats: "the spool
  shows a failed handle through no public function, so a failed producer handle leaves the intake at 503 and the
  file `healthy` until a restart, and a failed reader handle leaves the intake at 202 while nothing is taken in".
  It ends for the reader handle, which the loop is given: a dead reader handle ends the host. The producer handle
  that the intake's endpoint appends through comes with #219, which this change's base does not hold. Until
  ticket 219 gives that handle to the loop's read, a dead producer handle leaves the intake at
  503 and the file keeping the state that the start wrote, `healthy` once the gate is wired, until a restart.
- Issue #209's "the spool gains no accessor": the accessor enters here, by the lead's ruling for the first
  deployment.
- Issue #209's later-list row "A failed-state accessor on the spool's handle: a host that reads `healthy` while
  the intake answers 503 to every request": the accessor enters here. The host it names is the producer handle's,
  which waits for #219 as the first item states.
- SV-23's check "over an intake that answers `Unavailable` the loop keeps stepping": it stands for a busy and a
  full spool and for an intake that is no spool. Over a spool handle whose connection has closed the loop ends.
- `216-the-limits-of-the-service-and-its-loop.md`: "the part that holds now is that the loop reads the faults of
  the record store and the blob store alone, so a failed spool handle after the start leaves the file `healthy`
  until a restart." The loop reads the spool's handle as well, and the host ends.
- `216-the-service-s-entry-is-library-code-of-the-package-tod.md`: "After each step and after each wait it reads
  `fault()` of the two concrete stores and, where either names a fault, writes `unhealthy` with the reason
  `stores` and returns 1; a wait that answers done meets that read first." After each step and after each wait
  the loop reads `fault()` of the two concrete stores and `is_dead` of the spool handle, and where any of the
  three names a failure it writes `unhealthy` with the reason `stores` and returns 1; a wait that answers done
  meets that read first.
- `217-the-service-s-entry-takes-the-listener-s-key-and-settles-on.md` says of the spool and two record-store
  limits: "At this change's head the start settles on `unhealthy` with the reason `gate`, so in the three limits
  the file keeps that settled state; the wired gate's change returns the settled state to `healthy`, and the
  three sentences read as written again from it." For a dead reader spool handle, the loop replaces either
  startup state with `unhealthy` and reason `stores` and returns 1. The two record-store limits still apply.

## What the cases under a failed write showed

The test target `serve_failed_write` runs each leg over real adapters and compiles on Linux alone. Its first host
wires the root through the entry's public items, runs the loop and prints the three adapters' reads; the host
that follows is a new start of the entry over the same root with no fault, whose first wait moves the store clock
past the lease term. Under a file size limit the first host is a child process that `sh` starts behind
`trap '' XFSZ && ulimit -f`, and it exits with the loop's status; the host that follows runs in the case's own
process. The floor is the length of the longest file under the data directory plus `MARGIN`, 64 KiB, and a
limit is `bytes / BLOCK + 1` blocks of 512 bytes: `bytes` is the floor in the record store's and the blob
store's legs and the spool log's length in the spool's leg. On a full file system one child runs both hosts on
its mount, asserts that its first host's loop answered 1, and exits 0 behind its own assertions. On this
change's head, on aarch64 Linux 6.18, each leg passed 20 runs of 20:

- The record store under a file size limit: five small arrivals. The longest file under the data directory was
  `records/store.db` at 61,440 bytes, the floor 126,976 bytes and the limit 249 blocks of 512 bytes (127,488
  bytes). The first host read the record store's fault with the class `Io` and the code 778 and nothing of the
  blob store and the spool.
- The blob store under a file size limit: one arrival of 126,976 bytes and one small arrival, under the same
  limit. The first host read the blob store's fault, `Io` with the code 778, alone. The producer's handle closes
  ahead of the first host, and its checkpoint leaves `spool/spool.db` at 147,456 bytes, past the limit, which no
  write of the first host reaches: the blob store's put is the first write of the take-in and fails first, and
  the spool's handle writes its log alone.
- The spool under a file size limit: three arrivals of one 126,976-byte payload through a producer's handle that
  the case keeps open, so that the spool's log stood at 432,632 bytes and the limit at 845 blocks (432,640
  bytes). The first host read the spool dead and nothing of the two stores; the chunk's three events stood and
  the spool's acknowledged position stood behind its last. The case reads the positions and the three pending
  deliveries through the kept handle, closes it in its own process with no limit, where that close can fold the
  log into `spool.db`, and opens the record store to read the three events and the source's cursor at the last
  position, all ahead of the host that follows.
- The record store on a full memory file system of 4,096 KiB: two arrivals of the empty payload, which the blob
  store holds since the registration. The first host read the record store's fault, `Full` with the code 13,
  alone.
- The blob store on the same full file system: two arrivals of new payloads. The first host read the blob
  store's fault, `Full` with the code 13, alone.

Each first host's loop answered 1 with the health file `unhealthy` and `stores`, and each host that follows ended
at status 0 with the line of a start whose parts open, `unhealthy` with the reason `gate` on a base that holds
#217's listener and no trust anchor, and ended
every arrival as one event `Handled` under one task `Done`, with no delivery key under two events. The legs on a
full file system mount the memory file system in a user namespace and a mount namespace of the child's own with
the system's `unshare` and `mount`; where the mount alone fails, a leg calls the service's waiver
`TOD_SERVE_WAIVED_ARMS` with the key `full-disk`. The legs under a file size limit need `sh` with `trap` and
`ulimit -f`, and read the soft limit back from `/proc/self/limits` through the shell's own `read`; they carry no
key, and on a host whose shell sets no limit of the asked length fail by their own message.
Each leg asserts the read it names. The cases make and remove their directories through
`support::Case` as the cases of `216-the-service-s-cases-remove-their-case-directory-whole.md` do, and run each
child of the test binary under `support::Child`. The legs on a full file system mount at `disk` of the case's
directory inside the child's own mount namespace, which ends with the child. Their stop point removes the filler
at the first step whose reads name a failure, ahead of the loop's read of the faults, so the write of
`unhealthy`, the first host's closes and the host that follows run with room. The case then removes `disk` and
its own directory through `Case::finish_empty`, whose `fs::remove_dir` fails where `disk` holds a file or a
mount of the case's own mount namespace.

## Timing and the deployment

The loop takes no further step behind a failed write of its own: it reads the three handles behind that step,
behind at most one raising of the alerts and the stop point. A handle that fails on another thread is found
behind the loop's wait, at most one idle period of 5,000 ms later where the host's wait keeps the period it is
asked for. A command or a request of another process
inside that window reads the stores' committed state through handles of its own, and the health file keeps the
state that the start wrote, `healthy` once the gate is wired, until the loop's read. The first host's exit is the
deployment's retry (H3 of #209): each exit costs
one restart of the unit. In each leg the refusal had ended when the host that follows started, and that host
opened the root and settled the outstanding work, as a kill's successor does under R6.

## What stays a limit

- A failed read of the record store that names no fault, #216's limit, unchanged.
- A spool that answers busy or full for a long time: the file keeps the state that the start wrote, `healthy`
  once the gate is wired.
- A write that fails inside the blob store's lazy open or inside the building of a compartment's file leaves the
  handle usable by the adapter's rule, so the loop steps on with the file keeping the state that the start wrote.
- A file system that stays full: the write of `unhealthy` finds no room, the host ends at status 1, and the
  health file of a host that ended at status 1 can keep the state that the start wrote, `healthy` once the gate
  is wired, #216's limit, unchanged. A reader of the
  health file needs the unit's state beside it, which is the deploying ticket's, #223.
- A failed write of the sink, which the first deployment's runs never make.
- A host that ends on a dead spool handle behind its step's `claim` spends that grant with no step, since the
  loop calls `Faults::any` behind the whole step, whose `seek` runs `take_in` and then `claim`, and the grant
  counts in the task's `grants_since_step` toward `RESTART_BOUND`.
- A cause of a dead spool handle that a new handle meets again, such as a stored delivery with no source row:
  each start that follows ends at status 1 behind the first step whose read meets it, so the outstanding work
  stays unsettled across the unit's restarts, whose delay and limit are the deploying ticket's, #223. That step's
  `seek` runs `take_in` and then `claim`, so a start can grant a stored task a lease and commit no step of it; once
  the earlier lease has passed, each such grant raises the task's `grants_since_step`, and a task at
  `RESTART_BOUND`, 8, stays refused by `claim` after the cause is repaired, since only a committed step sets the
  count back to 0.
- A short write of the record store's close checkpoint at the first host's exit, under a file size limit or on a
  full device, can cut a last page of `store.db`: `check_length` then answers
  `Damaged` for every later `open`, as limit 10 of `277-open-and-from-connection-empty-a-log-that-holds-bytes-before.md`
  states, and no start that follows opens the root.
- A write that fails inside the spool's threshold checkpoint, or inside the engine's checkpoint at a connection's
  last close, names no fault: the spool answers an engine error of its threshold checkpoint as a checkpoint that
  did not complete, and the engine reports no result of the close checkpoint. Behind the first the commits go on
  into the log, and the loop steps on with the file keeping the state that the start wrote. On this change's
  base the record store and the blob store run every other checkpoint themselves, and a failed one quarantines
  the handle, apart from a pass that a reader or a busy lock holds back.
- A failed sync ends the host where the adapter quarantines the handle on it, and no leg refuses a sync: a
  memory file system's sync does not fail, and a file size limit refuses a write alone. After a failed sync of
  the blob store's root or of its parent, the blob store's documentation leaves its caller a duty that a new
  open does not carry out, and after a failed sync of a compartment's log a later sync can cover nothing, so the
  host that follows is no proof of recovery there; a failed sync under a checkpoint and a remount are runs on
  the deployment's volumes.
