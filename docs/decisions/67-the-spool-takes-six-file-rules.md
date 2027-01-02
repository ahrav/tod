# The spool takes six file rules
Area: Intake spool

The spool's file `spool.db` takes the six rules that a criterion of the durable intake specification (issue
53) or its decision 2 observes, and the record store's further rules (the journal-mode, schema, engine-file and
file-length checks, the adoption of a caller's connection) wait for their evidence:

1. `create` stands apart from `open`: `create` refuses a path that exists, and `open` creates nothing.
2. The directory has mode 0700 and the file 0600 whatever the umask, and `open` refuses a group or other bit
   on either.
3. `open` takes its own file alone, by the application id `0x546F6449` and the layout number 1 in
   `user_version`, each a named refusal, read in one read transaction with the base before any statement
   that writes.
4. Every connection the crate opens sets a busy timeout of 5,000 ms and `synchronous=FULL` and reads the
   setting back, and `create` sets the write-ahead log.
5. An error value holds fixed text, a step's name and the engine's integer code alone: no path, delivery key,
   payload byte or engine message text.
6. A handle that meets an engine error other than a busy lock closes its connection and answers `Unavailable`
   from then on. It never retries a commit, and no other handle or process is stopped.

`OpenError` has seven reasons: `NowOutOfRange`, `PathExists`, `NoSpoolFile`, `ModeBits`,
`ApplicationId { found }`, `Layout { found, known }` (above or below this binary's) and `Failed { step, code }`
for every other engine or filesystem failure, the engine's "not a database", a file without a base row and a
base that `create` cannot write (one below 2^20 or no multiple of it) among them. `create` syncs the empty
file, switches to the write-ahead log, syncs the directory and the directory's parent, commits the layout and
then syncs the directory once more for the entries the layout's transaction made, so the spool's directory and
its file stand on synced directory entries before `open` can accept the spool; the sync of the parent is a step
of `create` and no rule of the
file. The directory's first sync also covers the engine's unlink of the rollback journal that the switch to
the write-ahead log used. One private constructor ends both `create` and `open`; it keeps the connection's
busy timeout and hooks, so the unit tests reach a short timeout, a commit count and a refused commit through
it. This order replaces the one this entry first recorded, the directory's and the parent's syncs after the
layout's commit, because a peer could open that spool and append to it before its directory entries were
synced.

`open` rejects two files before the engine opens them, so that the engine's first read cannot change a file
the spool refuses: an empty `spool.db` is `ApplicationId { found: 0 }`, since the engine would delete a log
beside a file of no pages, and a rollback journal beside `spool.db` is `Failed`, since the engine would replay
it into the file. A spool that `create` made never leaves a rollback journal once its layout has committed.
Both checks read names, and a name made after them reaches the engine unchecked.

The constructor holds the engine's close checkpoint off through its checks, so a refused file keeps its bytes
and the frames of a log that a killed writer left. Where `open` found neither log nor index beside the file,
`synchronous=FULL` read back, and the log reads absent or empty at the refusal, the close folds nothing and
removes the empty log and index that the check's read made, so the directory keeps its names; a metadata error
other than an absent name keeps the hold. The one-user boundary covers a peer's commit between that length read
and the close, which the close would fold. A refused file whose log holds frames keeps the hold, and the
engine's first read may create or rewrite its shared-memory index; the index is the engine's scratch, which
any reader rebuilds, and the refusal case compares `spool.db-shm` by name alone. `create` and `open` make the
path absolute and resolve the links of its parent before the engine sees it, keeping the spool directory's own
name: the compiled-in engine reads a name that starts with `file:` as a URI, and every connection opens with
the engine's no-follow flag, which refuses a link anywhere in the path it is given. A busy lock is the
engine's primary code 5; the locked code 6, which a private cache raises only for a conflict inside one
connection, closes the handle as other engine errors do. A refusal or busy answer that leaves its connection
inside a transaction, because the rollback failed, closes the handle too.

Durability rests on the engine's write-ahead log at `synchronous=FULL`, which `create` sets and no call of the
crate changes, on a local filesystem whose file and directory syncs reach stable storage, and on storage that
returns the bytes it was given: the layout holds no checksum of its own, and a page the engine reads through a
live log index or from the main file is not checked again. The kill cases observe a process crash alone, which
the page cache survives, so they pass without a sync; power loss, a sync the storage does not honor and an I/O
failure stay unobserved (issue 53, OQ4). The specification names one power-loss window even where storage
honors every sync: a killed producer can leave a commit in the log that was never synced, a kernel handle reads
that delivery and stores its cursor, and a power loss before the spool's next synced commit loses the commit,
so the next append takes the same position again and the kernel skips it. A log sync before a handle's first
read closes that window, and it waits on the specification's Deferred list. The journal-mode check
waits with the record store's other rules, so a file that another program moved to a rollback journal loses
the guarantee of a synced directory entry for the journal's unlink. The engine syncs the directory when it
creates a new log and ignores that sync's result; a checked sync there is a further rule that waits. A kill
inside `create` before its layout commits leaves a directory that `create` refuses as `PathExists` and that
`open` refuses (`NoSpoolFile`, `ApplicationId { found: 0 }` or `Failed`); a kill after that commit leaves a
spool that `open` accepts and producers may already have written to. No case kills inside `create`. The
operator removes such a directory only where `open` refuses it and no producer has had its path, and creates
the spool again. The spool sets no `auto_vacuum` and keeps the engine's default automatic checkpoint, which
runs in whichever commit crosses 1,000 log frames, a producer's `append` or the kernel's `ack`, so the file
keeps its largest backlog's pages. The engine reports no error of that checkpoint to the commit that ran it;
the commit's own frames are synced in the log before the checkpoint starts. The two burst benches time the
kernel's take-in alone and report no file size, so the producer's commit cost and the kept pages wait for a
measurement of append latency and file bytes before a checkpoint policy is set. The spool's byte bound is the
frame bound's cap on the main file, which "The frame bound stands at the engine's Unix index limit" derives:
`room` charges the file's whole page count against the bound, so past 268,386,270 pages, about 1.1 TB at
4,096-byte pages, every append answers `LOG_FULL`, and past 268,394,462 every advancing acknowledgement too, and
the operator sees `LOG_FULL` at every write. A budget for the main file's size belongs to the checkpoint policy
of the defect ticket over the three stores. A full disk is an engine error that closes the handle, and a drain on
a shared filesystem needs room for the record store's and blob store's growth beside the spool's high-water size.
