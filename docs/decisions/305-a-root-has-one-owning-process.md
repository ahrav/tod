# A root has one owning process
Area: Service

Two locks give a root one owning process: the service's lock on `var/tod` and the lease on the data directory, the
directory that holds `records/`, `blobs/`, `spool/` and `sink.jsonl`. Each is a value of `stores::lock`, which
resolves the directory it is given, opens it for reading by the path `<dir>/.`, so that a regular file or a named
pipe at the name answers the open's error at once, and takes an exclusive advisory lock on that open through
`File::try_lock`, which is `flock(2)` with `LOCK_EX | LOCK_NB` on Linux, with no wait. It answers a `stores::Lock`;
`Unlocked::Held` where another open of the directory holds the lock, a second ask inside one process among them; or
`Unlocked::Failed` with the kind of the error of the resolve, the open or the lock call. The lock stays with the
directory's inode, so it holds across a rename of the directory and whatever path a second process comes by, and the
system releases it when it releases that open file description, which a descriptor that a forked child inherits or
an instant's kernel reference to the open can delay past this process's close. The standard library opens the directory
close-on-exec, so a child that the process starts holds the lock only between its fork and its exec; a holder killed
in that instant leaves the lock held until the child's exec or end. No lock stands on a file of an engine: a close
of any descriptor of an engine's file drops the process's record locks on that file, which are the engine's own.
`stores::create` and `stores::open` take no lock.

**The service's lock.** `serve::wire::wire` takes the lock on `var/tod` behind the making of `var` and `var/tod` and
ahead of the health file's first write, and keeps it as the last field of the wired value, `Wired::lock`, so it
drops behind the opened handles, their lease and the health file's last write. The health file's writer removes a
stale temporary file, writes a new one and renames it, all behind the lock, so no start publishes another start's
temporary file and the health file has one writer. Where another process holds the lock, the start writes nothing
under the root behind the making of `var` and `var/tod`, which can have made either directory or restored its mode,
prints `tod serve: another process holds the root` on standard error, and the entry answers status 1, as it does for
every start that does not wire. So a second start is refused beside a live service on a standing data directory and
beside a first start that is still building. An error of that lock that is no held lock ends the start as a failed
making of `var/tod` ends it: status 1, no line, no health file. The lock is the wiring's and not the set-up's, since
inside the set-up it would stand behind the write of `starting`.

**The lease in the set-up.** `setup::set_up` reads the kind of `data` without following a link. A directory takes
the lease ahead of its open, so ahead of every check and of every adapter's open of the data directory; a missing
name builds; and every other entry, a link or a regular file among them, ends the set-up with `stores` before any
lock, since a link's target can be another root's data directory. A command's `<root>` follows a final link, as the
limits below state, since the command's name for its root is the operator's. Where `data` does not stand, the build
takes the lease on its staging directory directly behind the directory's making, ahead of the sink and of every
store, and keeps it across the drop of the build's handles, the rename to `data` and the open, so from the rename
on a command finds `data` standing and held, and, where the staging and data names stay in place, the builder opens
no store of a directory whose lease it does not hold. The
lease is the last field of the set-up's opened value, `Opened::lease`, and drops behind its four handles; every
caller of the set-up gets it with no line of its own. A lease that another process holds ends the set-up with the
reason `stores`, as a `data` that does not open does. Through the entry that is a start beside a running command,
since a second service never reaches the set-up: it writes `starting` and then `unhealthy` with `stores`, ends at
status 1, opens no store, and a later start of the unit takes the lease where no other process holds it by then;
the stores' checks still decide whether that start reads `healthy`. The set-up never waits
for the lease.

**The four commands.** Behind the parse and ahead of the open of the stores, `main` takes the lease on the command's
`<root>`, the directory it is given and no directory above it. Held: the command opens no store, prints `tod <word>:
the service holds the root` on standard error and nothing on standard output, and ends at status 3, `Exit::Held`.
Any other error of the lease, as for a root that does not exist, is no directory or cannot be opened for reading,
reads as the refused open it was: `tod <word>: the stores did not open`, status 1. Free: the command runs as before,
and the lease drops behind the command's ports. Status 3 is the binary's one status for "another process holds this
root"; statuses 0, 1 and 2 keep their meanings. The line says "the service" also where the holder is another
command, since the lease tells the two apart by nothing. A later ticket under #209 forwards a command on a held root
to the owning process and replaces the held arm; until it lands the line above is what a command on a held root
prints.

**Normal shutdown.** Rust drops an intact struct's fields in declaration order. `Opened` drops its four handles
before `lease`; `Wired` drops `opened` before `lock`. A caller that clones a handle keeps `Opened` alive until
the clone drops. A caller that moves a handle out keeps the lease until the moved handle closes.

The wildcard `_` neither binds nor moves a field. In `let Opened { lease: _, .. } = opened;`, the named `opened`
still owns its lease after the statement. If the initializer instead produces a temporary `Opened` in that same
pattern, the temporary drops with its lease at the end of the statement. Fields moved into local bindings in one
pattern drop in reverse binding order. In `main`, `_lease` is a named binding: it owns the lease for the successful
match arm, and the command's `ports` drops before the arm releases it. A wildcard there would leave the lease in
the match scrutinee, which lives through the arm. On a failed store open, `leased` drops the lease before
`main` writes its line. Three
groups of cases (a second start, two first starts and a command held inside its run) see from outside that each lock
stands for its holder's life. The order of the last drops rests on the declaration order and on the rustdoc of both
values, which states it, and on Linux the case
`the_wired_value_closes_its_stores_then_the_lease_then_the_service_s_lock`, the release of the second start's
holder and the control of the four commands' case watch the closes of an intact value's handles, its lease and the
service's lock in that order. The loads, the drills and the cases that set a root up twice in one process drop the first
value before the second set-up, which takes the lease again; one process holds one wired value of a root at a time.
The cases take their locks in the test process and run one case to a process, as `cargo nextest` runs them; in a
process that runs cases on threads, a sibling case's child holds a copy of a lock from its fork to its exec.

**Process death.** `SIGKILL` bypasses Rust drop order. Linux releases the process's record locks on an engine file
when it closes a descriptor for that file. It releases the directory lease on final release of the directory's
open file description. On the Linux `v6.18` exit path, when the exiting task drops the last reference in
`close_files`, final release runs as task work after the descriptor table closes (`exit_files` precedes
`exit_task_work` in `do_exit`). In that case the engine record locks are gone before the successor takes the lease.

Another task can hold the last reference, for example through an inherited descriptor or while reading the
holder's `/proc/<pid>/fdinfo` entry for the lease. If it releases that reference after the exiting holder
closes its directory descriptor but before the holder closes an engine
descriptor, a successor can acquire the lease while an engine record lock still stands. Lease acquisition alone
therefore cannot guarantee Scope 5's ordering during exit or that the successor's first connection rebuilds the
index. The kill case waits for the holder's exit before it runs the next command and starts the service. It also
checks that a command is refused while the holder is stopped by `SIGSTOP`. It does not exercise takeover during
exit or establish data loss in that interval.

**A stopped root.** On a root whose lease is free each command runs as before, and every landed case of the four
commands passes unedited, since no case runs a command beside a process that holds this lease. A `pause` that the
binary commits on a stopped service's data directory stands at the next start: the loop's step function reads the
store's pause first, so the next arrival is stored and stays unbound until a `resume`. The package's own
`stores::open` and `stores::create` take no lease, so the cases that open a root's stores in the test process beside
a live entry, the benches and the stores' own cases run as they did.

**Beside the listener.** With #217 the wiring binds the listener behind the set-up's open, so behind both locks: a
second start and a start beside a held data directory bind nothing, and the wired value holds the listener ahead
of the service's lock, which stays its last field. Where this entry says that a start whose parts open reads
`healthy`, such a start reads `unhealthy` with the reason `gate` until #218 hands the gate a trust anchor, and the
cases read that state through the support's `gate()`. A refused start reads alike on both: nothing written and
status 1 beside a held `var/tod`, `unhealthy` with `stores` and status 1 beside a held data directory.

**The limit.** The lease binds the programs of this repository that open a root through the package `tod`'s two
roads: the set-up, which the entry, the loads and the drills run, and the binary's four commands. It is advisory. A
program that opens an engine's file by its path, that calls an adapter's own `open` or `stores::open` and
`stores::create` itself, or that appends to a spool through a handle of its own, passes it by; the benches and the
stores' cases do so on roots of their own. The service's lock is the wiring's: a caller of the set-up that does not
go through the wiring, as the loads and the drills on their private directories, takes the lease and no lock of
`var/tod`, so two such first builds over one directory would each build under a lease of their own and meet at the
rename, of which one wins. A start that meets a running command ends `unhealthy` with `stores` and is retried by the
unit alone; a command that stands still inside its run, because its standard output is not read or a stop signal
holds it, keeps the lease, and each start ends so until the command ends, with a health file that reads `stores` for
a root whose stores are sound. A command locks the directory it is given, a root or not: given `var/tod` or a
spool's directory it meets the lock that stands there, and on a stopped root it holds that lock for the time of its
refused open. Each lock stands on the directory that its name named when the lock was asked for, and every open that
follows goes by the name. A person or a program that renames, removes or replaces `var/tod`, the staging directory
or the data directory
under a live holder, or between a process's ask and its open, leaves the name on a directory that no process holds:
a second start then builds beside the first and the first writes its health file by the name, and a command runs on
stores that the service does not serve. A staging directory replaced between its making and the set-up's rename, or a
`data` replaced between the lease and the open, leaves the service serving stores whose lease is free, and a command
can open those same stores beside it. The operator keeps `var`, `var/tod`, the staging directory from its making to
the set-up's rename, and the data directory in place while a
process holds them, as the module doc of `stores` asks for the root and the directories above it.

The rename's window is one such place. The set-up reads that `data` does not stand and later renames its staging
directory to `data`, and a rename replaces an empty directory at its target. No program of the binary can put a
directory there in between: a second service is refused at the service's lock, and a command makes nothing. A
program that takes no lock can. The rename then replaces that directory, and a command that took its lease on the
replaced directory ahead of the rename opens, by the name, the stores that the builder holds; the start reads
`healthy` over the staging directory's inode, and nothing stored is lost. A rename that fails where its target
stands needs a system-call binding, which the service's modules take from no crate
(`216-the-service-reaches-no-child-process-runner.md`), and it trades the window for a root whose every start ends
`unhealthy` with `stores` until a person removes the empty directory. The plain rename stays, with this limit: a
program that takes no lock can still install the directory.

Further limits. The lease's open needs the root readable by its user, where the open of the stores needs it
searchable alone; the service's data directory is checked for the owner's three bits, so this reaches a hand-made
root only. A root that is a link to a directory gives a lease on the target: where another process holds the target,
a command ends at status 3, and otherwise the stores' open refuses the link as before. Locks of this kind hold on a
local file system; the first deployment's stores stand on one. The locks say nothing of a process on another host:
each region's host holds its own stores. The lease stands on the data directory's inode, so a store directory
below it that is a mount of another root's store directory shares that other root's stores under a second lease;
the operator keeps each store directory a plain child of its own data directory. A mount of one engine's file, or a
second name of an engine's main file in another root, shares that file under a second lease as well; the set-up
refuses a main file with a second name, the four commands open the stores as before, and the operator keeps each
engine file a plain file of its own store directory. Any process that can search the path to a directory and open
it for reading can hold its lock. A `var/tod` whose bits give read to a group or to others is refused since issue
304 by `Layout::make`, which the wiring runs ahead of its attempt at the service's lock
(`304-a-start-refuses-four-states-of-a-root-and-the-set-up-s-syncs.md`): each start there ends at status 1 with no
line and no write of the health file. A command's `<root>` that a group or others can read lets another account
hold its lock, and each command there ends at status 3.

**Why the directory, why there, and why two locks.** The lease stands on the data directory itself and on no file of
its own. A lock file would be one more name that a command creates in every root it is given, `status` among them,
also in a root that it cannot write and in a directory that is no root; it would need its kind and its owner judged
without following a link; the build would have to make it and the reopen to list it; and four landed assertions that
name the entries of a data directory, with the cases' own removal of a root by its names, would change. The
directory's lock rides the staging directory's inode through the rename with no second step, and the spool's adapter
already holds its own directory so. Against it: the lock has no name in a listing, so a person reads it in the
system's lock table. The lease stands on no file of an engine, since a close of any descriptor of such a file drops
the process's record locks on it, which the engine holds. It is taken in the set-up and in `main` and not inside
`stores::open` and `stores::create`, which have many direct callers on roots of their own (the benches, the mix, the
stores' cases), some of which open one root twice in one process. The service also locks `var/tod`, since the lease
alone leaves two first starts that lease two staging directories and never meet: one rename wins, and the loser
writes `unhealthy` over the live holder's health file. That lock stands ahead of the health file's first write,
since a second start that wrote `starting` or `unhealthy` would replace the health file of a live service, which
rewrites its file on a change of state alone. A second start ends at status 1, as every start that does not wire, so
the entry's statuses stay three and a supervisor treats the two alike; a command on a held root ends at 3, so a
person and a program tell "another process holds this root" from a failed command (1) and a refused line (2). A
command does not wait for the lease: a wait would hold an operator's command for the life of a service, and a
bounded wait would sleep; the endpoint (#219) is a held root's road.

**The ground.** A process killed inside the engine's restart of its log's header, beside a live peer in another
process, leaves a stale count of copied frames that a later checkpoint takes as copied; with one process on a store,
the next connection rebuilds the index and loses nothing. In a run outside this repository 540 of 1,111 acknowledged
records were missing with a live peer and none without one, and of the binary's commands beside a live service
`pause` ended at status 0 in 6,255 of 6,271 runs and `resume` in 6,251 of 6,262.

**The sentences this decision narrows or ends.** Each is quoted with what replaces it; the specification's body and
every landed entry keep their bytes.

- Story 4 of #209: "As an operator, I want `status`, `pause`, `resume` and `cancel` through the endpoint and the
  binary, a pause that no worker claims past, and the id of a task that keeps restarting, so that I can stop it."
  The clause "through ... the binary" holds where the root's lease is free. On a root that a live process holds, the
  binary's command opens no store and ends at status 3. The endpoint (#219) is the road on a held root; a later
  ticket under #209, written once #218 and #219 have code, forwards the binary's command to the owning process.
- The limit of `216-the-limits-of-the-service-and-its-loop.md`, "A second process over one root is unguarded (CQ-17
  of the catalog of `tod serve`).", which #216 and #223 repeat among their stated limits: it ends for the service's
  set-up and the four commands, and stands, as the limit above states it, for every other opener.
- The record SV-25's "`starting` first, ahead of any other path and any read of a reference": the service's lock on
  `var/tod` comes first, and a start that finds it held writes no health file.
- The record SV-05's "at the stop point before the rename the process holds no descriptor under the set-up
  directory": the process holds there the lease's descriptor of the set-up directory itself and, through the entry,
  the descriptor of `var/tod` that bears the service's lock, and no other under `var/tod`.
- The record EP-8's "the lines equal the binary's command on `var/tod/data` of the root over one reading of the
  store's clock": the binary's command on the data directory of a live service prints the held line at status 3, and
  the comparison is with the command on the stopped root.
- #209's "The start settles in one state of a closed table, which the catalog holds": the table gains two rows, a
  root whose service's lock another process holds (no write under the root, one line, status 1), and a data
  directory whose lease another process holds (`unhealthy` with `stores`, status 1).
- `71-the-command-line-its-exit-statuses-and-its-lines.md` gives three statuses as the whole set, from "Exit 0: the
  command ran, whatever states it printed." to "Exit 2: usage, with nothing on standard output and the usage line on
  standard error". Exit 3 joins them: another process holds the command's root, with one line on standard error,
  `tod <word>: the service holds the root`, and nothing on standard output. A root whose lease cannot be taken for
  another reason reads as "the stores did not open" at exit 1.
- `220-the-sentences-of-decision-71-that-the-command-load-ends.md`: "An operator line takes the path that sentence
  names", the sentence "`main` parses the command line, opens the two stores through `stores::open`, builds `Ports`
  over them with the core's in-memory clock, entropy, intake and destination, calls `operator::run` and converts its
  `Exit` once". An operator line opens its root directory to try the lease before opening the stores. On contention
  it closes the directory descriptor, opens no store and converts `Exit::Held`.
- `216-the-service-s-entry-is-library-code-of-the-package-tod.md`: "It makes `var` and `var/tod` ahead of the
  `starting` write, since the health file stands in `var/tod`; a root where they cannot be made ends the start at
  status 1 with no file written." Between the making and the `starting` write the start takes the service's lock,
  and a start that finds it held also ends at status 1 with no file written, with its one line on standard error.
  Its statuses' "1 for a start that ends `unhealthy` or a write of the health file that fails" gains that start,
  which writes no `unhealthy`.
- `216-the-layout-under-var-tod-and-a-set-up-that-one-rename-comple.md`: "The name `data` alone decides what a start
  does." The service's lock on `var/tod` decides first; the kind of `data`, read without following a link, decides
  next, so a directory takes the lease, a missing name builds and every other entry ends the set-up with `stores`; and
  on a standing directory the lease decides whether the start opens the stores. The build's "a drop of every handle"
  keeps the lease's descriptor of the staging directory, which the rename carries to `data`.
  Both "every start syncs `var/tod` itself, which holds the entry `data`." and "Every start then syncs `var/tod` and
  opens `data`." apply to starts that reach `setup::open` with the data lease. That function syncs `var/tod` before
  it checks and opens the stores. A start refused at either lock returns before that sync.
- `304-a-start-refuses-four-states-of-a-root-and-the-set-up-s-syncs.md`, "then on a root with no `data` the file
  system of `var/tod`": behind `Layout::make` the set-up reads the kind of `data`, so a directory takes the lease
  there and a missing name goes on to the file system of `var/tod`. Its sentence on the sync reads: "The set-up's
  three syncs of its own run through `HostFns::sync`, whose host form is `File::sync_all`: the sink's file and then
  the staging directory, behind the sink's making and ahead of the stop point that follows it, so ahead of the
  rename, each of which ends a failed start with `sink`; and `var/tod` at the head of the open, behind the rename
  on a first start and ahead of every check and every open of the data directory on every start, which ends a
  failed start with `stores`." This entry narrows the part on `var/tod` to a start that reaches `open`. There the
  read of the kind of the name `data` and the lease come first, the lease by an open of `data` or, on a first
  start, of the staging directory that the rename carries to `data`; then the sync of `var/tod`; then the checks of
  the reopen and the adapters' opens. A `data` that stands and is no directory is refused ahead of the sync.
