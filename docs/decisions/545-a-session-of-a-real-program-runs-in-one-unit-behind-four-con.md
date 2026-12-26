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
| 4 | write past its capped place | one `TemporaryFileSystem=<working place>:size=`, read-only covers over `/tmp`, `/var/tmp`, `/dev/shm` and `/dev/mqueue`, and `PrivateIPC=yes` |

The list also holds `NoNewPrivileges=yes`, `WorkingDirectory=` at the working place, `RuntimeMaxSec=` with
`KillSignal=SIGKILL`, `MemoryMax=` and `TasksMax=`. The run limit is the service's run deadline, `serve::run::LIMITS`.
The 4 GiB of memory, 256 tasks and 1 GiB of capped place are the constants `MEMORY_MAX`, `TASKS_MAX` and `PLACE_MAX`:
working figures with no measurement behind them, which the first deployment's reading replaces.

**Three properties the companion's table does not list.** Each closes a gap that a review of this ticket found by
reading the manager's manual and the kernel's.

- `PrivateIPC=yes`. A cover over `/dev/mqueue` hides a mount point, and a message queue or a System V segment needs no
  path. Without the property a program could leave memory on the host behind its unit's end, past the capped place, and
  read a segment of another session, since all sessions run as one user.
- `ReadOnlyPaths=/sys/fs/cgroup`. The manual of release 252 says of `ProtectControlGroups=`: "This option is only
  available for system services and is not supported for services running in per-user instances of the service manager."
  A process namespace does not stop a write to a control group's file, so a program could end the service's group or
  raise its own limits. The manual lists `ReadOnlyPaths=` for a user's manager with `PrivateUsers=`.
- `KillSignal=SIGKILL`. At the run limit the manager sends SIGTERM and waits, 90 s by its default, before SIGKILL. A
  program that ignores SIGTERM would run on for that time.

**No property was probed for this decision.** No unit was started while it was built, and no case of the repository
starts one. The spelling was read against the manual alone. The host-run lines DH-2 to DH-5 of #533 show each control,
and they try neither a message queue nor a System V segment nor a control group's file; the ticket that runs them is
owed those three attempts. Where a line shows a control unmet, the list changes by a decision file.

**The unit's command** is `/usr/bin/env -i`, the wrapper words, and then `tod link` with the session's words. The
companion's list also holds "the unit's pairs" behind `env -i`. This unit hands over none: the link's own words carry
the configured pairs, and the link gives them to the program alone. So the link's environment is what the wrapper
leaves, and a pair that is named like the test variable cannot switch the check off inside the unit.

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
name. The session directory and the working place stand under the covered directory. A unit whose name, wrapper or
paths do not read in their form starts no client.

| What the peer finds | What follows |
|---|---|
| the test variable at `1` | #513's hosting, whatever unit settings its words hold; no `names` frame is written or expected |
| any other value or none, and no unit settings | the fixed line `tod peer: no session runs outside a test`, as before |
| unit settings, and the unit does not start | no step |
| a first frame other than `names`, a name out of its form on either side, or one of the four names equal | the child ended, no step |
| four names that all differ | one answer frame of 0 bytes, then the session |

**What the compare rests on.** A unit that the manager leaves in its own namespaces differs from the peer only where the
peer stands outside them. So the check holds where the service's process stands in the user, mount, network and process
namespaces of the user's manager. That is a fact of a deployment, which DH-6 reads. A cover that a manager accepts and
does not apply passes the check, since the check reads namespaces alone.
