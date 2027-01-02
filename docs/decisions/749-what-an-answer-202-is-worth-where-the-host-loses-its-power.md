# What an answer 202 is worth where the host loses its power
Area: Service

An answer 202 says that the post is kept where the host loses its memory at any moment behind that answer. Each write that the
volume had taken stands, and the next start of the unit brings the post back as one event, one task and one whole payload.

Issue #749 asks for the readings below. They pay the row that `223-every-start-calls-the-connections-writer-outside-the-build-o.md`
owes ahead of a deployment, and read the spool's log beside it. They change no code. The programs of the runs and their output
stand outside the repository, with the deployment's own files.

## The ground

- **The build.** The commit `09fe431d6ab7` of the default branch, by `cargo build --release --locked -p tod --features agent`.
  Its sha256 is `f3e5e95d9c328356c2324c907182b52a43a225b33bebbba2601878223df4cf13`. It ran with no agent configuration, under a unit
  with the deployed unit's `Type=exec`, `Restart=always`, `RestartSec=5`, `KillMode=mixed`, `TimeoutStopSec=60`, `LimitCORE=1` and
  `MemoryMax`.
- **The hosts.** The service ran on a scratch host made from the image of a deployed host by its id. A second host sent the posts
  and kept each answer, so no fault on the first could take a line of the record.
- **The volume.** A scratch volume of the deployed kind and size. Its parameters and the options of its mount read:

      isize=512 agcount=26 agsize=1047168 sectsz=4096 attr=2 projid32bit=1 crc=1 finobt=1 sparse=1 rmapbt=0 reflink=1 bigtime=1
      inobtcount=1 nrext64=0 exchange=0 | data bsize=4096 blocks=26211579 imaxpct=25 sunit=128 swidth=128 | naming bsize=16384
      ascii-ci=0 ftype=1 parent=0 | log internal bsize=4096 blocks=16384 version=2 sectsz=4096 sunit=4 lazy-count=1 | no realtime part
      xfs rw,seclabel,noatime,inode64,logbufs=8,logbsize=32k,sunit=1024,swidth=1024,noquota 0 0

- **The deployed hosts.** One deployed host of each of the two regions was read on 2 January 2027. Both gave the kernel
  `6.18.65-135.196.amzn2023.aarch64`, these parameters, these options and this unit, and the scratch host gave the same kernel. There
  the data directory stands on the root file system. The scratch volume stands in for it in kind and form and not in place.
- **The disk's cache.** Both read `write through` at `queue/write_cache`. On such a queue the kernel ends a flush with no act at the
  device and takes the forced-write flag off a write (`submit_bio_noacct`, `block/blk-core.c` of Linux 6.18). A write that has ended
  is then the volume's own, so the loss of power that a deployed host meets is the loss of its memory.

**Road A** is that loss. The kernel restarts at once by its `sysrq` word `b`, which writes back nothing and unmounts nothing.
**Road B** loses what no flush covered. The root stood on the device-mapper target `log-writes` over a loop device, which reports
`write back`. The posts went one at a time with a mark behind each answer, and the record of the writes was played back to each mark and
to each flush between two marks. Road B is stricter than the deployed disk.

**The judge** ran behind each loss and ahead of any other post: the mount, the start by the unit, the drain and the stop. A post is *kept*
where its id has one event, one task and one payload, whose bytes are read from the blob store by key and hash to the record's digest. It
is *lost* with no event, *doubled* with more than one, and *damaged* where the payload is absent or its bytes differ. A post with no
answer is *unknown* and is promised nothing. `tod check` ran beside the judge on road A and named no id as absent.

## The readings

| Road A, one loss of the host a run | Runs | Answers of 202 at the loss | Lost | Doubled | Damaged | Unknown | Starts refused |
|---|---|---|---|---|---|---|---|
| Steady load, 250 posts a second, the loss 1 s behind an answer | 3 | 2,757 in each | 0 | 0 | 0 | 1,744 in each | 0 |
| Steady load, 50 posts a second over 19 minutes | 1 | 56,959 | 0 | 0 | 0 | 47 | 0 |
| The planted build, 250 posts a second, the loss 1 s behind an answer | 2 | 2,757 and 2,758 | 2 and 2 | 0 | 0 | 1,744 and 1,743 | 2 of 2 |
| A failed write-back at the spool's log, a restart, 50 answers more | 2 | 1,253 in each | 0 | 0 | 0 | 294 and 312 | 0 |
| A failed write-back at a compartment's log, a restart, 50 answers more | 2 | 419 and 420 | 0 | 0 | 0 | 158 and 153 | 0 |

| Road B, 300 posts ahead of the record | Posts | Images | Images with a loss | Doubled | Damaged | Starts refused |
|---|---|---|---|---|---|---|
| The landed build, three stretches | 125 in each | 1,159, 1,158 and 1,158 | 0 | 0 | 0 | 0 |
| The planted build, one stretch | 30 | 256 | 59 | 0 | 0 | 247 of 256 |

- **The planted build** commits in the spool with `synchronous` at `OFF`, as its running handle printed. It lost answered posts on both
  roads, so a clean row of either road says something of the landed build. Its two losses on road A also say how much: at that load about two
  answered posts stood in the spool's log alone at the moment of the loss. Every other one had been taken in by then.
- **A failed sync of the spool's log.** In each run one `fdatasync` of `spool.db-wal` answered an I/O error. The post that had made it
  was answered 503, and so were the 15 behind it. The service ended at status 1 with `the spool's handle is dead`, and the unit started it again with
  no copy. Each of the 1,203 posts answered 202 ahead of that had a passed sync of its own, joined by the connection's port in a trace of the
  service. No post whose own sync failed was answered 202.
- **On road B** each image behind a mark held exactly the posts up to it, and none later. Each stretch held two whole copies and restarts of the
  spool's log, three of the record store's and two of a compartment's, each with an image between the flush of the main file and the restart
  of the log.
- **A second run of one task.** A task whose run had begun at the loss was run again behind it. Its event was bound once and is
  one. One such task stood in one run of road A, and one in 381 of the 3,475 images.

## What the runs do not show

- **A rate.** Each loss of the host is one trial, and the posts of one run are not independent of each other. Runs with no loss of a post bear no
  figure on how rare one is.
- **A volume that loses a write it has taken,** or a torn sector. Entry 223 holds what was read on a disk that reports a lost write as done.
- **A store in the place of the deployed one.** The scratch volume held the data directory alone, and no session was configured.
- **Another build.** A later build takes these readings over where nothing between an accepted post and its recovery changed: the spool, the
  blob store, the record store's commits and checkpoints, the intake's take-in and the start, the engine and its settings, and the volume's
  parameters. Otherwise the rows above run again for that build. A change of the host's kernel asks for them again too.

## The part of entry 223 that is paid

`223-every-start-calls-the-connections-writer-outside-the-build-o.md` says:

> **What it owes.** A device row ahead of the first deployment's act, in this ticket's chaos stage: on the deployment's own
> XFS volume, kernel and mount options, under the unit's restart with no copy, a real write-back failure at each of the three
> syncs, a power loss behind the restart, and the image judged by key. A row that differs from the control with the copy
> brings this entry back to the decision panel. The operator's copy stays the runbook's act. Its sign is the unit's journal
> line with the blob fault's text.

Paid: a real failure at the sync of a compartment's log, and at the spool's log beside it, each with the unit's restart and no copy, the loss of
the host behind 50 more answers, and the judge by key. Two runs of each stand in the table. **Not read yet:** the blob store's root, a
compartment's main file, and the controls with the copy. The entry is not paid whole before they stand here.

## Sentences that say less than the readings

Each quoted text keeps its bytes where it stands. Behind it stands what holds now.

- `219-the-four-endpoints-what-each-answer-promises-and-the-sender.md`: "The increment claims nothing for a power cut, as
  `216-the-limits-of-the-service-and-its-loop.md` states." For the loss that the ground above describes, on the volume and the kernel that it names, an
  answer 202 holds.
- `216-the-limits-of-the-service-and-its-loop.md`: "This increment claims nothing for a power cut, and the entries of `var` and
  `var/tod` are not synced." The second half stands. In each run of road A the first start had made both names on a new file system, and both stood behind
  the loss.
