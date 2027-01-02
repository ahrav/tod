# What an answer 202 is worth where the host loses its memory
Area: Service

An answer 202 means that the post is kept where the host loses its memory behind that answer and the volume keeps its power, as the runs
below read it on the deployed kernel and kind of volume. The next start of the unit brings the post back as one event, one task and one
whole payload. The runs sent each id once, to the source `intake` of a store that was not paused. For an id sent again the first stored body stands, as before.

Issue #749 asks for the readings below. They pay the row that `223-every-start-calls-the-connections-writer-outside-the-build-o.md`
owes ahead of a deployment, with the stand-ins named at the end, and read the spool's log beside it. They change no code. The programs
of the runs and their output stand outside the repository, with the deployment's own files.

## The ground

- **The build.** The commit `09fe431d6ab7` of the default branch, by `cargo build --release --locked -p tod --features agent`.
  Its sha256 is `f3e5e95d9c328356c2324c907182b52a43a225b33bebbba2601878223df4cf13`. It ran with no agent configuration, under a unit
  with the deployed unit's restart policy, `KillMode`, `TimeoutStopSec`, `LimitCORE` and `MemoryMax`.
- **The hosts.** The service ran on a scratch host made from the image of a deployed host by its id. A second host sent the posts
  and kept each answer, so no fault on the first could take a line of the record.
- **The volume.** A scratch volume of the deployed kind and size. Its parameters and the options of its mount read `isize=512 agcount=26 agsize=1047168
  sectsz=4096 attr=2 projid32bit=1 crc=1 finobt=1 sparse=1 rmapbt=0 reflink=1 bigtime=1 inobtcount=1 nrext64=0 exchange=0`, data `bsize=4096
  blocks=26211579 imaxpct=25 sunit=128 swidth=128`, naming `bsize=16384 ascii-ci=0 ftype=1 parent=0`, log internal `bsize=4096 blocks=16384 version=2
  sectsz=4096 sunit=4 lazy-count=1`, no realtime part, and `xfs rw,seclabel,noatime,inode64,logbufs=8,logbsize=32k,sunit=1024,swidth=1024,noquota 0 0`.
- **The deployed hosts.** One deployed host of each of the two regions was read on 2 January 2027. Both gave the kernel
  `6.18.65-135.196.amzn2023.aarch64`, these parameters, these options and this unit, and the scratch host gave the same kernel.
  There the data directory stands on the root file system. The scratch volume stands in for it in kind and form and not in place.
- **The disk's cache.** Both read `write through` at `queue/write_cache`, as the scratch host does. On such a queue the kernel ends a
  flush with no act at the device and takes the forced-write flag off a write (`submit_bio_noacct`, `block/blk-core.c` of Linux 6.18).
  That the volume keeps each write that has ended is an inference from this report. No run took the volume's own power.

**Road A** takes the host's memory, by two acts: the kernel's immediate restart by its `sysrq` word `b`, which writes back and unmounts
nothing, or `stop-instances` with `--skip-os-shutdown` from outside, which asks for no shutdown, and a new start with the same volume.

**Road B** loses what no flush covered. The root stood on the device-mapper target `log-writes` over a loop device, which reports
`write back`, and held 300 drained posts ahead of the record. Then the posts went one at a time with a mark behind each answer, and the
record of the writes was played back to each mark and to each flush between two marks, from one copy of the device made ahead of the
record. Each image was a copy of its own, so no judge wrote to another's. It counts the 300 and the posts up to its last mark as
answered and the next one as unknown. Road B is stricter than what the deployed disk reports.

**The judge** ran behind each loss and ahead of any other post: the mount, the start by the unit, the drain and the stop. A post is
*kept* where its id has one event, one task and one payload, whose bytes are read from the blob store by key and hash to the record's
digest. It is *lost* with no event, *doubled* with more than one, and *damaged* where the payload is absent or its bytes differ. A post
with no answer is *unknown* and is promised nothing. On the landed build each answered post was kept, so none lacked its one task. How often a post was handled was
read from the store alone. `tod check` ran beside the judge on road A, and on the landed build it named no id as absent. On road B it ran on each image of one stretch
of each build, ahead of the image's start, over the posts answered by then. A word of `tod check` is no proof of the bytes: the judge alone read and hashed them.

## The readings

On the landed build the host was lost 34 times on road A, and no post that was answered 202 was lost, doubled or damaged. No mount, start or drain behind
a loss failed. Thirteen runs more ended ahead of a loss, since a program of theirs or the place of the failure was not as it had to be. They stand in no
row: eleven were not judged, and the judge read every post kept in the other two. The kernel's log was emptied ahead of each run with a failed sync.

| Road A, one loss of the host a run, none in the long log's control | Runs | Answers of 202 at the loss | Lost, doubled, damaged | Unknown | Starts refused |
|---|---|---|---|---|---|
| Steady load, 250 posts a second, the loss 1 s behind an answer | 3 | 2,757 in each | 0, 0, 0 | 1,744 in each | 0 |
| Steady load, 50 posts a second over 19 minutes | 1 | 56,959 | 0, 0, 0 | 47 | 0 |
| Steady load, 50 posts a second, the host stopped from outside | 3 | 10,178, 6,189, 6,131 | 0, 0, 0 | 47 in each | 0 |
| A failed sync of the blob store's root, a restart, 50 answers more | 2 | 851, 851 | 0, 0, 0 | 0, 0 | 0 |
| its control, the runbook's copy ahead of the restart | 2 | 851, 851 | 0, 0, 0 | 0, 0 | 0 |
| A failed range sync of a compartment's main file, a restart, 50 answers more | 2 | 572, 802 | 0, 0, 0 | 4, 4 | 0 |
| its control | 2 | 572, 802 | 0, 0, 0 | 4, 4 | 0 |
| A failed `fsync` of that file at the end of a long copy, a new mount, a start, 50 answers more | 2 | 351, 351 | 0, 0, 0 | 0, 0 | 0 |
| its control, the same schedule with no write refused | 2 | 351, 351 | 0, 0, 0 | 0, 0 | 0 |
| A failed `fdatasync` of that file behind a short copy, a restart, 50 answers more | 2 | 352, 352 | 0, 0, 0 | 4, 4 | 0 |
| its control, the same schedule with no write refused | 2 | 356, 356 | 0, 0, 0 | 0, 0 | 0 |
| A failed sync of a compartment's log, a restart, 50 answers more | 2 | 419, 420 | 0, 0, 0 | 158, 153 | 0 |
| its control | 2 | 420, 419 | 0, 0, 0 | 148, 157 | 0 |
| A failed sync of the spool's log, a restart, 50 answers more | 2 | 1,253, 1,253 | 0, 0, 0 | 294, 312 | 0 |
| its control | 2 | 1,253, 1,253 | 0, 0, 0 | 227, 229 | 0 |
| A start that writes a compartment's long log again, the loss inside that write | 3 | 501, 501, 503 | 0, 0, 0 | 27, 26, 26 | 0 |
| its control, the same start with no loss | 1 | 504 | 0, 0, 0 | 25 | 0 |
| **The planted build,** 250 posts a second | 4 | 2,757, 2,758, 2,758, 2,758 | 2 with no event in each, 0, 0 | 1,744, 1,743, 1,743, 1,743 | 4 of 4 |

| Road B | Posts behind the 300 | Images | Images with a lost, doubled, damaged post | Starts refused |
|---|---|---|---|---|
| The landed build, four stretches | 125 in each | 1,159, 1,158, 1,158, 1,159 | 0, 0, 0 | 0 |
| **The planted build,** two stretches | 30 in each | 256, 256 | 59 in each with one post that has no event, 0, 0 | 247, 247 |

- **The planted build** commits in the spool with `synchronous` at 0, which is `OFF`, as its running handle printed. Its starts on road A were
  refused with `the main file and its log are not of one life`, and those of the 59 images by the spool too, in the second stretch with `the
  stored cursor <n> stands past the last position <m>`. So both roads tell the two builds apart.
- **The spool's files behind a refused start** were read in two runs on road A and in the second stretch, by the landed readers of its rows and
  payloads, and as bytes for 32 of each 512 bytes of a post's own text. The two posts with no event in each run, and the one in each of 59 images,
  stood in none of them, by no reader and with no such piece. The spool drops a row once its event stands, and the row's bytes can stay in a file. The answered posts of
  the 247 refused images come to 77,901, a sum over images and no count of posts: every piece stood in the files for 28,899 of them, a part for 2,717 and none for 46,285.
- **`tod check` on road B** left each file's name, size and time as they were. Over the landed build's fourth stretch it said `records=whole` at status 0
  on 291 images. On 868 it ended at status 1 and named the last answered post alone, `open` on 498, `spooled` on 236 and `unbound` on 134, and each
  start then handled that post. It named none `absent`. Over the planted build's second stretch it said `whole` on the 9 images whose starts came up and
  `class=position` on the 247 whose starts were refused. So on no image did its answer differ from what the start found.
- **Each failed sync is the named file's.** A trace of the service gave the call: `fsync` of `blobs`, `fdatasync` of each log, and at the
  main file `sync_file_range` of its first 256 KiB, the `fsync` that ends a long copy, or the engine's `fdatasync` behind a short one. No
  other file's sync had failed ahead of it. At the three files the service ended at status 1 with its line: `copy the compartment's log
  failed: I/O error` at the main file (code 5, at the engine's sync 1034), `commit the payload failed: I/O error, code 1034` at its log,
  `the spool's handle is dead` at the spool's. With no copy the unit started it again 5 s later. At the root and at the end of a long copy
  the file system shut down with the call, and the volume was mounted anew ahead of the start, at the root in both arms as entry 223 has it.
- **Two calls were given a write,** since a sync with nothing to write cannot fail. A tracer held the sync of `blobs` and the one that ends a long
  copy for 4 s, new times were set on the file, and writes were refused at the file system's own log. With no hold the second took 5 µs in 4 of the 11 traced
  copies, 6 µs in 6 and 1.0 ms in one, behind seven ranges of 0.9 ms or more. The runs show what the service does there, not how often such a call fails, nor what becomes of a new name.
- **The spool's log.** The post whose own sync failed was answered 503, and so was each post behind it that was answered ahead of the
  restart. In the two runs with no copy each of the 1,203 posts answered 202 ahead of the failure had a passed sync of its own, joined
  by its connection's port. No post whose own sync failed was answered 202, and no post answered 503 stood in the store at the end.
- **The start behind such a failure** wrote the spool's log again, 3.6 MB in five writes, synced it, copied it and synced the main
  file, all ahead of the first connection that it took. A trace of one restart by the unit shows it, in a run of its own with no loss.
- **On road B** each image behind a mark held exactly the posts up to it. Each of the first three stretches held two whole copies and restarts of the
  spool's log, three of the record store's and two of a compartment's, each with an image between the flush of the main file and the restart of the
  log. No stretch read a log's length, so none shows a log cut short.
- **A start that writes a long log again** (entry 682). A clean stop inside a load of large posts left 202,326, 200,443 and 201,054 frames, none copied.
  All three losses fell inside the rewrite: its writes were made, its sync had not ended, and the device had taken 26, 51 and 75 percent of the log's
  sectors. Three runs show no promise of a sector. Amazon's page (https://docs.aws.amazon.com/AWSEC2/latest/UserGuide/storage-twp.html) has "data is
  written to storage in all-or-nothing write transactions", under requirements that no run held these writes against.
- **A second run of one task.** A task whose run had begun at the loss was run again behind it, and its event was bound once. One such
  task stood in 5 runs of road A and in 507 of the 4,634 images of the landed build: 131, 125, 125 and 126 of its four stretches.

**A sync that waits while the file system shuts down.** In each of 20 runs `fdatasync` was seen waiting in the kernel twice, 500 ms
apart. Then the device failed, whole or at the file system's own log alone, the kernel said that the file system shut down, and the call
answered `EIO`. None answered 0. Behind a new mount the bytes of a write that made the file longer were absent in 10 of 10, at the old
length. Those of a write over synced bytes were absent in 5 of 5 where the whole device failed, and whole in 5 of 5 where the log alone did.

**What an operator meets behind a failed write-back,** from the six controls at a file that laid the copy:

- The first copy's flush ended in an I/O error in each, though its session was opened behind the failure. The next one passed.
- At the spool's log and at the main file's first range the read back of that next copy named the file as different, in 4 of 4, and at a compartment's log
  it did not, in 2 of 2. The kernel's cache held bytes that the volume did not, and a copy by shared blocks holds the volume's. Behind
  `sync && echo 1 > /proc/sys/vm/drop_caches` the same copy read equal, in 4 of 4, and the service started from it held every post answered
  202. `docs/runbook/a-copy-of-the-data-directory.md` said to take the copy again. It now says this act for those two failures, and at every other one to keep the copy and stop.

## What the runs do not show

- **A rate.** Each loss of the host is one trial, and the posts of one run are not independent of each other. Were each loss alike, 0 of
  34 with a lost post would still leave a chance of up to 9 in 100 for the next one, at a confidence of 95 percent.
- **A loss of the volume's own power,** a device that tears a sector, or one that loses a write it has taken, which entry 223 holds.
- **Another kind of host or volume,** the deployed root file system, a service configured for the agent, and a root of the size that
  a year makes: the largest here held 56,959 posts. No run stood in the second region.
- **Another build.** A later build takes these readings over where nothing between an accepted post and its recovery changed: the spool, the
  blob store, the record store's commits and checkpoints, the intake's take-in and the start, the engine and its settings, and the volume's
  kind and parameters. Otherwise items 1 and 2 of issue #749 run again for it. A change of the host's kernel asks for every row again.

## The part of entry 223 that is paid

> **What it owes.** A device row ahead of the first deployment's act, in this ticket's chaos stage: on the deployment's own
> XFS volume, kernel and mount options, under the unit's restart with no copy, a real write-back failure at each of the three
> syncs, a power loss behind the restart, and the image judged by key. A row that differs from the control with the copy
> brings this entry back to the decision panel. The operator's copy stays the runbook's act. Its sign is the unit's journal
> line with the blob fault's text.

That row of `223-every-start-calls-the-connections-writer-outside-the-build-o.md` is paid for this build, twice each, at the root, at the log and at the
three calls that sync the main file, with the restart, the loss and the judge by key. The controls of the last two lay no copy and refuse no write. No row
differs from its control in a lost, doubled or damaged post, so nothing brings that entry back to the panel. Three words are met by a stand-in: the volume
has the deployment's form and is not its own, it kept its power, and at the root and at the end of a long copy the start came behind a new mount.

## Sentences that say less than the readings

- `219-the-four-endpoints-what-each-answer-promises-and-the-sender.md`: "The increment claims nothing for a power cut, as
  `216-the-limits-of-the-service-and-its-loop.md` states." For a loss of the host's memory on the ground above an answer 202 holds. So read
  entries 635 and 304, `216-the-layout-under-var-tod-and-a-set-up-that-one-rename-comple.md` and `539-a-start-cuts-a-torn-last-line-of-the-sink.md`,
  which repeat it. Their limits on the sender's record and on the sink's lines stand.
- `216-the-limits-of-the-service-and-its-loop.md`: "This increment claims nothing for a power cut, and the entries of `var` and
  `var/tod` are not synced." The second half stands, though both names of a first start stood behind the loss in each run of road A.
- `294-the-first-use-writes-the-log-again-before-it-copies-a-frame.md` on that second write: "No run cut power during it." Three runs
  above took the host's memory during it, over a compartment's log, and the volume kept its power. So the run that entry 682 calls owed
  is made for that loss alone, and limit 1 of entry 294, a torn sector, stands. Entries 293 and 295 stand for the other two stores' logs.
