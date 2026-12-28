# A session of a real program runs in one unit behind four controls
Area: Sessions

`tod peer` hosts a session of a real program in one transient service of the service user's own manager, and in
nothing else. One function of `tod-sandbox-unit` spells that service, the unit, and `tod::peer::unit::SessionUnit`
starts it. Before the link inside binds a port or starts the program, the peer compares four namespace names (sections
2.4 and 2.6 of the companion of #533).

**The controls.** The four controls bind. The properties are what the unit hands the manager to meet them.

| # | What a process inside must not do | What the list holds for it |
|---|---|---|
| 1 | signal a process outside | the configured wrapper words; `ProtectControlGroups=yes` and `ReadOnlyPaths=/sys/fs/cgroup` |
| 2 | reach another session's port, the host's metadata endpoint or any network address | `PrivateNetwork=yes` with `PrivateUsers=yes` |
| 3 | read the data directory or another task's session directory | `ProtectSystem=strict`, `ProtectHome=tmpfs`, `InaccessiblePaths=` for the data directory, an empty read-only cover over the agent's directory and over `/run`, and a read-only bind of the one session directory, of Tod's binary and of each path of the program |
| 4 | write past its capped place | one `TemporaryFileSystem=<working place>:size=`, read-only covers over `/tmp`, `/var/tmp`, `/dev/shm` and `/dev/mqueue`, `PrivateIPC=yes` and `LimitCORE=0` |

The list also holds `NoNewPrivileges=yes`, `KeyringMode=private`, `WorkingDirectory=` at the working place,
`RuntimeMaxSec=` with `KillSignal=SIGKILL`, `MemoryMax=`, `TasksMax=` and `LimitCORE=0`. The run limit is the service's
run deadline, `serve::run::LIMITS`. The 4 GiB of memory, 256 tasks and 1 GiB of capped place are the constants
`MEMORY_MAX`, `TASKS_MAX` and `PLACE_MAX`: working figures with no measurement behind them, which the first deployment's
reading replaces. The capped place is memory too: its resident pages count against the unit's 4 GiB, so a full place
leaves about 3 GiB for the processes.

**Six words the companion's table does not list.** Each closes a gap that a review of this ticket found by reading the
manager's manual and the kernel's. None was tried on a manager. A property that a manager refuses keeps the unit from
starting, and the session then ends with no step.

- `PrivateIPC=yes`. A cover over `/dev/mqueue` hides a mount point, and a message queue or a System V segment needs no
  path. Without the property a program could leave memory on the host behind its unit's end, past the capped place, and
  read a segment of another session, since all sessions run as one user.
- `ReadOnlyPaths=/sys/fs/cgroup`. The manual of release 252 says of `ProtectControlGroups=`: "This option is only
  available for system services and is not supported for services running in per-user instances of the service manager."
  A process namespace does not stop a write to a control group's file, so a program could end the service's group or
  raise its own limits. The manual lists `ReadOnlyPaths=` for a user's manager with `PrivateUsers=`.
- `KillSignal=SIGKILL`. At the run limit the manager sends SIGTERM and waits, 90 s by its default, before SIGKILL. A
  program that ignores SIGTERM would run on for that time.
- `--description=<the unit's name>`. Without it the client gives the unit its command's words as a description, and the
  manager writes them to its log, the configured pairs among them.
- `LimitCORE=0`. A user's manager can give its units an unlimited core size. A process inside that crashes could then
  leave its memory image on the host's disk, past the capped place and behind the unit's end. The one value sets the
  soft limit and the hard one. The word leaves this open: the kernel does not enforce the limit where the core pattern
  is a pipe, so there the effect rests on the host's handler, and a handler can still write a journal entry with the
  crashed process's command line and environment, the configured pairs among them.
- `KeyringMode=private`. A service of a user's manager inherits the manager's session keyring by default, so a key that
  one session's program left there could outlive its unit and be found by a later session. Where the manager's join of a
  new session keyring succeeds, a session's program no longer holds the manager's session keyring, so a key left there
  by an earlier unit is not found through it. The word has three limits, which stand under "The limits".

**No property was probed for this decision.** No unit was started while it was built, and no case of the repository
starts one. The spelling was read against the manual alone. The host-run lines DH-2 to DH-5 of #533 show each control,
and they try neither a message queue nor a System V segment nor a control group's file; the ticket that runs them is
owed those three attempts. DH-5 is owed two more. A process inside the unit aborts and no core file of it stands on the
host, beside a control unit without `LimitCORE=0`. On a manager with a session keyring of its own, a key that one unit
adds to its session keyring is not found by the next unit, beside a control pair without `KeyringMode=private`. DH-2 is
owed one more too: a write to the service's `oom_score_adj` from inside, once as `/proc` stands and once behind an
attempt to unmount it. Where a line shows a control unmet, the list changes by a decision file.

**The unit's command** is `/usr/bin/env -i`, the wrapper words, `/usr/bin/env -i` once more, and then `tod link` with
the session's words. The companion's list also holds "the unit's pairs" behind `env -i`. This unit hands over none: the
link's own words carry the configured pairs, and the link gives them to the program alone. The first `env -i` clears the
environment that the wrapper gets, and the second one drops what the wrapper sets. So the link's environment is empty,
and neither a pair that is named like the test variable nor a wrapper that sets that variable can switch the check off
inside the unit. This holds for a wrapper that runs the words it is handed. A wrapper that starts another program, or
that changes those words, stays trusted configuration like the rest of the deployment's.

**The process table.** The wrapper has a duty beside the process namespace that it makes: it mounts a procfs of that
namespace. A wrapper that only unshares the process namespace, such as `unshare --pid --kill-child` with no
`--mount-proc`, starts no session. Behind one the four names differ and the host's process table stays in view, and a
program could then write the entries that the kernel guards by the file's owner alone, such as the `oom_score_adj` of
the service.

So a live link reads `/proc/self/status` ahead of its `names` frame. The `NStgid` line there holds one value where the
procfs belongs to the link's own process namespace, and one more for each level that this namespace stands below that of
the procfs. The link goes on behind exactly one value. At any other count, at a missing line and at one that does not
read, it writes `tod link: /proc did not read as the link's own process table` and exits with the failed status: it
writes no frame, binds nothing and starts nothing. The link under the test variable reads no such file.

The check reads what is mounted at `/proc` when the link starts, and nothing later or elsewhere.

**The capabilities.** The wrapper has a second duty: it hands its command no capability. It maps the current user, as
`unshare --user --map-current-user` does, or it drops its capabilities behind its mounts and ahead of the words. A
wrapper that maps the user to root in a user namespace of its own, as `unshare --user --map-root-user` does, leaves the
program authority over the mounts. The program could then unmount the wrapper's procfs and uncover the host's process
table. That table opens writes that the kernel guards by the file's owner alone, such as `oom_score_adj`, and entries
that every user may read, such as `cmdline`. This was read in the kernel's source and not run.

So the link also reads the lines `CapPrm` and `CapEff` of that status text, behind the check of the process table and
ahead of its frame. It goes on only where both lines stand and each holds exactly one hexadecimal number, zero.
Otherwise it writes `tod link: the link holds a capability` and exits with the failed status: it writes no frame, binds
nothing and starts nothing. A deployment whose wrapper words map root starts no session until those words change.

The check shows one thing: the program holds at its start no capability by which it could unmount the procfs at `/proc`.
That rests on `NoNewPrivileges=yes` of the unit's list, which keeps the start of the program from adding one. The two
cases that hold the word list as a literal pin that word. The link does not read its `NoNewPrivs` line, since the
workspace's live cases start the link outside a unit. A procfs at another path is not judged, and this is no proof of
containment.

**The new words.** #509's grammar holds the two directories, the pairs, `--` and the program. A new word is an option of
two words, `--<name>` and its value, directly behind the two directories. Every line with one was refused before, since
`--<name>` holds no `=`, so no line that parsed changes its meaning.

| Word | Of | Value | Count |
|---|---|---|---|
| `--port` | `tod link` | the port the link binds, 1 to 65535 | at most one |
| `--wrap` | `tod peer` | one wrapper word | one or more |
| `--hide` | `tod peer` | the data directory, which the unit makes inaccessible | one |
| `--cover` | `tod peer` | the agent's directory, which the unit covers | one |
| `--show` | `tod peer` | one path of the program's install, bound read-only | any |

A line of `tod peer` holds at least one `--wrap`, one `--hide` and one `--cover`, or none of the four options; every
other line reads its usage text, and so does a wrapper word that holds the test variable's name. The peer takes these
options out and hands the link every other word, with `--port` and its constant put behind the two directories. It
refuses a line that holds `--port` itself. The output limit of the ticket of the placed program's link is one more
option of `tod link` behind `--port`, and the peer hands it on with the words it does not take out.

**When a session starts.** The unit is named `tod-session-<32 hex of the task's id>`, read from the session directory's
name. A unit whose name, wrapper or paths do not read in their form starts no client, and neither does one whose paths
break a rule below. The peer judges the first row on the file system. `Unit::words` judges the others by the paths' text.
The fixed covers are `/run`, `/tmp`, `/var/tmp`, `/dev/shm` and `/dev/mqueue`; the homes are `/home`, `/root` and
`/run/user`.

| Path | Rule |
|---|---|
| the session directory, the working place, `--hide`, `--cover`, each `--show` | it stands, and it resolves to the text given, so no part of it is a symbolic link |
| the session directory and the working place | each stands below the covered directory, and they are two paths |
| `--hide` | it stands outside the covered directory, the fixed covers and the homes, and the covered directory stands outside it |
| `--show` | it is neither at, below nor above the covered directory, the hidden one or a fixed cover, and it is no home itself |
| Tod's binary, by its resolved path | it stands outside the hidden directory |
| the wrapper program, by the text of the first wrapper word | it has the form of the other paths, so it holds no `..`; it stands outside the covered directory, the hidden one and the fixed covers, and outside the homes where no shown path holds it |

The reasons were read in the source of the manager's release 252 (`src/core/namespace.c`). No unit was started for them.

- *Links.* The manager follows a link in a bind's source on the host. Where `sessions` under the covered directory is a
  link, the unit binds its one session, and the link's target stays readable with every other session in it.
- *A shown path under a fixed cover.* It brings back what the cover hides, and `/run/user/<id>` holds the sockets of
  the user's manager. A path below a home stays admitted, since a program can be installed there, and it opens what it
  names.
- *A shown path above the covered or the hidden directory.* The manager mounts a parent ahead of what stands below it,
  so both would still be covered. It is refused all the same, since no install of a program needs it.
- *The hidden directory under a cover.* The cover is mounted first, the hidden path is then absent, and the unit does
  not start. In the reverse layout the manager drops each mount below the hidden path. So a deployment whose root
  stands below a home or a fixed cover starts no session.

| What the peer finds | What follows |
|---|---|
| the test variable at `1` | #513's hosting, whatever unit settings its words hold; no `names` frame is written or expected |
| any other value or none, and no unit settings | the fixed line `tod peer: no session runs outside a test`, as before |
| unit settings, and the unit does not start | no step |
| no first frame, one other than `names`, a name out of its form on either side, or one of the four names equal | the child ended, no step |
| four names that all differ | one answer frame of 0 bytes, then the session |

Each ending ahead of the admitted session carries the word `unit`, the peer's failed write of that answer frame among
them: the answer admits the session, and the link starts its program only behind it.

**What the compare rests on.** A unit that the manager leaves in its own namespaces differs from the peer only where the
peer stands outside them. So the check holds where the service's process stands in the user, mount, network and process
namespaces of the user's manager. That is a fact of a deployment, which DH-6 reads. A property that a manager accepts and
does not apply passes the check where it makes none of the four namespaces: a cover is one, and `PrivateIPC=yes` is
another.

**The sentences this decision narrows.** Each published text and each file keeps its bytes.

- #509, KTD17: "**KTD17. The session's sandbox unit is a later increment's.** Nothing of it is built here: not the unit,
  not its controls and not its start check." It is built here.
- #509, R20: "A live launch is refused at both processes: without the test variable the peer hosts no session's child,
  and the link binds no listener and starts no program (W8; ruling 4; KTD13, KTD14, KTD17)." The peer now hosts one in a
  unit, and refuses where its words hold no unit settings. The link binds and starts behind the peer's answer.
- #509, KTD13: "**A live launch fails closed at both processes:** each word runs only where `TOD_SESSION_TEST_NO_UNIT`
  holds `1`, which `main` reads once for both arms." Each word also runs live, by the table above. `main` still reads
  the variable once.
- `512-the-peer-stands-outside-the-program-inside-and-no-session-ru.md`, its title: "The peer stands outside, the program
  inside, and no session runs outside a test", and its heading "**No session runs outside a test.**" One does where the
  peer's words hold a unit's settings, in a unit whose four names the peer admitted.
- The same file: "The peer hosts the link from its own image, with an environment of one pair, two fresh pipes and its
  error stream dropped." That holds under the test variable. A live peer starts the manager's client, whose one pair is
  `XDG_RUNTIME_DIR`, and the link in the unit gets an empty environment behind a wrapper that runs the words it is
  handed.
- The same file: "The link reads it once, whole, as UTF-8 text, behind the test variable and ahead of the bind, and the
  program receives the text in `session/prompt`." A live link reads it behind the peer's empty answer.
- The same file: "So behind the test variable and just ahead of the start the link restores the default action, by
  `tod_host_os::sigchld::restore_default`." A live link does so behind the peer's empty answer.
- The same file: "Without it `tod link` writes
  `tod link: no session runs outside a test` to its standard error and exits with the failed status, ahead of every other
  act: it reads no file, binds nothing and starts nothing." A live link reads `/proc/self/status`, reports its names and
  waits. Where no empty answer comes, it writes `tod link: the peer admitted no session` and exits with the failed
  status; until the answer it opens no prompt, binds nothing and starts nothing.
- The same file: "Under it alone the peer hosts a link, and it hands the link the variable as the one pair of its
  environment." A live peer hosts a link in a unit and hands it no variable.
- The same file: "A failure ahead of the turn writes one fixed line (the prompt did not read, the listener did not bind,
  the program did not start) and no frame." A live link has written its `names` frame by then.
- The same file: "No sandbox unit stands. The program runs as the host's user, reads that user's files and reaches any
  network address." Narrowed to a session under the test variable. In a unit the program still runs as that user and
  reads that user's files outside control 3, and the list is to leave it no network address but its unit's own loopback.
- `512-the-front-speaks-the-agent-client-protocol-in-shapes-of-the.md`: "`tod link` itself binds nothing and starts
  nothing without the test variable." A live link does both, behind the peer's empty answer.
- `513-one-loop-reads-one-frame-at-a-time-and-one-refusal-ends-the.md`, in its table on #239's words: "both words refuse
  a live launch; the unit and its check are the sandbox adapter's" and "the link stands beside the program under the
  test variable, with no sandbox". Both words now run one, and the link stands beside the program in the unit. The
  rows that its loop gains stand in the file on the word-list function.
- The same table: "the sandbox adapter's increment", beside #239's "That an agent program has no other way to a provider
  is the next increment's sandbox's." `PrivateNetwork=yes` with `PrivateUsers=yes` is what the list now holds for it.
- `513-a-session-is-launched-by-its-task-into-two-directories-made.md`: "A program of a dead session that still runs can
  write into the remade working place by its path; the sandbox unit of a later increment ends such a program." and "The
  limit ends with the sandbox unit, under which host code walks no tree that a program wrote." The unit is built here,
  for a live session alone.

**The cases that change,** none under a judged prefix.

- `the_link_starts_nothing_where_the_test_variable_does_not_hold_1` and
  `a_refused_link_opens_no_prompt_that_would_block_it` read one `names` frame and the new line in place of no frame and
  the old line.
- `the_test_variable_is_judged_ahead_of_every_act_that_takes_a_descriptor` leaves with its file
  `crates/tod/tests/link_unstarted.rs`. A live link's first acts now open `/proc/self/status` and write to a descriptor
  it holds, and `crates/tod/tests/link/live.rs` holds what follows them.
- `the_word_link_takes_two_directories_the_pairs_and_the_programs_words` gains `--port` in its line, in the value it
  reads, in its refused lines and in the usage text.

**The limits.** This is no proof of containment.

- A session can read each file that the service's user can read outside the paths of control 3, and connect to a
  socket file there.
- Each path of `--show` is the deployment's word, and one below a home opens what it names.
- The peer reads each path once, ahead of the start. A link that takes a path's place between that read and the
  manager's mounts is not seen, and neither is a bind mount that shows a covered directory at another path. Each user that
  can write a directory above one of the paths can make that swap: the service's own user outside every unit, root, or a
  step of a deployment. The swap gives an admitted unit that holds another directory than the one the peer read, with the
  four names unchanged. So a deployment keeps this precondition: no user but the service's own or root can write the
  directories above the session directories, the working places, the hidden directory and each shown path, and no step of
  a deployment replaces a component of those paths while the service runs.
- A path with a link in it, a hidden directory under a cover or a wrapper program under one ends the session with no
  step and no line of its own. A wrapper program that is itself a link into a covered directory is not seen as one, and
  the unit's command then fails.
- `ProtectSystem=strict` leaves `/dev`, `/proc` and `/sys` out. A device node that the service's user may write stays
  writable, such as that user's own terminal.
- `KeyringMode=private` has three limits. First, the manager of release 252 goes on where the join fails for a kernel
  without keyrings, a privilege error or an exhausted quota. So the property can have no effect, and the compare of the
  four names still passes. Second, as read and not tried on a host, a session's program keeps the service user's rights,
  by serial number, on each key and keyring of that user, the user's own keyring among them. So a key that a program
  links there outlives its unit, and a later session can read it, with the property and without it. Such keys count
  against that user's quota of keys, so a program inside can bring about the failed join of the first limit for later
  units. Third, the value is `private` and not `shared`, which would link the user's keyring into the new one. A filter
  of the unit on the keyring system calls, `SystemCallFilter=~@keyring`, would close the second limit; it is weighed and
  not built, since no host has run the placed program under it.
- The list bounds no swap and no processor time.
- The list filters no system call and does not keep the program from making further namespaces, so the four controls rest
  on the host's kernel. A filter for the whole unit would also bind the wrapper, which makes its namespaces and mounts
  its procfs inside.
- Where the wrapper runs the link as the first process of its process namespace, as `unshare --pid --fork` does, the link
  inherits each orphan of the program and waits for the program alone. An exited orphan then stays a zombie until the
  session ends and counts against `TasksMax=`, so a program that leaves enough of them can start no further process. A
  wrapper whose own first process reaps what it inherits has no such limit. The unit's `pids.current`, read on a host
  while a session runs, shows the count.
- The peer ends a unit by closing the link's input. The program runs as the link's user and could stop the link, and
  the unit then stands until its run limit. A task's next session cannot start while a unit of the same name still
  stands, and that start counts as a grant with no step.
- The peer resolves its own image at the start. Where the file was replaced since the peer began, no unit starts.
- A job's unit is not built.
