# A deployment for the agent reads its controls first and keeps its copies from a session
Area: Service

Ticket 553, the deployment of issue 533. *The companion* is that issue's companion file, and a line such as DH-4 is a
host-run line of its section 2.16. *The placed program* is the real agent program that the deployment installs.

**The order.** Lines DH-2 to DH-7 are read first, on a scratch root, in units that the service's own code built, with a
program that makes the attempts at `TOD_AGENT`. Behind them the standing root is drained, stopped, copied and kept aside,
and the first configured start makes a fresh root, as
`550-a-service-configured-for-the-agent-holds-two-sources-and-ano.md` asks. The first session of the placed program comes
behind the controls too. So a control that fails is found while the standing root still serves.

**The wrapper words.** `TOD_UNIT_WRAP` is
`/usr/bin/unshare --user --map-current-user --pid --fork --kill-child --mount-proc`. They meet the two duties that
`545-a-session-of-a-real-program-runs-in-one-unit-behind-four-con.md` puts on a wrapper: the command gets a procfs of its
own process namespace, and it starts with no capability.

**What else holds stored bytes stands in a directory of root's at mode 0700.** That is the root kept aside, the copy of
the stores, a fresh root that a way back moves out, and each copy that a trace is read from, with the bodies and the
search words beside it. A session's unit hides its own root's data directory and covers its agent's directory, the homes
and the five fixed covers. Elsewhere on the disks a session can read what the service's user can. Below a home a copy
would rest on the unit's cover alone, and root's mode holds without it.
`551-a-triage-session-is-handed-the-prompt-and-three-typed-values.md` gives the rule for a root kept aside: below a home,
or under another user. Ticket 553 asks for a copy "private to the service's user". Its lead amended those words to the
rule of this file on 29 December 2026.
`docs/runbook/a-copy-of-the-data-directory.md` leaves the place to this file: "A deployment can name another place, whose
home is the decision entry of the ticket that deploys." The entries inside the root kept aside and inside the copy keep
their owner and modes, since a start refuses a store of another owner. So root moves them there and lays them back, and
the runbook's commands that name the copy run with root's rights.

**A scratch root on which the placed program runs has a service user of its own,** with that user's own manager. With one
user for both roots, a session on the scratch root could read the stores of the deployment's root. The program that makes
the attempts runs under the deployment's own user, since DH-4 asks what that user can reach.

**`KillMode=mixed` has a second reason.** `223-the-binary-takes-the-word-serve.md` asks it of the service's unit for the
stop signal. The manager also ends the peer once the service's process has ended, as it would by its default. The peer
does not read its host while its link is silent, so under `KillMode=process` a peer could outlive a killed service. The
session's unit then stands until the program makes a provider call, its turn ends or the run limit ends it, and the
task's next session cannot start until then.

**What was tried ahead of the deployment.** One worker (aarch64, systemd 252) ran the door, the worker, the built peer and
link and real transient units over a made client, from a test build of the tree of `1fd9b06a`. Its manager took the whole
word list of a session's unit, which ticket 545 had tried on none. This is no host-run line, since no deployment and no
placed program stood there. The pull request of ticket 553 holds the figures.
