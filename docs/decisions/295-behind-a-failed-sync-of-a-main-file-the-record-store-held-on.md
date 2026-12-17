# Behind a failed sync of a main file the record store held on XFS, and ext4's default mount loses
Area: Workspace

This entry covers the record store, the blob store and the intake spool. It states what a run on a failing
device measured behind one failed sync of a store's main file inside a checkpoint, and the limit that follows for
all three stores: on ext4's default mount, one failed sync of a store's main file inside a checkpoint can lose the
store or acknowledged items, whichever connection runs the next checkpoint, a later open's among them. The first
deployment keeps each store's directory on XFS.

## The measurement

The runs used the sync-fault harness of the branch `tod/tod-1/outside/explore-store-sync-faults/bet-2` at commit
`eaddead1`, with device scripts that stand outside the repository.

- The set-up: kernel 6.18.65, one host; a file of 512 MB behind a loop device and a device-mapper device whose
  target is swapped for the error target around one sync call; ext4 or XFS with the defaults of `mkfs` and
  `mount`; a second process opens the store and writes; behind an unmount and a mount the store's own open reads
  every acknowledged item. No power is cut.
- On XFS, with the sync of a store's main file inside a checkpoint failing once, the record store held all 742
  acknowledged commits, the spool 329 of 329 items and the blob store 11 of 11 payloads, the last two in 2 runs
  each.
- On ext4, with the same call failing once and every call of the store answering `Ok`, the record store answered
  `Damaged` with the code 11 after the remount in 2 of 2 runs; the spool did not open in 1 of 1; the blob store
  lacked 5 of 11 payloads in 1 of 1. The loss needs one handle. The kernel logged that it failed to convert
  unwritten extents to written extents. In the record store's run the next complete checkpoint wrote the same
  pages again, its sync passed, and the pages were not on the disk. The stores of the prototype at commit
  `b0b93a92` of that branch, which run their own checkpoints, lost as well, 1 run each.
- What the loss needs, as measured: blocks that are new in the failed write, under ext4's default mount. A
  checkpoint that only overwrites blocks written earlier lost nothing, 2 of 2 runs; the losing workload lost
  nothing under `nodelalloc`, under `nodioread_nolock` and under `data=journal`, 1 run each. The cause is read
  from those runs and the kernel's message; the kernel's source was not read.
- What is unmeasured: another kernel; a mount option beyond those three; a power cut. The runs do not show that
  the same data writes failed on both file systems: the error target covered one sync call on each, and which
  writes of newly allocated blocks it failed is recorded for neither. XFS is the deployment's choice by these
  counts, and no run shows it immune to a failed write-back of new blocks.

## The second write of a log is no repair on ext4's default mount

The spool's first open writes its log again before its checkpoint copies a frame
(`295-the-first-open-writes-the-log-again-before-it-copies-a-frame.md`), and the record store's and the blob
store's tickets of the same rule do the same for their logs. On ext4 with its default mount that second write is
no repair. As the losing runs and the kernel's message read, a sync that passes behind a failed write-back of
newly allocated blocks leaves their extent unwritten, so the bytes written again read as zeros in the replayed
images below. The outside seat's recording on the branch
`tod/tod-1/outside/explore-store-sync-faults/bet-6` at commit `8fec4542` (its finding 14) read 136 of 414
power-loss images inside the first-use step as a record store that does not open, in the ruled form of the second
write and in the comparing form alike, and 0 of 189 on XFS. Each image is replayed from a recorded log of the
test device's writes, cut at a chosen point, and then mounted and opened; no power was cut, and the replay
models no torn sector and no device that drops a flush it acknowledged. Under the mount option `nodelalloc` the
outside rows read no loss in any image that mounts (382,885 images, two of which ext4 does not mount; the seat's
finding 19).
The first deployment stands on XFS alone, by the service's start check at every start, which a ticket under the
service's specification builds and which admits no ext4 mount, `nodelalloc` among them. By the same reading, a
repair on ext4 would need the bytes in blocks that no failed write-back touched, or a mount without delayed
allocation, which that check does not admit; these runs show neither to be necessary or sufficient. The mount rows
of the measurement above are one run each, and `nodioread_nolock`, which keeps delayed allocation, lost nothing in
its run, so these rows show no mount option to be a repair. No code of the stores reads a mount option.

## The sentences this narrows

- The spool's entry `161-every-checkpoint-a-handle-runs-copies-every-frame-or-none.md` 52 to 53: "After a failed
  sync of the main file the copied count stands, readers take those pages from the log, and the next complete
  checkpoint writes the same pages again and syncs them." On XFS the runs read every acknowledged item after a
  remount, with no power cut; on ext4's default mount that checkpoint's sync passed and the pages were not on the
  disk.
- The blob store's promise "on a local journaling filesystem whose file and directory syncs and device flushes
  are honoured" (`crates/tod-blob-fs/src/lib.rs` 19 to 20; `38-two-durability-modes.md` 7 to 8): behind a failed
  sync of a main file the runs read every payload after a remount on XFS, with no power cut, and lost payloads on
  ext4, whose default mount is a limit of the promise.

## What stands elsewhere

The first deployment keeps each store's directory on XFS by a check of the service's set-up, a ticket under the
service's specification. The repair, a store that keeps its log and runs no further checkpoint from the same
cached pages behind such a failure, in a form that outlasts the process, is later work, for a deployment or a
local-first use on ext4, or for a row that shows the loss on XFS.
