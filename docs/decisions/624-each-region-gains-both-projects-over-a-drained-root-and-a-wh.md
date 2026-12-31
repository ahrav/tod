# Each region gains both projects over a drained root and a whole copy
Area: Service

Ticket 624, milestone SU4 of issue 603, the deployment of the second project under issue 533. It configures both projects of
the service in both regions, in shadow mode with the private destination. It adds no line of code. *The companion* is
`docs/properties/second-project.md` at commit `c7dbcf4e00af1dee3457b56cb93def4dae1c0af3` of the branch
`tod/tod-1/shape-112`; a line such as SH-1 and a limit such as SL4 are its own. *The gain*, *a share* and *the triage root*
are those of `605-a-project-is-a-scope-and-a-source-cursor-below-the-triage-ro.md`. *The first project* keeps the intake path
that stood, and *the second project* has a path word. The code was read at `6c9f1304c88f`.

By the ruling of 28 December 2026 on OQ-S2 the deployment of issue 553 starts on a fresh root and leaves a configured root
that holds the source `triage`. The first start of this ticket gains both projects on that root.

## What this deployment decides

**The first gain is made over a drained `triage`.** The senders are stopped, and `triage` reads `unread` 0 and `pending` 0.
No start refuses a gain over pending work, and a task bound under the triage root ahead of the gain spends on under that
root's own cap behind it (SL6). One print of `tod status` holds both counts since ticket 729: `unread` on the line
`spool source=triage` and `pending` on the line `source=triage`. The print is taken of the running service through the front,
and once more on a copy of the stopped root. A build from before ticket 729 prints no such `spool` line. Where a region still
serves one, the running service is read on the health document. It shows both counts as of the loop's last pass, so a delivery
that came in behind that pass is not in them, and the print on the copy decides.

**A whole copy stands ahead of each start that gains a project,** the later ones too. The service is stopped, the data
directory is copied under its lease and flushed, and the copy is read back by its bytes, sums, owners and modes. It stands in
a directory of root's at mode 0700, by the rule of
`553-a-deployment-for-the-agent-reads-its-controls-first-and-keep.md` in the pull request of ticket 553. No `tod status` is
said on it: on a root that it admits, that word commits the notes of its alerts and folds the logs of the record store and the
spool into their main files. Since ticket 623 a root that it refuses ahead of those writes keeps each store's main file and
log. Each figure is read on a further copy.

**A project's name is typed once and compared** with the name that the code host itself answers, ahead of the start. A name
that differs in one letter or in its case has the form of a name, and the gain makes it a project. No word takes a project out
of a root.

**Each project's share is 40,000,000,000,000 billionths, under a cap of 100,000,000,000,000.** A provider call that a death of
the service cuts is charged as its whole reservation on its project's share, by a later run, so a share holds many
reservations: 50 of the greatest or more. The link takes a body of at most 1,048,577 bytes (`BODY_MAX`), and a call reserves
its bytes and 1,024 more at the price of an input token with 2,000 tokens at the price of an output token (`quote`). The
reservation is made ahead of the look at the region's window, so the length of a body bounds it and the units of a window do
not. The deployment works with 30,000,000,000 as a bound on the greatest reservation, and a share holds 1,333 of those. Its
two prices are read on the host ahead of the gain. The two shares with what the triage root has settled and holds may equal
the cap and may not pass it. They leave that root 20,000,000,000,000.

**The front and the setting change in one step,** with the senders and the service stopped. The front gains one resource for
the second project's path, authorized for that project's sender alone. The setting names both projects. The build that serves
the gain has a first start of its own ahead of that step, with no project named, so that a fault of the build is told from one
of the gain. Where the region serves that build already, that start was made and no other is added.

**The way back is the copy, and no earlier build.** Two facts of the code settle it:

- A start of a service configured for the agent whose `TOD_PROJECTS` is absent, or lacks a stored project, ends with
  `TOD_PROJECTS lacks <entries>, which the root holds`. So taking the name out leads nowhere. Since ticket 623 a start that
  ends so leaves each store's main file and log as it found them, where no layout step was pending.
- A build from before ticket 605 ends on such a root with `the store holds another count of source cursors than one`. The build
  of ticket 605 starts on it only with the path word taken out. It takes new bundles in under `triage`, and it takes in nothing
  that a project's source still holds. The stop on a roll-back past ticket 606 rests on that. A build that holds tickets 605,
  606 and 607 serves the root and leaves both projects on it.

**SH-3 is read ahead of SH-2.** Its requests store nothing, so a clause that fails costs no session. A clause that fails ends
the order in that region with the senders still stopped. The second region begins once every clause reads as stated in the
first.

**The one road by which the front's stack is deployed counts as the front's own** in the clause of SH-3 that finds the front
alone. The deployment's record names that road. Every other identity that may call the front's function, or change its code, its
settings, its role or its policy, fails the clause.

## The limits as this deployment meets them

- **SL4.** The gate admits a path that the configuration names, for each caller that the front names. The door takes the project
  from the admitted path and passes over the principal. So a wide statement at the front, or a direct call of its function,
  posts under a project's share with no refusal on the host. SH-3 reads both roads. Its requests hold the body `{}`: an admitted
  one reads 400 at the door and stores nothing, a refused one reads 403.
- **SL5.** A start compares each stored project's name, share and label. It has no stored word to compare, so a moved path word
  starts healthy and moves that path's later deliveries to another project. The deployment records its configuration with each
  change, and SH-2 shows a swapped word.
- **SL8.** Both projects share one worker with one session at a time, one spool, one held source and the units of each region's
  window. A task of a project whose share is spent is granted again and holds the worker for the length of each session.
- **SL10.** A root laid from the copy lacks what was accepted, reported or spent since. A sender has retired what it was answered
  202 for. So until the read against each sender's record is made, each posted bundle is one that its sender can send again.
  `tod check <root> <record>` makes that read by project since ticket 707.

**What an operator sees of a share.** `tod status` prints one `spend` line for the triage root and one for each stored project,
with what is settled, what is reserved and the cap, since ticket 665, and the operator endpoint prints the same. `tod spend`
moves a share since ticket 706. The page of a gain, `docs/runbook/a-configured-root-gains-projects.md`, reads the root's room
and each share on those `spend` lines since ticket 709. The plan of this ticket was written ahead of the three and says that no
word and no endpoint shows a spend row and that no word raises a stored cap. One part of it holds: no line of a word names a
reservation that was charged whole. It stands inside the settled figure and, where a run's start settled the hold of a dead
call whose `request` entry it could place, in one `fault` entry of the trace.

## What a post costs with no project, two and eight

Read on 29 December 2026 at `eb1e13494be5` on one aarch64 host with 32 cores and one XFS volume, over a program that calls the
service's library entry, with a made client and made keys. The posts were held bodies of 512 bytes, each on a connection of its
own. The roots held 100,000 stored events. Each cell pools three sessions: 18,000 posts at 100 a second, 72,000 at 400 a second.
Times are in milliseconds from each post's slot, and the posts were spread over all paths.

| Posts a second | Projects | Median | p95 | p99 | Longest |
|---|---|---|---|---|---|
| 100 | none | 7.21 | 7.31 | 7.47 | 11.9 |
| 100 | two | 7.21 | 7.33 | 7.61 | 10.0 |
| 100 | eight | 7.21 | 7.32 | 7.96 | 9.4 |
| 400 | none | 7.14 | 7.28 | 9.11 | 213.9 |
| 400 | two | 7.13 | 7.28 | 9.16 | 198.0 |
| 400 | eight | 7.13 | 7.29 | 9.31 | 203.9 |

The root with no project, read against itself twice, moved by 0.01 at the median, 0.04 at p95, 0.8 at p99 at 100 a second and
0.05 at p99 at 400. So two and eight projects cost nothing that this read tells at the median or at p95. In the later of two
rows at 400 a second, p99 read 9.18 to 9.36 with none and 9.45 to 9.61 with eight, over three sessions each. In the earlier
row the ranges overlap.

- At 400 a second, behind the first second of a row, 29 of 240,000 posts with two projects and 62 of 240,000 with eight waited
  20 to 50 ms in their handshake, and none of 360,000 did without. The cause is unknown.
- The stores took 28 percent more bytes with projects, all of it in the record store, about 275 bytes an event. The key of a
  held body is 91 bytes long there.
- The health document and the list of reports showed no difference in time. The document is 487 bytes longer with two projects.
- **Unread:** a bundle, which binds a task and starts a session; a cold start; a rate above 400; a front ahead of the listener.

## The host-run lines

| Line | Region | Reading |
|---|---|---|
| SH-1, the first gain | first | open |
| SH-1, the first gain | second | open |
| SH-2, one bundle on each path | first | open |
| SH-2, one bundle on each path | second | open |
| SH-3, the exposure check | first | open |
| SH-3, the exposure check | second | open |
| SH-5, the watch | first | open |
| SH-5, the watch | second | open |
| SH-6, the stages | first | open |
| SH-6, the stages | second | open |
| The gateway's alphabet | first | open |
| The gateway's alphabet | second | open |
| The room of one pass for two projects | first | open |
| The room of one pass for two projects | second | open |

SH-4 is withdrawn by the specification. The first roll-back onto a root that holds a project brings it back.
