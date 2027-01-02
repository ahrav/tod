# Tod holders asks for a write lease on every file of a root at once
Area: Operator commands

`tod holders <root>` says whether a process has a file of a data directory open. `none` is the kernel's word for one
instant on a tree that nobody changes. It is a ground to copy or to move only with the unit stopped and every launcher held
off until the copy ends. The code is `crates/tod/src/serve/holders.rs`.

## Why a lease and no walk

A walk of `/proc` proves nothing. The list of open files of a process reads empty once its first thread has ended, while
another thread still writes. `fuser` reads that list. A mapping whose descriptor is closed and a descriptor on its way
through a socket stand in no list of open files. Linux grants a write lease on a file only while no other open
that can read or write it stands, by any of these ways. So the leases prove, and the walk only gives names.

## The word

1. **The two locks.** It asks for the lock of the directory above the root, where a start's lock stands, then for the root's
   own, each once by `stores::lock`. A lock that another open holds is *somebody*, and the word then asks for no lease. It
   holds both until every descriptor of the proof is closed, and lets them go ahead of the walk.
2. **The place.** The root stands on XFS, and the mount table of the process shows no mount point at or below it. A root that
   is itself a mount point is refused by this rule too.
3. **The leases.** It raises its soft limit of open files to the hard one and lists every entry by the bytes of its path. Each
   inode gets one lease by `tod_host_os::cache::sole`, under its first name, and the opened file has to be the listed one. It
   keeps every lease until all stand and then reads each back by `leased`. Behind that it lists again. Another entry, another
   inode or another time of modification of a directory is a name that came or went.
4. **The names.** It compares the device and the inode of each descriptor of each thread with the listed files, or with the
   one directory whose lock was held. A descriptor that can neither read nor write is passed by.

| Answer | Status | Lines on standard output |
|---|---|---|
| nobody | 0 | `tod holders: none` |
| somebody | 1 | `pid=<id> path=<path>` for each process found, or `unseen: <n> lists did not read` where none was; then `tod holders: held: <path>` |
| it cannot tell | 3 | `tod holders: unread: <path>: <what was wrong>` |

A wrong line of arguments reads the usage at status 2. Status 3 with no last line says that standard output failed. A byte
outside `0x20` to `0x7e` of a path stands as `\x` and two digits. The word writes no byte and makes no entry of the root.

## The limits

- A file that was removed or replaced while somebody had it open is no file of the root any more, and the word says nothing of
  it. A file that somebody moves into the root behind the listing was never leased.
- A process that only stands in the root, or that has a directory open without its lock, holds no file. Where a lock was held,
  each process that has that directory open is named, also one without the lock.
- The leases want the files' owner or root's rights and `/proc/sys/fs/leases-enable` at 1. Elsewhere, and off Linux, the word
  cannot tell. The second listing takes one more descriptor than the leases do.
- An open of a leased file waits until the word closes it or `/proc/sys/fs/lease-break-time` runs out, where the program
  waits, and is refused where it does not. A start or another word that comes while the locks stand is refused.
- A program that itself holds a write lease on one of the files gets that lease's signal when the word opens the file.
- `<n>` counts the lists of threads that the word's user may not read. Those of a running `tod serve` are among them for its own
  user, since a start ends its dumpable flag; root's rights read them. A `/proc` mounted with `hidepid=2` hides other users'
  processes from the count too. The walk reads the metadata of each open file, so a network filesystem that hangs can hold it.
