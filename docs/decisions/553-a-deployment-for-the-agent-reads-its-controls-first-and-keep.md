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
their owner and modes, since a start refuses a store of another owner. The root kept aside stays in its place: the
directory above its stores goes to root at mode 0700, and a way back gives it to the user again. The runbook's commands
that name the copy run with root's rights. Ahead of the first configured start a search as the service's user names each
other store below that root that it can open, and each one found is closed in the same way.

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

**What part 2 of the host run read, in both regions.** Lines DH-2 to DH-7 were read on a scratch root: in the first
region on 30 December 2026 from 06:29 to 08:36 UTC, in the second on 31 December from 04:14 to 05:36, with a last read of
files for DH-4 there at 10:16. Each line passed in both regions. Both regions ran one build of
`4923b25fee94`, a commit of the default branch, with the feature `agent`. No host reading or stage of this file ran the head
of ticket 553, whose own change is documents and test code. A launcher stood in the place of `main`. A made
client beside it answered the start's three references from a made set and the two model calls from a file. In each region
the program that makes the attempts ran in two sessions, 52 rows in each. As the control it ran 46 of these rows twice in
plain units of the same user, two of them on another directory. The other six are the hold, the list of private files, the
unmount of `/proc` and the three rows behind it. The rows met one table in both regions. What a session's unit stops
succeeded in the first control, but for six rows. Four on the service's own entries under `/proc` failed there too, since
the service closes them to its user, and the same attempts on a stand-in process succeeded. Two found nothing that
answered, as said below. The second control read the same, but where it met the queue, the segment and the key that the
first one had left.

- DH-2: a signal to the service, to the user's manager and to a stand-in process failed. So did a write open of two
  control group files of the service, and of `oom_score_adj` of the service and of the stand-in, ahead of a refused
  unmount of `/proc` and behind it. The process list held the link and the program alone.
- DH-3: no connection reached the host's loopback, the service, the host's private address, the metadata address or a
  public address. Each session's request arrived over its own link. While a session held, the host had no listener at the
  link's port, and a connection to it was refused. The listener that was tried on the loopback is the stand-in's, in a unit of
  its own: both sessions were refused there, and both controls connected.
- DH-4: the stores, the inputs, the user's runtime directory, its bus socket, the manager's private socket, and the root
  and the open files of the service and of the stand-in under `/proc` did not open. The directories of the sessions and of
  the working places each showed one name, in the second session too. A session read the bundle in its own directory and
  could create no file there.
- DH-4, its further reading: in both regions the read found no file outside the covers that the service's user can read and
  that holds one of seven forms of a secret, but for files of installed packages and the planted file. The files closed to
  other users were judged by their names too, and none was judged to hold a secret of the deployment. What this read does
  not tell stands below, under what these readings leave open.
- DH-5: of ten places where a session tried to create a file, its working place alone took one. That place took
  1,073,741,824 bytes and was then full. Behind both sessions the host held no queue, segment, file, session unit or core
  file of theirs. Each session looked for the test key in its session keyring and then left it there, and the second session
  did not find the first one's. The first control's queue, segment and key outlived its unit, and each control left a core file.
- DH-6: the service and the user's manager stood in the same four namespaces, and each session's program in four others.
  With `TOD_UNIT_WRAP=/usr/bin/env` no session started and the peer's line read `unit`. With the name taken out the start
  ended at status 1 with `TOD_UNIT_WRAP: absent`.
- DH-7: the program's environment held the one configured pair, and it could not read the service's. A canary in the
  service's environment stood in no process of a session, in no prompt and in no stored request body. The same count found
  it in a plain unit that was started with the pair.

In the first region the second act of the run had stopped at 05:02 at its own check. The scratch root held an empty data
directory, and the service did not start on it. With that directory taken away the act ran whole. In the second region the
act took such a directory away ahead of its start, and no act stopped.

**What the launcher replaces, and what is read again.** In the build, `main` hands the root, the three references and the
agent's names to `serve::start`, which ends core dumps, registers the stop signals and serves. The launcher did this in
their place and entered the service at `serve::entry`. So the readings that rest on those names or on that start stand for
the scratch unit alone:

- the rows of DH-6 on a session's namespaces, and its two starts with another wrapper and with none;
- the rows of DH-2 on signals, on `oom_score_adj` and on the process list;
- the rows of DH-4 on the service and the stand-in under `/proc`;
- the rows of DH-7 on an environment.

In the first region three reads on the deployment's own unit, which runs the program itself, took part of them again on 30
December 2026, and each passed. By 13:09 a start without `TOD_UNIT_WRAP` had ended at status 1 with its line. At 13:25
the service's user was refused the environment, the root, the open files and, for a write, `oom_score_adj` of the
service's main process. At 13:59 the unit of the first session held the wrapper's words, all 12 configured pairs and each
of the 18 properties that the run compares. DH-6's first fact was read there too: at 13:25 the service and the user's
manager stood in the same four namespaces.

In the second region the same reads were taken on 31 December, and each passed. At 17:12 the start without
`TOD_UNIT_WRAP` ended at status 1 with its line. At 17:15, and again at 22:46 behind a restart of the host, the service's
user was refused the same four entries. At 17:16 the service and the user's manager stood in the same four namespaces. At
22:49 the unit of the first session held the wrapper's words, all 12 configured pairs and each of the 18 properties.

In both regions the start with another wrapper was read on the scratch unit alone, and so was each attempt above from inside
a session's unit: for the deployment's own service these are an inference. DH-3, DH-5 and the other rows of DH-2
and DH-4 rest on the properties of the session's unit, which the laid `tod` wrote, and on code behind that entry. No control
was read again behind the laying of the configured unit's file, where `docs/runbook/a-first-configured-start-on-a-fresh-root.md`
asks it.

**What the readings of part 2 leave open.** They replace no working figure of the companion's section 2.17.

- In both regions nothing listened at the port that was tried on the host's private address, so that attempt has no
  control.
- In both regions the control's connection to the manager's private socket failed with error 111: a socket file stood
  there with nothing behind it. The table of the run asked for a connection, and the ticket's lead ruled the error a
  reading. A session's row on it shows that the file is hidden. That no session reaches the manager rests on the row of
  the bus socket, where the control connected.
- The further reading of DH-4 is told by seven forms of a secret. In each region a scan covers each readable text file of
  the host. Behind the scan the second region rests on one read of all files that the service's user can read below four
  directories, those closed to others among them, where the first region had two. That one read covers 819 files and
  unpacks the 12 packed ones. The first region's two cover 48 files that are closed to other users, and 818 files below the
  same four directories, 12 of them packed. In each region one of these files has a packed file's name and did not unpack.
  The scan read it if it holds no zero byte, and no pass read it if it holds one. A secret of another form, or one laid
  behind the read, is not told.

**What part 3 of the host run read, in both regions.** Two scratch roots came first, in the first region on 30 December
2026 from 11:35 to 12:23 UTC and in the second on 31 December from 10:24 to 10:54. The fresh root and its unit were laid at
12:31 and at 11:26, while the standing service ran. In the first region that service was stopped at 12:51:01, and its
stores were copied and closed. The deployment's own unit started on the fresh root at 13:11:05 and read healthy at
13:11:07. In the second region the stop came at 17:10:08, the start at 17:13:10 and the first healthy reading at 17:13:11.
Each has served its root since, but for the stops that the reads and the stages asked. The program is the build of part 2.

Two events of other feeds and the bundle of a real failing run came in through the front of each region: in the first from
13:59:38 to 13:59:58, in the second at 22:48:51, 22:49:22 and 22:49:48. The feeds' sender has no road to the front of the
second region. So each body went there by a request signed under the role that the front admits, carried to the host of that
region and sent from it once. The bundle went a second time at 22:52:09. A chaos case had restarted that host at 19:17,
ahead of the bodies. Where a line below gives two hours, the first one is the first region's.

- The copy: in each region no process held the root. Eight sums and twelve owners and modes of the copy equalled those of
  the stores, and SQLite's integrity check of the record store read `ok`. The root was drained and held no event. In the
  first region no event had come through the front since 26 December, and in the second none ever had. So no sender was
  stopped, and the compare of the senders' ids ran on two empty lists.
- The closing stopped in each region at the run's own check, at 12:51 and at 17:10. Below the standing root a directory
  that a compare of 28 December had left held two older copies of the stores, open to the service's user. They were
  printed, and the directory was closed by its owner and mode at 13:08 and at 17:12. Nothing was removed. No service ran
  from 12:51:01 to 13:11:05 in the first region, and from 17:10:08 to 17:13:10 in the second.
- The start with the manager: in both regions the manager is set to start the configured unit by itself at its own start,
  and the former unit no longer. In the first region the first reads enabled since 00:13 UTC of 31 December and the second
  disabled since 00:33, about eleven hours behind the first configured start. The chaos case `lose-host` restarted the host of
  each region, and the configured unit came up with no hand.
- DH-1, the exposure check: in both regions the read of the host itself passed on 31 December, at 18:39 and at 18:40, and
  again behind each chaos case. The check also passed in both regions over the live resources with the deployment's tag
  and over the template of the deployment's stack: in the first region on 30 December, at 22:26 and at 22:58 UTC, and in
  the second on 1 January 2027, both at 01:03. The first region's two reads were made once more at 01:04 of that day,
  behind the change of the front that was rolled back, and passed; its template has the sum that it had on 30 December. A
  stack without that tag would not be seen by these reads.
- DH-1: in each region two readings a minute apart named one process, healthy and in shadow mode. It ran the build, with
  the words of the standing unit. Behind a stop at 13:12 and at 17:14 the status word listed `intake` and `triage`. At
  13:24 and at 17:15 an anonymous and a forged request to each of the four endpoints read 403. These eight requests were
  sent to the host's own listener past the front, so their 403 is the listener's. What an unrouted path of the front
  answers is no reading of its authorization. DH-1 is read again when a route is added, and none was added.
- DH-9: four sessions ended while each held a child process and a file in its working place. Two ended behind a refused
  body, one behind a stop of the service and one behind a stop with a provider call under way. Behind each the host held
  no unit, control group, process or file of it. Each of the 19 requests in the trace has its end.
- DH-10: the session's unit was gone 29 ms behind signal 9 to the service. The task's next session began 25.3 s behind it,
  and no line `unit` stands between the two.
- DH-11: in both regions eight directories of the root have mode 0700 and the service's user as their owner. The host's
  listeners were those ahead of the stop, also while the first session ran: 13:25 and 13:59, 17:16 and 22:49.
- DH-12: in both regions no name that starts `TOD_SESSION_TEST` stood in the live environment, the unit's file or the
  environment file, and no file of the root held a credential's form, at 13:25 and at 17:16. On a scratch root the same
  scan found a planted name and a planted form.
- DH-13: the placed program's file and its configuration have the sums of the files that the worker's plays ran. The
  service's user can write neither of them, nor a directory above them.
- DH-14: with nine planted files in the working place, the second listener got no connection and no planted process ran.
  The system text was equal in the requests of this session and of one with an empty place, with the task's id and the
  date taken out. As the control, the same files gave 9 connections and ran their process outside a session's unit.
  None of them stood in a parent of the working place, which the line asks too.
- DH-15: the replay's job read `not started: no command`, no other unit started, and the report states no reproduction.
- DH-16: in the first region the first real request was answered and its cost settled. The service took each member of its
  body: `system`, `messages`, `tools`, `max_tokens` and the version that the link sets. In the second region that request
  stands in a trace that was not read. On a scratch root a body that asks for a tool of the service and one that fetches an
  address each ended as a fault `invalid` at cost 0, and the client was not called.
- DH-19: in each region the two events of other feeds were accepted ahead of the bundle and in the same life of the
  process. One session started, and it was the bundle's.
- DH-21: in both regions the unit's stop timeout is one minute, and a second start on a held root ended at status 1 with
  `another process holds the root`.
- DH-22: the placed program read its working place and asked its client nothing, and its session ended with a report. A
  question that was asked and rejected was played on a worker alone, and it ends the turn as `cancelled`. So a change of
  that configuration reads DH-22 again.

DH-9, DH-10, DH-14, DH-15, DH-22 and the refused bodies of DH-16 were read on the scratch roots, where the launcher and a
made client stood again. In the second region these lines, DH-13 and the scratch root's clauses of DH-21 were read on 31
December from 10:24 to 10:54 UTC and gave what stands above, but that behind signal 9 the session's unit was gone in 25 ms
and the next session began after 25.4 s.

**The first report on a real event.** Seed 130758 fails the simulation at `4923b25fee94` on
`sim::i4::a_size_refusal_rests_on_one_state_of_the_chain` by its liveness bound. A search found it, and nobody planted it.
In the first region its bundle was accepted at 13:59:58. One session of the placed program ran in its unit, started from
inside the service's own unit. Its request bodies hold the invariant's text twice, so the session read its bundle. At 14:03
the report was the one line of the private sink, with the verdict `new`, that seed and that invariant. Its operation has the
time 14:00:10 and stands confirmed. The session made 3 requests and cost 132,195,000 billionths.

In the second region the same bundle was accepted at 22:49:48. One session ran in its unit from 22:49:56, started from
inside the service's own unit too, and at 22:51 the private sink held one line with the same verdict, seed and invariant.
At 22:53, behind the second send of the bundle, it still held that one line. In both regions the line names no cause and no
reproduction.

**The figures of these two sessions (DH-20).** They come from one session of each region, and no constant moves on them.
*Not read* stands where the figure comes from a trace, and no trace was read in the second region.

| Working figure | Constant | First region | Second region |
|---|---|---|---|
| a session's memory, 4 GiB | `MEMORY_MAX` | peak 207,921,152 bytes | peak 324,427,776 bytes |
| a session's tasks, 256 | `TASKS_MAX` | 40, the most that a look every 0.2 s saw | 40, by the same looks |
| a session's capped place, 1 GiB | `PLACE_MAX` | 15,175,680 bytes, by the same looks | 15,122,432 bytes, by the same looks |
| the deadline of one provider call, 45,000 ms | `DEADLINE_MS` | 2,518, 4,482 and 3,657 ms | not read |
| the policy's output limit, 2,000 tokens | `MAX_OUTPUT` | 90, 249 and 198 tokens | not read |
| the calls of a session, 32 | `SESSION_CALLS_MAX` | 3 | not read |

The sessions took 11,454 ms and 11,794 ms, and the link of each held one connection at a time. In the first region the
request bodies had 4,801, 5,402 and 7,124 bytes. The second shares its first 3,186 bytes with the first, and the third its
first 3,787 with the second.

**Fifteen sessions in the first region.** The trace that was read at 20:36 UTC of 30 December 2026 holds fifteen sessions
of the placed program, that one among them. Each made three provider calls. No constant moves on these figures either.

| Of the 45 calls | Median | Greatest | Working figure |
|---|---|---|---|
| length of a call | 3,638 ms | 18,714 ms | 45,000 ms, and no call reached it |
| length of a request body | 5,414 bytes | 7,216 bytes | none |
| output of a call | 167 tokens | 278 tokens | 2,000 tokens |

**What part 3 leaves open.**

- The front serves the two posts and no read, in both regions. Two read routes with one reader role were ready. The change
  went in the first region at 00:16:31 UTC of 1 January 2027 and was refused: a limit on the permissions of the operator's
  role lets it make no new role. It was rolled back 14 seconds later. The host and the stage of the front did not move, and
  both posts were served throughout. No change went in the second region, since it makes the same kind of role. That it
  would be refused there too is an inference.
- So what a line asks of the health document or of the reports is unread on the deployment: the document's list of sources
  and its count of refused requests (DH-1), the reports read (DH-17), the two facts beside the report line (DH-18), and the
  two events' standing under `intake` (DH-19). The status word and the sink, read on the host of each region, and the trace
  of the first stand beside them. The front's part is read when those who set that limit allow the role.
- The front's function that is laid in the regions passes no query, and the one of this tree passes `limit` and `cursor`. So
  through the laid one a reader gets the first page of the reports alone, of up to 256, and the member
  `next` says whether there are more. The build that both regions run has no pages and answers the whole list.
- No trace was read in the second region. It wants a stop of the service, and the ticket's lead ruled on 31 December that no
  region stops for one inside the day over which the deployment is watched. So the cost of that session, its count of calls
  and the sizes that a trace gives are read in the first region alone. With them the call of DH-16, the search for the
  invariant's text in a request body (DH-17), the operation's time and cost (DH-18) and the count of tasks (DH-19) are open
  in the second region. They are read from the next copy of that region's stores, behind the landing of this ticket.
- In the first region's trace the report's operation has its time and that cost, and no task without an operation had one.
  The shadow measure holds one line since 14:36 UTC with the cost 132,195,000 billionths, written by hand from the trace. A
  second line since 15:24 UTC marks that report as not accepted, by a rule written ahead of its text: it names no cause and
  no reproduction. Eight further lines since 20:51 UTC each stand for a later session and are marked as not accepted. No
  line of the measure for the second region's report has been read.
- No play of a way back to the root kept aside is recorded since its directory went to root.
- The recorded stale alerts have no reading. The growth of the agent's directory over the stress stage has none either: each
  load of that stage ran in a directory of its own.
- DH-21 asks for the health document of a service whose record store turns read-only under a session. The host gives no
  such means, since a file with the attribute `immutable` still took a write by its open handle. A case of the target
  `start` reads that clause since `aa5b121e8add`, with a held write lock as the refusal:
  `held_run::a_last_step_that_a_busy_store_refuses_reads_healthy_with_no_lease_and_leaves_one_report`.

**What the stages chaos and stress ran, in both regions.** The campaign's hardening program ran both stages on 31 December
2026 on the hosts of the services that part 3 had started. It ran the six chaos cases one at a time, each once in each region.
Ahead of each run it read both services active and healthy. Each of the twelve runs passed, by the program's verdict. But for
the restart of one host, no observation of a fault itself is recorded here. The drills and the stress loads touched no served
root.

| Chaos case | What it did | First region | Second region |
|---|---|---|---|
| `kill-worker` | killed the service's unit, which its own restart policy started again | passed, 18:57:30 | passed, 19:14:01 |
| `lose-host` | restarted the host, and the service came up with the user's manager | passed, 19:00:34 | passed, 19:18:04 |
| `lose-region` | stopped the region's service, read the other region healthy and started it again | passed, 19:03:08 | passed, 19:21:33 |
| `stop-intake` | ran the drill of that name on the host | passed, 19:05:03 | passed, 19:23:12 |
| `cancel-wait` | ran the drill of that name on the host | passed, 19:07:55 | passed, 19:24:42 |
| `kill-after-accept` | ran the drill of that name on the host | passed, 19:11:37 | passed, 19:26:56 |

- *What the service was doing.* The second region's service was idle: no body was sent to its root ahead of the last case.
  For the first region no print shows whether a session ran, so that is not known. The three drills play in a directory of
  their own against the test destination and touch no served root.
- *The seconds without a service* are not measured in any case, since no print gives the second at which the service went
  and the second at which it was back. In the second region `lose-host` restarted the host at 19:17:32, and a reader found
  the service healthy at 19:17:56.
- *What a reader found behind each case:* the service of that region active and healthy, and the read of its host with no
  exposure fault. Nobody started a unit by hand.
- *The stress loads* ran between 19:41 and 19:46:03, each on a host of each region, in a directory of its own beside the
  service. So they say nothing of a served root under load. Each case has one verdict for both regions: `burst` passed at
  19:41:40, `concurrent` at 19:42:05, `growth` at 19:45:38 and `recovery` at 19:46:01. The prints hold no figure of a load.
  At 20:18 both services read active and healthy.
- *One stress case failed:* `performance`, at 19:46:03. It asks that each named figure of the deployment stands, and the
  cost of an accepted report does not: no report of this run is accepted, since each names a failure and gives no cause and
  no reproduction. The program opened issue 735 for it. The ticket's lead ruled that the case stays failed and that no
  second run is made.
- *What the two stages leave unread,* of what section 2.16 of the companion lists: a clock skew; a kill of the service inside a
  provider call; invariants 1 to 6 read on the served root behind each recovery; intake of both feed kinds and bundles that
  reach sessions, under load; a slow destination; a soak of several hours; and the control of each stage, which is an
  experiment with its recovery disabled and a build with a planted bottleneck.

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
