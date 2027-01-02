# A session's unit begins from an empty root and shows a closed list of paths
Area: Sessions

Ticket 822. A session could read each file and each key of the service's user that the unit did not hide. Now its `/` is
an empty directory of the service, and a path that the list below does not name is absent inside.

1. **The root.** `RootDirectory=` names `var/tod/agent/root`, which each session shares, with `MountAPIVFS=yes`.
   `SessionUnit` derives it from the cover. A start makes it with one directory, `sys`, and takes what a manager leaves
   there: directories and files of 0 bytes, all of the service's user. Any other entry ends it by name and stays.
2. **The one cover** is the resolved `var/tod`. Of what stands there a session sees its own directory and place alone.
3. **`--hide` leaves** with `InaccessiblePaths=`. A line with it reads the usage text.
4. **The system's paths,** `SYSTEM` of `unit.rs`, each read-only: `/usr`, `/bin`, `/sbin`, and where they stand `/lib`,
   `/lib64` and `/etc/ld.so.cache`. `/sys` is the empty `sys` of 1 with the host's control groups below it, read-only: a
   manager of release 252 passes over `TemporaryFileSystem=/sys` beside `MountAPIVFS=yes`. One exception binds over the
   cover: a shown path below `var/tod/builds`, for a later launch's builds. No path of 5 and no program gets it.
5. **`TOD_AGENT_SHOW`,** the last of the agent's names in its place, holds 1 to 8 absolute paths split at single spaces,
   each shown read-only. A start refuses by the entry's number, and with no value, one that is absent, no resolved path,
   directly below `/`, a directory directly below `/home`, or at, below or above the cover or a fixed cover.
6. **The program** is the regular file that the first word of `TOD_AGENT` leads to, shown and started by that path. An
   absent one is no refusal. Another kind of entry there ends the start and, behind it, each launch. A later word of the
   command shows nothing.
7. **The wrapper's first word** stands below a path of 4, or below a shown path that is not the wrapper itself. Where it
   is a link, what it leads to stands so too or is a shown path.
8. **The check.** Behind the four namespaces the `names` frame holds `root:[<device>:<inode>]` of the link's `/`,
   `keys:absent` where the link's own call on keys finds no such call, and `run:bare` where its `/run` holds `user`
   alone. The peer admits a session where these three are those of the directory of 1, of an absent call and of a bare
   `/run`, that directory is not its own `/` and the four namespaces differ.
9. **The keys.** `SystemCallFilter=~@keyring` with `SystemCallErrorNumber=ENOSYS`. Where a host has no such filters its
   manager passes over both, and 8 then admits nobody.
10. **The devices.** `PrivateDevices=yes`. It binds the host's `/dev/pts` and `/dev/hugepages`: both are fixed covers.

**What was weighed.** A cover on `/`: a manager of release 252 takes `TemporaryFileSystem=/:ro` with no fault and no
effect. A cover for each name below `/`: a name that a host gains later would show. Another user for the sessions: the
service's manager starts units as its own user alone. An image of a system: one more thing to build and to keep current.

**What ends or narrows.** Each file keeps its bytes.

- 545, on the unit: the row of control 3, the word `--hide` and each rule on it, the rule on the wrapper, and the limits
  on the files of the service's user, on device nodes and on its keys behind `KeyringMode=private`. 545, on the frame:
  the body of `names` has seven lines, and `names::admits` stands for `all_differ`.
- 550: its table gains `TOD_AGENT_SHOW`, so `TOD_AGENT_ENV` is no longer the one optional name. 605: that name is judged
  behind the nine and ahead of `TOD_PROJECTS`, which stays the tenth.
- 551, on the directories: `root` joins them and the cover is their parent. The program's first word is no longer as
  configured, a program behind a link below a home starts, and a root below a home or a fixed cover starts sessions.
  A start refuses a wrapper by a line of its own, and a root whose path no unit spells by the line on `TOD_AGENT`.
- 551, on the launch hook, and 602: a unit's settings are whole with `--wrap` and `--cover`. 551, on the triage session:
  "What it reads" ends, since a session reads of the host what 1 to 10 show.
- 745: `errors` is that of `agent` below the cover. A second root, a copy or a second mount is absent inside, unless a
  shown path holds it.

**The limits.**

- Everything below `/usr` is shown, and so is each path of `TOD_AGENT_SHOW`, a device among them where a deployment
  names one, and a home elsewhere than directly below `/home`. A deployment keeps no secret there. Where one did, this
  does not keep "holds no host credentials" for it, and no code can tell.
- Release 252 of the manager alone was played. By its source, release 257 binds three sockets of the host's journal
  below `/run`, where the last line of 8 ends each session. For what a later release binds elsewhere this does not keep
  "what the list does not name is absent inside" until box 5 has run on it.
- The figures of 8 tell which directory the unit stands on and not what the manager mounted over it, by the same trust
  in the service's own user as the session's directories. It touches no promise.
- `/proc` holds the unit's own processes and the kernel's own views. `/proc/keys` lists the names and sizes of the
  service's user's keys, and no content. It touches "no process inside reads, adds or links a key", which holds.
- A start reads no mode of a shown path and nothing below it. A session writes to none, and reads what another program
  of the service's user writes there, so the runbook rules such a path out. It touches no promise.
- A wrapper behind a chain of links through a place that nothing shows ends each session with `unit`, and an entry of
  the root past the system's length of a path ends a start. A program that reads its own name sees the resolved path. A
  start that lost `TOD_AGENT_SHOW` prints no line, and an earlier build passes over it. None touches a promise.
- No case starts a unit, so none shows "holds no host credentials", and the clause on the host's files reads `owed`
  until the security probes gain its rows. Until then each commit that is deployed is run once on a host, as box 5 was.
- What a program may gain behind its start in a namespace of its own stays the open limit of 545, in its words.
