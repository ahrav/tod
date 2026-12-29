# A deployment for the agent reads its controls first and keeps its copies from a session
Area: Service

Ticket 553, the deployment of issue 533. *The companion* is that issue's companion file, and a line such as DH-4 is a
host-run line of its section 2.16. *The placed program* is the agent program that `TOD_AGENT` names.

**The order.** Lines DH-2 to DH-7 are read on a scratch root, in units that the service's own code built, with a program
that makes the attempts at `TOD_AGENT`. Behind them come the copy of the three stores, the first configured start on the
deployment's own root and the first session of the placed program. A root that a configured start extended is served by a
configured build alone, so a control that fails is found while the way back still stands.

**The wrapper words.** `TOD_UNIT_WRAP` is
`/usr/bin/unshare --user --map-current-user --pid --fork --kill-child --mount-proc`. They meet the two duties that
`545-a-session-of-a-real-program-runs-in-one-unit-behind-four-con.md` puts on a wrapper: the command gets a procfs of its
own process namespace, and it starts with no capability.

**A copy of the stores stands where the service's user cannot read it.** `docs/runbook/a-copy-of-the-data-directory.md`
lays the copy beside `<data>` and says: "A deployment can name another place, whose home is the decision entry of the
ticket that deploys." A session's unit hides `var/tod/data` of its own root and covers `var/tod/agent`, the homes and the
five fixed covers. Every other file that the service's user can read stays readable inside. So a copy beside `<data>`
hands each later session every event, request and report that stood at the time of the copy. The copy therefore belongs to
root at mode 0700, or it stands in a private store of the deployment. The same holds for a copy from which a trace is
read, for as long as it stands.

**A scratch root on which the placed program runs has a service user of its own,** with that user's own manager. With one
user for both roots, a session on the scratch root could read the stores of the deployment's root. The program that makes
the attempts runs under the deployment's own user, since DH-4 asks what that user can reach.

**The service's unit holds `KillMode=mixed`.** The manager then kills the peer once the service's process has ended. The
peer does not read its host while its link is silent, so a peer that outlives the service leaves the session's unit up
until the program asks a call or the run limit ends it. The task's next session cannot start until then.

**What a trial showed.** It ran on one worker of the deployment's image family (aarch64, systemd 252), from a test build
of the tree of `1fd9b06a`: the door, the worker, the built peer and link, real transient units and a made client for the
provider. It stands for no host-run line, since it had no deployment and no placed program.

- *The manager took the unit's whole word list.* In two runs of two sessions each, all four admitted their names and made
  the attempts, and every attempt that a control forbids failed. A made process stood for the manager as the target of a
  signal. The metadata endpoint, a real public address and the service's environment were not tried.
- *The attempts that ticket 545 left to this one.* An open for writing of the service's control group files failed. So did
  one of its `oom_score_adj`, as `/proc` stands and behind an attempt to unmount it, and that attempt failed too. A
  message queue and a System V segment that a session made stood on the host behind no unit. A key that an outside unit
  left in the manager's session keyring was not found inside. An aborted child left no core file.
- *The controls.* Outside a session's unit the same signals, opens, reads, creates and connections succeeded, a queue and
  a segment stayed on the host, and a second unit found the first one's key. The unmount failed there too, so it has no
  control.
- *The capped place* took 1,073,741,824 bytes and then answered that it is full, in each of the four sessions.
- *Other roots of the same user.* A session's walk of the host opened the record store, the blob files, the spool and the
  sink of two other roots for reading. That is limit L25 of the companion.
- *The host's core handler.* The core pattern there is a pipe, so an aborted child reaches the handler. It kept no core
  and wrote a journal entry with the child's command line.
- *A kill of the service.* With no unit around the service, the session's unit stood until the program's hold of 60 s was
  over. In a unit with `KillMode=mixed` it was gone 6 ms behind the kill, with no process of the session left. Each is one
  run.

**The figures.** No host-run line is read at this commit, so no constant moves. `MEMORY_MAX`, `TASKS_MAX`, `PLACE_MAX`,
`DEADLINE_MS`, `MAX_OUTPUT` and the trace's parts of 8,192 bytes keep their values and stay working figures.
