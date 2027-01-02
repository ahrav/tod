# Tod holders asks for a write lease on every file of a root at once
Area: Operator commands

`tod holders <root>` says whether another open or lock stands in conflict with a data directory. *Somebody* is a conflict that
a lock or a lease met; whoever it was can be gone by then. `none` is the kernel's word for one instant on a tree that nobody
changes. It is a ground to copy or to move only with the unit stopped and every launcher held off until the copy ends. The
code is `crates/tod/src/serve/holders.rs`.

## Why a lease and no walk

A walk of `/proc` proves nothing. The list of open files of a process reads empty once its first thread has ended, while
another thread still writes. `fuser` reads that list. A mapping whose descriptor is closed and a descriptor on its way
through a socket stand in no list of open files. Linux grants a write lease on a file only while no other open
that can read or write it stands, by any of these ways. So the leases prove, and the walk only gives names.

## The word

1. **The two locks.** It raises its soft limit of open files to the hard one first. Then it asks for the lock of the directory
   above the root, where a start's lock stands, ahead of any look for the last part of the path: a first start holds that lock
   before the root is there. It reaches the root through that locked directory and asks for its lock, each once by
   `stores::lock`. A lock that another open holds is *somebody*, and the word then asks for no lease. It holds both until every
   descriptor of the proof is closed, and lets them go ahead of the walk.
2. **The place.** The root's own name is no link. The locked directory stands on XFS, by its own device and by its name, and
   the mount table of the process shows no mount point at or below it, ahead of the listing and again behind the leases. A
   line of the table that is cut short is taken for one. A root that is itself a mount point is refused by this rule too.
   `/proc/sys/fs/leases-enable` reads 1, for an empty root too.
3. **The leases.** It lists every entry by the bytes of its path and opens each by `openat2` from the locked root, which follows
   no link and crosses no mount. Each inode gets one lease by `tod_host_os::cache::sole`, under its first name, which has to
   lead to the listed inode ahead of the lease, and the opened file has to be that one. A lease that is refused or lost is
   *somebody* where the name leads to the listed file still, else *cannot tell*. One that cannot be asked or read back is
   *cannot tell* too. Once all stand it reads each back by `leased` and asks for each a second time: on a processor with weakly
   ordered memory a kernel can miss a read-only open that meets an inode's first lease in the same moment. Then it lists again.
   Another entry, another inode or another time of a directory, its modification or its last change, reads *cannot tell*. So
   does an argument that leads no more to the two locked directories by the same mount. Last it reads each lease back again.
4. **The names.** It compares the device and the inode of each descriptor of each thread with the listed files, or with the
   one directory whose lock was held. A descriptor that can neither read nor write is passed by, and so is one whose `fdinfo`
   gives an inode number that is not looked for.

| Answer | Status | Lines on standard output |
|---|---|---|
| nobody | 0 | `tod holders: none` |
| somebody | 1 | `pid=<id> path=<path>` for each process found, or `unseen: <n> lists did not read` where none was; then `tod holders: held: <path>` |
| it cannot tell | 3 | `tod holders: unread: <path>: <what was wrong>` |

A wrong line of arguments reads the usage at status 2. Status 3 with no last line says that standard output failed. A byte
outside `0x20` to `0x7e` of a path stands as `\x` and two digits, and a backslash as two. The word itself writes no byte of
the root and makes no entry there; its output goes where its caller sends it.

## The limits

- Two listings tell what differs between them. A program can set a directory's time of modification back, and no call sets
  its time of last change. A kernel can stamp both by its tick, so the word lists a directory only where its last change lies
  below the time of that tick, which the kernel tells by `CLOCK_REALTIME_COARSE`: each later change then gets another time.
  Where it tells none, the word cannot tell. It looks again up to 100 times, at least 1 ms apart, which is longer than any
  tick. A directory that still changes then reads *cannot tell*, and so does one whose last change is ahead of the clock, as a
  clock set back ahead of the word leaves it. A clock that is set back while the word runs can give a later change the same
  time again, and that one is not told. So `none` stays a word on a tree that nobody changes.
- A descriptor that another process shares with the word is no other open, so no lease tells of it. The word starts no process.
- The lines with a process id are candidates: a process can close a descriptor and open another file under its number between
  the two reads of the walk.
- A file that was removed or replaced while somebody had it open is no file of the root any more, and the word says nothing of
  it. A file that somebody moves into the root behind the listing was never leased.
- A process that only stands in the root, or that has a directory open without its lock, holds no file. Where a lock was held,
  each process that has that directory open is named, also one without the lock.
- The leases want the files' owner or root's rights and `/proc/sys/fs/leases-enable` at 1, and `openat2` wants Linux 5.6.
  Elsewhere, and off Linux, the word cannot tell. Beside the leases it takes up to five descriptors of its own.
- An open of a leased file waits until the word closes it or `/proc/sys/fs/lease-break-time` runs out, where the program waits,
  and is refused where it does not. While the locks stand a start is refused and no other word opens the stores. The words
  `status`, `pause`, `resume` and `cancel` still ask the front that is named for the root, where one is.
- A program that itself holds a write lease on one of the files gets that lease's signal when the word opens the file.
- `<n>` counts each list of processes, threads or descriptors that did not read, and a list of descriptors once where one of
  them did not. What was gone by then does not count. Permission is one cause: a running `tod serve` ends its dumpable flag, so
  its own user cannot read its lists, and root's rights can. A `/proc` of another process namespace counts as one list, since
  its ids name other processes here. One with `hidepid=2` hides other users' processes from the count too. The walk reads the
  metadata of a file whose inode number is a listed one, so a network filesystem that hangs can hold it there.
