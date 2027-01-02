# A session's unit begins from an empty root and shows a closed list of paths
Area: Sessions

Ticket 822. A session could read each file and each key of the service's user that the unit did not hide. Now its `/` is
an empty directory of the service, and a path that the list below does not name is absent inside.

1. **The root.** `RootDirectory=` names `var/tod/agent/root`, which each session shares, with `MountAPIVFS=yes`.
   `SessionUnit` derives it from the cover. A start makes it and takes what a manager leaves there: directories and
   files of 0 bytes, all of the service's user. It ends at any other entry, names it and clears nothing.
2. **The one cover** is the resolved `var/tod`. Of what stands there a session sees its own directory and place alone.
3. **`--hide` leaves** with `InaccessiblePaths=`. A line with it reads the usage text.
4. **The system's paths,** `SYSTEM` of `unit.rs`, each read-only: `/usr`, `/bin`, `/sbin`, and where they stand `/lib`,
   `/lib64` and `/etc/ld.so.cache`. `ReadOnlyPaths=+/sys/fs/cgroup` names the path below the unit's root by its `+`. One
   exception binds over the cover: a shown path below `var/tod/builds`, where a deployment places the builds that a later
   launch hands over. No path of 5 and no program gets it.
5. **`TOD_AGENT_SHOW`,** the last of the agent's names, holds 1 to 8 absolute paths split at single spaces, each shown
   read-only. A start refuses by the entry's number, and with no value, one that is absent, no resolved path, directly
   below `/` or `/home`, at, below or above the cover or a fixed cover, or writable by its mode for the service's user,
   its group or others: what one session could write must never be shown to the next.
6. **The program** is the file that the first word of `TOD_AGENT` leads to, shown and started by that path. One that
   does not stand at the start is no refusal. A later word of the command shows nothing.
7. **The wrapper's first word** stands below a path of 4, or below a shown path that is not the wrapper itself.
8. **The check.** The `names` frame ends with `root:[<device>:<inode>]` of the link's `/`. The peer admits a session
   where that line is the one of the directory of 1, that directory is not its own `/` and the four namespaces differ.
9. **The keys.** `SystemCallFilter=~@keyring` with `SystemCallErrorNumber=ENOSYS`.
10. **The devices.** `PrivateDevices=yes`.

**What was weighed.** A cover on `/`: a manager of release 252 takes `TemporaryFileSystem=/:ro` with no fault and no
effect. A cover for each name below `/`: a name that a host gains later would show. Another user for the sessions: the
service's manager starts units as its own user alone. An image of a system: one more thing to build and to keep current.

**What ends or narrows.** Each file keeps its bytes.

- 545, on the unit: the row of control 3, the word `--hide` and each rule on it, the rule on the wrapper, and the limits
  on the files of the service's user, on device nodes and on its keys behind `KeyringMode=private`. 545, on the frame:
  the body of `names` has five lines, and `names::admits` stands for `all_differ`.
- 550: its table gains `TOD_AGENT_SHOW`, so `TOD_AGENT_ENV` is no longer the one optional name. 605: that name is judged
  behind the nine and ahead of `TOD_PROJECTS`, which stays the tenth.
- 551, on the directories: `root` joins them and the cover is their parent. The program's first word is no longer as
  configured, a program behind a link below a home starts, and a root below a home or a fixed cover starts sessions.
  A start refuses a wrapper by a line of its own, and a root whose path no unit spells by the line on `TOD_AGENT`.
- 551, on the launch hook, and 602: a unit's settings are whole with `--wrap` and `--cover`.
- 745: `errors` is that of `agent` below the cover. A second root, a copy or a second mount is absent inside, unless a
  shown path holds it.

**The limits.**

- Everything below `/usr` is shown, and so is each path of `TOD_AGENT_SHOW`, a device among them where a deployment
  names one, and a home outside `/home`. A deployment keeps no secret there. Where one did, this does not keep "holds no
  host credentials" for it, and no code can tell.
- The two figures of 8 tell which directory the unit stands on and not what the manager mounted over it. They rest on
  the same trust in the service's own user as the session's directories. It touches no promise.
- `/proc` holds the unit's own processes, and `/sys` the kernel's view of the host. It touches no promise.
- A start reads an entry's own mode, and no file below a shown directory. An admitted unit mounts each shown path
  read-only, so no session writes there. It touches no promise.
- A program that reads its own name sees the resolved path. A start that lost `TOD_AGENT_SHOW` prints no line, and an
  earlier build passes over it. It touches no promise.
- No case starts a unit, so none shows "holds no host credentials", and the clause on the host's files reads `owed`
  until the security probes gain its rows. Until then each commit that is deployed is run once on a host, as box 5 was.
- What a program may gain behind its start in a namespace of its own stays the open limit of 545, in its words.
