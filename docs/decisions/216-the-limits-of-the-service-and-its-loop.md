# The limits of the service and its loop
Area: Service

Issue #209 states these limits of the service once its listener's endpoints stand, which issue #209's fifth pull
request brings: "the spool shows a failed handle through no public function, so a failed producer handle leaves
the intake at 503 and the file `healthy` until a restart, and a failed reader handle leaves the intake at 202
while nothing is taken in; a task behind full pages of tasks at the restart bound waits one idle period a page; a
refused line, and a write of the health file that fails, leave the last process's file as it stands; the
in-memory runner keeps each accepted run for the process's life, so memory grows with ended runs". At this head no
request handler stands, and the part that holds now is that the loop reads the faults of the record store and
the blob store alone, so a failed spool handle after the start leaves the file `healthy` until a restart.

Beside them:

- The record store refuses a main file with a cut page, which a kill leaves only under a file-size limit or an
  engine page larger than the kernel's write unit.
- This increment claims nothing for a power cut, and the entries of `var` and `var/tod` are not synced.
- A build that a kill cut or that failed after it made its staging directory and before the rename to `data`
  leaves that directory. Leftovers are counted only where `data` is not found, and the eighth such directory
  strands the root until a person removes one; a `data` that stands and fails to open is opened again by the next
  start, whatever the count.
- A second process over one root is unguarded (CQ-17 of the catalog of `tod serve`).
- The worker claims each claimable task of its record store, whatever source bound it, so every start requires
  `intake` to be the store's one registered source: a root whose record store holds a second source cursor ends
  the start `unhealthy` with the reason `stores`, before the worker is built. The read holds for the cursors that
  stand at the start, and a job with a source of its own takes a record store of its own until a later ticket
  scopes claims to a job.
- The start line's write is pending while standard output blocks. A process that ends in that time ends without
  the line, and a caller that holds standard output's lock across the entry delays the first step by one idle
  period and the line until it releases the lock.
- The shadow case's two observers, the descriptor table and the listing of the root outside `var/tod`, do not see
  a file written and closed outside the listed tree (CQ-18).
- A write of the health file that fails ends the process with status 1 and leaves the last file, whose `pid`
  names a dead writer.
- A draw of the host's entropy that cannot be filled after `starting` is written ends the start by the draw's
  panic, as SV-28 has it, and leaves `starting` in the file of a process that has ended.
- The store's time is the greatest of the host clock's reading, the handle's last reading and the committed
  clock mark (`36-the-store-s-clock.md` states the rule). While the host clock
  reads behind that value, store time stands still, so no alerts' period elapses and no lease expires, and a
  healthy service takes longer than 30 seconds of wall time to take over a dead lease.
- A record store whose clock reads past the engine's largest integer refuses every commit with no fault, so the
  file stays `healthy` while nothing commits. The host's clock reaches no such reading; a clock that a caller
  passes in can.
- A seeking pass takes in at most one page of 64 deliveries a source. A page whose deliveries all repeat delivery
  keys already stored stores nothing. Where no task is claimable, or under the pause, the step then reads idle and
  the loop waits one idle period, or until a wake, before it reads the next page.
- A read of the record store that fails with an engine error other than damage names no fault, so each seeking
  step answers `Unread`, the loop commits nothing and the file stays `healthy` until the read answers again or
  the process restarts.
- The fixed peer finishes a task in one commit that marks each pending event of its wake context handled. A task
  bound to more pending events than one commit of the record store holds is refused at that commit on each claim
  and stands at the restart bound. Each distinct delivery key under `intake` becomes one event that binds a task of
  its own, and a repeated key binds none, so the service's own arrivals bind one event a task.
