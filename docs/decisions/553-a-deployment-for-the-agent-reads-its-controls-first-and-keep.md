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
word list of a session's unit, which ticket 545 had tried on none. That trial is no host-run line, since it had no
deployment and no placed program. The pull request of ticket 553 holds the figures.

**What the host run read in the first region.** On 30 December 2026, from 06:29 to 08:36 UTC, lines DH-2 to DH-7 were
read there on a scratch root, and each passed. The program was a build of `4923b25fee94`, a commit of the default branch,
with the feature `agent`. A launcher stood in the place of `main`. A made client beside it answered the start's three
references from a made set and the two model calls from a file. The program that makes the attempts ran in two sessions,
52 rows in each. As the control it ran 46 of these rows twice in plain units of the same user, two of them on another
directory. The other six are the hold, the list of private files, the unmount of `/proc` and the three rows behind it. What
a session's unit stops succeeded in the first control, but for six rows. Four on the service's own entries under `/proc`
failed there too, since the service closes them to its user, and the same attempts on a stand-in process succeeded. Two
found nothing that answered, as said below. The second control read the same, but where it met the queue, the segment and
the key that the first one had left.

- DH-2: a signal to the service, to the user's manager and to a stand-in process failed. So did a write open of two
  control group files of the service, and of `oom_score_adj` of the service and of the stand-in, ahead of a refused
  unmount of `/proc` and behind it. The process list held the link and the program alone.
- DH-3: no connection reached the host's loopback, the service, the host's private address, the metadata address or a
  public address. Each session's request arrived over its own link. While a session held, the host had no listener at the
  link's port, and a connection to it was refused.
- DH-4: the stores, the inputs, the user's runtime directory, its bus socket, the manager's private socket, and the root
  and the open files of the service and of the stand-in under `/proc` did not open. The directories of the sessions and of
  the working places each showed one name, in the second session too. A session read the bundle in its own directory and
  could create no file there.
- DH-4, its further reading: outside the covers the service's user can read no file with a secret of the deployment.
- DH-5: of ten places where a session tried to create a file, its working place alone took one. That place took
  1,073,741,824 bytes and was then full. Behind both sessions the host held no queue, segment, file, session unit or core
  file of theirs. The first control's queue, segment and key outlived its unit, and each control left a core file.
- DH-6: the service and the user's manager stood in the same four namespaces, and each session's program in four others.
  With `TOD_UNIT_WRAP=/usr/bin/env` no session started and the peer's line read `unit`. With the name taken out the start
  ended at status 1 with `TOD_UNIT_WRAP: absent`.
- DH-7: the program's environment held the one configured pair, and it could not read the service's. A canary in the
  service's environment stood in no process of a session, in no prompt and in no stored request body. The same count found
  it in a plain unit that was started with the pair.

The second act of the run had stopped at 05:02 at its own check. The scratch root held an empty data directory, and the
service did not start on it. With that directory taken away the act ran whole.

**What the launcher replaces, and what is read again.** In the build, `main` hands the root, the three references and the
agent's names to `serve::start`, which ends core dumps, registers the stop signals and serves. The launcher did this in
their place and entered the service at `serve::entry`. So the readings that rest on those names or on that start stand for
the scratch unit alone:

- the rows of DH-6 on a session's namespaces, and its two starts with another wrapper and with none;
- the rows of DH-2 on signals, on `oom_score_adj` and on the process list;
- the rows of DH-4 on the service and the stand-in under `/proc`;
- the rows of DH-7 on an environment.

Three reads on the deployment's own unit take them again, and each has to pass. The unit of its first session holds the
wrapper's words and the configured pairs. The service's user is refused the environment, the root, the open files and, for
a write, `oom_score_adj` of the service's main process. A start without `TOD_UNIT_WRAP` ends at status 1 with its line.
DH-3, DH-5 and the other rows of DH-2 and DH-4 rest on the properties of the session's unit, which the laid `tod` wrote,
and on code behind that entry.

**What the readings leave open.** The second region is unread. Part 2 replaces no working figure of the companion's
section 2.17, so no constant moves.

- Nothing listened at the host's private address, so the attempt on it has no control.
- The control's connection to the manager's private socket failed with error 111: a socket file stood there with nothing
  behind it. The table of the run asked for a connection, and the ticket's lead ruled the error a reading. A session's row
  on it shows that the file is hidden. That no session reaches the manager rests on the row of the bus socket, where the
  control connected.
- The further reading of DH-4 is told by seven forms of a secret. It covers 818 files below four places, 12 of them
  packed, and by a scan the text files elsewhere. One of the 818 was not read: its name ends as a packed file's and it did
  not unpack. A secret of another form, or one laid behind the read, is not told.

**Three facts of the placed program.** Ticket 553 played it on a worker on 30 December 2026, in units that the same build
made and with made answers. These are no host-run lines.

- It asks its client nothing. Where the link rejects a permission request, this program ends its turn as `cancelled`. The
  peer's line then reads `cancelled`, no report stands and the task is granted again. So each permission rule of its
  system configuration allows or denies, and none asks. A call that no rule allows is refused with no request to the link.
- An agent definition that stands in the working place is listed to the client as a mode. No policy of the program refuses
  one; its own switch for a working place's configuration takes it off the list. It reaches no request: no request body
  held a word of it.
- A file read can bring an instruction file with it. Once the program has read a file of a subdirectory, the instruction
  file beside that file stands in its next request, and the plays found no setting but the read rules that stops this. So
  these rules allow the list of the working place, the result document and the directory of the session, and refuse a read
  of every other file of the working place.
